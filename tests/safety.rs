//! Project safety rules as tests. A design that breaks one of these fails here first.

use std::path::Path;

use phaseboard::mcp::tool_names;
use phaseboard::net::{DEFAULT_PORT, bind_addr, is_allowed_host, is_allowed_origin};

#[test]
fn server_only_binds_to_loopback() {
    for port in [DEFAULT_PORT, 1, 65535] {
        assert!(bind_addr(port).ip().is_loopback(), "port {port}");
    }
}

#[test]
fn only_own_host_header_is_allowed() {
    let p = DEFAULT_PORT;
    assert!(is_allowed_host(&format!("127.0.0.1:{p}"), p));
    assert!(is_allowed_host(&format!("LOCALHOST:{p}"), p));

    for bad in [
        format!("evil.example:{p}"),   // DNS rebinding
        format!("127.0.0.1.evil:{p}"), // look-alike
        format!("0.0.0.0:{p}"),
        format!("192.168.1.10:{p}"),
        "127.0.0.1".to_string(), // no port
        format!("127.0.0.1:{}", p + 1),
        String::new(),
    ] {
        assert!(!is_allowed_host(&bad, p), "{bad:?} must be refused");
    }
}

#[test]
fn only_own_origin_is_allowed() {
    let p = DEFAULT_PORT;
    assert!(is_allowed_origin(&format!("http://127.0.0.1:{p}"), p));
    assert!(is_allowed_origin(&format!("http://localhost:{p}"), p));

    for bad in [
        "null".to_string(),
        format!("https://evil.example:{p}"),
        format!("http://evil.example:{p}"),
        format!("file://127.0.0.1:{p}"),
        format!("http://127.0.0.1:{p}.evil.example"),
    ] {
        assert!(!is_allowed_origin(&bad, p), "{bad:?} must be refused");
    }
}

/// All Rust source under `src/`, with paths, for rules that scan the code.
fn sources() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let code = std::fs::read_to_string(&path).unwrap();
                out.push((path.display().to_string(), code));
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    assert!(out.len() > 3, "found too few source files");
    out
}

#[test]
fn nothing_is_hard_deleted() {
    // Only the task<->tag link rows may be deleted (when a task's tags are replaced).
    for (file, code) in sources() {
        let upper = code.to_ascii_uppercase();
        for (i, _) in upper.match_indices("DELETE FROM") {
            let rest = upper[i + "DELETE FROM".len()..].trim_start();
            assert!(
                rest.starts_with("TASK_TAG "),
                "{file}: hard delete outside task_tag"
            );
        }
        assert!(!upper.contains("DROP TABLE"), "{file}: contains DROP TABLE");
    }
}

#[test]
fn mcp_has_no_delete_tool() {
    let names = tool_names();
    assert_eq!(names.len(), 12, "{names:?}");
    for n in names {
        for bad in ["delete", "purge", "remove", "drop"] {
            assert!(!n.contains(bad), "MCP tool {n} looks destructive");
        }
    }
}

#[test]
fn every_write_transaction_takes_the_write_lock_first() {
    // Deferred transactions fail with SQLITE_BUSY_SNAPSHOT under concurrent writers, and the
    // busy timeout cannot help. All writes go through Repo::write_tx (BEGIN IMMEDIATE).
    for (file, code) in sources() {
        assert!(
            !code.contains(".begin()"),
            "{file}: opens a deferred transaction"
        );
        for (i, _) in code.match_indices("begin_with(") {
            assert!(
                code[i..].starts_with("begin_with(\"BEGIN IMMEDIATE\")"),
                "{file}: transaction without BEGIN IMMEDIATE"
            );
        }
    }
}

#[test]
fn sql_is_never_built_at_runtime() {
    // Queries are &'static str (concat! of literals), never format!ed or AssertSqlSafe.
    for (file, code) in sources() {
        assert!(!code.contains("AssertSqlSafe"), "{file}: dynamic SQL");
    }
}
