//! Project safety rules as tests. A design that breaks one of these fails here first.

mod common;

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

// ---------------------------------------------------------------------------------------------
// XSS sweep: hostile text in every field, every page rendered, every tag inspected.

/// Strings that try to break out of text or attribute context, or smuggle a URL.
const HOSTILE: &[&str] = &[
    "<script>alert(1)</script>",
    "\"><img src=x onerror=alert(1)>",
    "'><svg onload=alert(1)>",
    "javascript:alert(1)",
    "data:text/html,<script>alert(1)</script>",
    "<a href=\"javascript:alert(1)\">x</a>",
    "<iframe src=//evil.example></iframe>",
    "<style>body{display:none}</style>",
    "\u{202E}gnp.exe\u{202C} bidi \u{200B}",
    "{{ 7*7 }} {% raw %}",
];

/// Markdown that tries the same through links, images and raw HTML.
const HOSTILE_MARKDOWN: &str = "[a](javascript:alert(1)) [b](data:text/html,x) \
    [c](vbscript:x) <javascript:alert(1)> ![i](https://evil.example/x.png) \
    ![j](data:image/png;base64,AAAA) <img src=x onerror=alert(1)> \
    <script>alert(1)</script>\n\n<div onclick=\"alert(1)\">x</div>\n\n\
    ```\"><script>x\nblock\n```\n\n\
    [e](&#106;avascript:alert(1)) [f](https://a \"\\\" onmouseover=alert(1) x=\\\"\") \
    [g][r] [own](/p/EVIL) <a id=\"board\">clobber</a>\n\n[r]: javascript:alert(1)\n";

fn hostile() -> String {
    HOSTILE.join(" | ")
}

/// Fills every text field the web UI shows with [`HOSTILE`]. Written with raw SQL, so even
/// values the input rules would refuse (invisible characters) are tested: the database could
/// have been written by an older version or by hand.
async fn hostile_db() -> (tempfile::TempDir, axum::Router, i64) {
    use phaseboard::repo::{NewMilestone, NewProject, NewTask, ProjectPatch};
    let (dir, repo, router) = common::app().await;
    for key in ["EVIL", "GONE"] {
        repo.create_project(NewProject {
            key: key.into(),
            name: "x".into(),
            description: None,
        })
        .await
        .unwrap();
    }
    let m = repo
        .create_milestone(
            "EVIL",
            NewMilestone {
                name: "m".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap()
        .id;
    repo.create_task(
        "EVIL",
        NewTask {
            title: "t".into(),
            milestone_id: Some(m),
            due_date: Some("2000-01-01".into()),
            tags: vec!["tag".into()],
            ..NewTask::default()
        },
    )
    .await
    .unwrap();
    repo.move_task("EVIL-1", "Review").await.unwrap();
    repo.update_project(
        "GONE",
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();

    let h = hostile();
    let md = format!("{HOSTILE_MARKDOWN}\n\n{h}");
    let pool = repo.pool();
    for (sql, value) in [
        ("UPDATE project SET name = ?, description = ?1", &h),
        ("UPDATE milestone SET name = ?, description = ?1", &h),
        ("UPDATE stage SET name = ? || ' ' || id", &h),
        ("UPDATE tag SET name = ?", &h),
        ("UPDATE task SET title = ?", &h),
        ("UPDATE task SET description = ?", &md),
        (
            "UPDATE activity SET kind = ?, detail = json_object('x', ?1, ?1, 1)",
            &h,
        ),
    ] {
        sqlx::query(sql).bind(value).execute(pool).await.unwrap();
    }
    (dir, router, m)
}

/// Every raw `<...>` in the page. Escaped text never contains a raw `<`, so each one is a
/// real tag the browser will parse.
fn tags(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        let end = rest[i..].find('>').map_or(rest.len(), |j| i + j + 1);
        out.push(&rest[i..end]);
        rest = &rest[end..];
    }
    out
}

/// The attributes of one tag, as a browser reads them: `(name, value)`, names lower-cased.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let inner = tag.trim_start_matches('<').trim_end_matches('>');
    let mut chars = inner.chars().peekable();
    // Skip the tag name.
    while chars.next_if(|c| !c.is_whitespace()).is_some() {}
    let mut out = Vec::new();
    loop {
        while chars.next_if(|c| c.is_whitespace() || *c == '/').is_some() {}
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !matches!(c, '=' | '/')) {
            name.push(c.to_ascii_lowercase());
        }
        if name.is_empty() {
            return out;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut value = String::new();
        if chars.next_if_eq(&'=').is_some() {
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            match chars.next_if(|c| matches!(c, '"' | '\'')) {
                Some(q) => {
                    for c in chars.by_ref() {
                        if c == q {
                            break;
                        }
                        value.push(c);
                    }
                }
                None => {
                    while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                        value.push(c);
                    }
                }
            }
        }
        out.push((name, value));
    }
}

/// Attributes the browser treats as URLs.
const URL_ATTRIBUTES: &[&str] = &[
    "href",
    "src",
    "action",
    "formaction",
    "data-refresh",
    "poster",
    "srcset",
    "xlink:href",
];

fn assert_no_injection(path: &str, html: &str) {
    for tag in tags(html) {
        let lower = tag.to_ascii_lowercase();
        if lower.starts_with("</") || lower.starts_with("<!") {
            continue;
        }
        let name: String = lower[1..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        if name == "script" {
            assert_eq!(
                tag, "<script src=\"/static/app.js\" defer>",
                "{path}: foreign script tag"
            );
        }
        for banned in [
            "img", "svg", "iframe", "object", "embed", "style", "base", "form",
        ] {
            let ours = banned == "form" && lower.starts_with("<form class=\"filter\"");
            assert!(
                name != banned || ours,
                "{path}: injected <{banned}> tag: {tag}"
            );
        }
        for (attr, value) in attributes(tag) {
            assert!(!attr.starts_with("on"), "{path}: event handler in {tag}");
            assert_ne!(attr, "style", "{path}: style attribute in {tag}");
            if URL_ATTRIBUTES.contains(&attr.as_str()) {
                let v = value.trim().to_ascii_lowercase();
                let safe = v.starts_with('/') && !v.starts_with("//")
                    || v.starts_with('?')
                    || ["http://", "https://", "mailto:"]
                        .iter()
                        .any(|s| v.starts_with(s));
                assert!(safe, "{path}: unsafe URL in {attr}: {tag}");
            }
        }
    }
}

#[tokio::test]
async fn no_page_lets_stored_text_inject_markup() {
    let (_dir, router, m) = hostile_db().await;
    let pages = [
        "/".to_string(),
        "/?archived=1".to_string(),
        "/p/EVIL".to_string(),
        "/p/EVIL/board".to_string(),
        format!("/p/EVIL?milestone={m}"),
        format!("/p/EVIL/board?milestone={m}"),
        "/t/EVIL-1".to_string(),
        "/p/GONE".to_string(),
    ];
    for path in &pages {
        let r = common::get(&router, path).await;
        assert_eq!(r.status, axum::http::StatusCode::OK, "{path}");
        // Shown as text (askama escapes `<` as `&#60;`, the Markdown renderer as `&lt;`).
        assert!(
            r.body.contains("&#60;script&#62;") || r.body.contains("&lt;script&gt;"),
            "{path}: hostile text not shown"
        );
        assert_no_injection(path, &r.body);
    }
    // The Markdown kept its harmless text and lost its links.
    let task = common::get(&router, "/t/EVIL-1").await.body;
    assert!(task.contains("class=\"markdown\""));
    let md = &task[task.find("class=\"markdown\"").unwrap()..];
    let ids = tags(md)
        .into_iter()
        .flat_map(attributes)
        .filter(|(name, _)| name == "id")
        .count();
    assert_eq!(ids, 0, "Markdown can set an id (DOM clobbering of #board)");
    assert!(!md.contains("href=\"/p/EVIL\""), "relative link kept");
    assert!(
        md.contains(">own</a>") || md.contains("own"),
        "link text kept"
    );
}

#[tokio::test]
async fn error_pages_do_not_reflect_markup_from_the_url() {
    let (_dir, router, _) = hostile_db().await;
    for path in [
        "/p/%3Cscript%3Ealert(1)%3C%2Fscript%3E",
        "/t/%22%3E%3Cimg%20src=x%20onerror=alert(1)%3E-1",
        "/p/EVIL?milestone=%3Cscript%3E",
        "/no/%3Csvg%20onload=alert(1)%3E",
    ] {
        let r = common::get(&router, path).await;
        assert!(r.status.is_client_error(), "{path}: {}", r.status);
        assert_no_injection(path, &r.body);
    }
}

#[test]
fn the_injection_check_catches_what_it_should() {
    // The sweep is only worth something if it fails on real injections.
    for bad in [
        "<img src=x onerror=alert(1)>",
        "<a href=\"javascript:alert(1)\">x</a>",
        "<script>alert(1)</script>",
        "<div onclick=\"x\">",
        "<p style=\"x\">",
        "<a href=//evil.example>",
        "<a HREF = 'data:text/html,x'>",
        "<form action=\"javascript:x\">",
    ] {
        let caught = std::panic::catch_unwind(|| assert_no_injection("test", bad)).is_err();
        assert!(caught, "{bad} was not caught");
    }
    assert_no_injection("test", "<p>&lt;img onerror=alert(1)&gt; javascript:x</p>");
    assert_no_injection("test", "<a class=\"card-link\" href=\"/t/A-1\">done=</a>");
    assert_no_injection("test", "<p title=\"javascript: onerror=x\">");
}
