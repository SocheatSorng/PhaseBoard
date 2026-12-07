//! Drives the real `phaseboard mcp` binary over stdio, the way Claude Code does, against temp
//! databases. Includes the second half of the riskiest-assumption proof: two MCP processes
//! started at the same moment on a new file, then writing at the same time.

use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl Client {
    fn spawn(db: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_phaseboard"))
            .arg("mcp")
            .env("PHASEBOARD_DB", db)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    async fn send(&mut self, msg: &Value) {
        let mut line = msg.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    /// Sends a request and waits for the response with the same id.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .unwrap()
                .expect("server closed stdout");
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["id"] == json!(id) {
                return msg;
            }
        }
    }

    async fn initialize(&mut self) -> Value {
        let r = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "phaseboard-test", "version": "0"}
                }),
            )
            .await;
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        r
    }

    /// Calls a tool. Returns the structured result, or the error text.
    async fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await;
        let result = &r["result"];
        assert!(result.is_object(), "protocol error for {name}: {r}");
        if result["isError"] == json!(true) {
            Err(result["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string())
        } else {
            Ok(result["structuredContent"].clone())
        }
    }

    async fn close(mut self) {
        drop(self.stdin);
        let status = tokio::time::timeout(std::time::Duration::from_secs(10), self.child.wait())
            .await
            .expect("server did not exit after stdin closed")
            .unwrap();
        assert!(status.success(), "server exit status {status}");
    }
}

#[tokio::test]
async fn claude_can_build_a_project_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&dir.path().join("t.db"));
    let init = c.initialize().await;
    assert_eq!(init["result"]["serverInfo"]["name"], "phaseboard");

    let tools = c.request("tools/list", json!({})).await;
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 12, "{names:?}");

    let p = c
        .tool("create_project", json!({"key": "plug", "name": "PlugPass"}))
        .await
        .unwrap();
    assert_eq!(p["key"], "PLUG");
    let m = c
        .tool(
            "create_milestone",
            json!({"project_key": "PLUG", "name": "Phase 1", "due_date": "2026-12-31"}),
        )
        .await
        .unwrap();
    let mid = m["id"].as_i64().unwrap();
    for title in ["Schema", "Repository", "MCP server"] {
        c.tool(
            "create_task",
            json!({"project_key": "PLUG", "title": title, "milestone_id": mid, "tags": ["phase1"]}),
        )
        .await
        .unwrap();
    }
    let moved = c
        .tool("move_task", json!({"key": "PLUG-1", "stage": "done"}))
        .await
        .unwrap();
    assert_eq!(
        (moved["stage"].as_str(), moved["done"].as_bool()),
        (Some("Done"), Some(true))
    );

    let list = c
        .tool(
            "list_tasks",
            json!({"project_key": "PLUG", "milestone_id": mid}),
        )
        .await
        .unwrap();
    let keys: Vec<&str> = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        ["PLUG-2", "PLUG-3", "PLUG-1"],
        "board order: Backlog then Done"
    );

    let detail = c.tool("get_task", json!({"key": "plug-1"})).await.unwrap();
    let activity = detail["activity"].as_array().unwrap();
    let kinds: Vec<(&str, &str)> = activity
        .iter()
        .map(|a| (a["kind"].as_str().unwrap(), a["actor"].as_str().unwrap()))
        .collect();
    assert_eq!(kinds, [("task.created", "mcp"), ("task.moved", "mcp")]);

    let archived = c
        .tool("update_task", json!({"key": "PLUG-3", "archived": true}))
        .await
        .unwrap();
    assert_eq!(archived["archived"], true);
    c.close().await;
}

#[tokio::test]
async fn bad_input_comes_back_as_clear_tool_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&dir.path().join("t.db"));
    c.initialize().await;

    let e = c
        .tool("create_project", json!({"key": "p-1", "name": "x"}))
        .await
        .unwrap_err();
    assert!(e.contains("project key must be"), "{e}");
    let e = c
        .tool("create_task", json!({"project_key": "NOPE", "title": "x"}))
        .await
        .unwrap_err();
    assert_eq!(e, "project NOPE not found");
    let e = c
        .tool(
            "create_project",
            json!({"key": "OK", "name": "x", "owner": "me"}),
        )
        .await
        .unwrap_err();
    assert!(e.contains("unknown field `owner`"), "{e}");
    c.tool("create_project", json!({"key": "OK", "name": "x"}))
        .await
        .unwrap();
    let e = c
        .tool(
            "update_task",
            json!({"key": "OK-1", "due_date": "2026-01-01", "clear_due_date": true}),
        )
        .await
        .unwrap_err();
    assert!(e.contains("not both"), "{e}");
    let e = c
        .tool(
            "create_task",
            json!({"project_key": "OK", "title": "x", "priority": "asap"}),
        )
        .await
        .unwrap_err();
    assert!(
        e.contains("priority") || e.contains("unknown variant"),
        "{e}"
    );
    c.close().await;
}

const TASKS_PER_PROCESS: usize = 40;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_mcp_processes_share_one_new_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("shared.db");
    // Both start at once on a file that does not exist yet.
    let mut a = Client::spawn(&db);
    let mut b = Client::spawn(&db);
    let (ia, ib) = tokio::join!(a.initialize(), b.initialize());
    assert!(ia["result"].is_object() && ib["result"].is_object());

    a.tool("create_project", json!({"key": "RACE", "name": "Race"}))
        .await
        .unwrap();

    let run = |mut c: Client, who: &'static str| async move {
        let mut errors = Vec::new();
        for i in 0..TASKS_PER_PROCESS {
            let r = c
                .tool(
                    "create_task",
                    json!({"project_key": "RACE", "title": format!("{who} {i}"), "tags": [who]}),
                )
                .await;
            match r {
                Ok(t) => {
                    let key = t["key"].as_str().unwrap().to_string();
                    if let Err(e) = c
                        .tool("move_task", json!({"key": key, "stage": "Review"}))
                        .await
                    {
                        errors.push(e);
                    }
                }
                Err(e) => errors.push(e),
            }
        }
        (c, errors)
    };
    let ((a, ea), (b, eb)) = tokio::join!(run(a, "a"), run(b, "b"));
    assert!(ea.is_empty() && eb.is_empty(), "errors: {ea:?} {eb:?}");
    a.close().await;
    b.close().await;

    // Check the file with a third, independent reader.
    let pool = phaseboard::db::open(&db).await.unwrap();
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT t.number, s.name FROM task t JOIN stage s ON s.id = t.stage_id ORDER BY t.number",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let total = 2 * TASKS_PER_PROCESS;
    assert_eq!(rows.len(), total, "lost writes");
    let numbers: Vec<i64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(
        numbers,
        (1..=i64::try_from(total).unwrap()).collect::<Vec<_>>()
    );
    assert!(rows.iter().all(|r| r.1 == "Review"), "lost moves");
    let mcp_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM activity WHERE actor = 'mcp'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(mcp_rows, 1 + 2 * i64::try_from(total).unwrap());
}

#[tokio::test]
async fn responses_stay_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&dir.path().join("t.db"));
    c.initialize().await;
    c.tool("create_project", json!({"key": "BIG", "name": "Big"}))
        .await
        .unwrap();
    c.tool(
        "create_task",
        json!({"project_key": "BIG", "title": "t", "description": "d".repeat(5000)}),
    )
    .await
    .unwrap();
    for i in 0..60 {
        c.tool(
            "update_task",
            json!({"key": "BIG-1", "title": format!("t{i}")}),
        )
        .await
        .unwrap();
    }
    let detail = c.tool("get_task", json!({"key": "BIG-1"})).await.unwrap();
    assert_eq!(detail["activity_total"], 61);
    let activity = detail["activity"].as_array().unwrap();
    assert_eq!(activity.len(), 50);
    assert_eq!(activity.last().unwrap()["detail"]["title"]["to"], "t59");
    assert_eq!(detail["task"]["description"].as_str().unwrap().len(), 5000);

    let list = c
        .tool("list_tasks", json!({"project_key": "BIG"}))
        .await
        .unwrap();
    let d = list["tasks"][0]["description"].as_str().unwrap();
    assert!(d.len() < 400 && d.contains("get_task"), "{}", d.len());
    c.close().await;
}
