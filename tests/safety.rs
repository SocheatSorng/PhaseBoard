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
fn nothing_is_hard_deleted_outside_purge() {
    // Only the task<->tag link rows may be deleted (when a task's tags are replaced), except
    // in the purge module, which deletes archived items after a backup (tests/purge.rs).
    let mut purge_seen = false;
    for (file, code) in sources() {
        let upper = code.to_ascii_uppercase();
        if Path::new(&file).ends_with("src/repo/purge.rs") {
            purge_seen = true;
            assert!(!upper.contains("DROP TABLE"), "{file}: contains DROP TABLE");
            continue;
        }
        for (i, _) in upper.match_indices("DELETE FROM") {
            let rest = upper[i + "DELETE FROM".len()..].trim_start();
            assert!(
                rest.starts_with("TASK_TAG "),
                "{file}: hard delete outside task_tag"
            );
        }
        assert!(!upper.contains("DROP TABLE"), "{file}: contains DROP TABLE");
    }
    assert!(purge_seen, "src/repo/purge.rs not found");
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
    // Nor can any tool reach a purge indirectly.
    let mcp =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp.rs")).unwrap();
    assert!(!mcp.contains("purge_"), "src/mcp.rs calls a purge");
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
            // Our own forms: the milestone filter (GET) and the edit forms (POST to ourselves;
            // their `action` is checked as a URL below).
            // Phase 4: the header's search box (exactly this tag).
            let ours = banned == "form"
                && (lower.starts_with("<form class=\"filter\"")
                    || lower.starts_with("<form class=\"edit-form\" method=\"post\"")
                    || tag
                        == "<form class=\"search\" role=\"search\" method=\"get\" action=\"/search\">"
                    // and the shortcut list's Close button (closes the dialog, sends nothing).
                    || tag == "<form method=\"dialog\">");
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
        // Phase 3 pages: every form shows stored text in `value`s and `<textarea>`s.
        "/new".to_string(),
        "/p/EVIL/edit".to_string(),
        "/p/EVIL/new".to_string(),
        "/p/EVIL/milestones".to_string(),
        "/p/EVIL/milestones/new".to_string(),
        format!("/m/{m}/edit"),
        "/t/EVIL-1/edit".to_string(),
        "/p/GONE/edit".to_string(),
        // Phase 4 pages.
        "/p/EVIL/activity".to_string(),
        "/p/EVIL/activity?actor=mcp".to_string(),
        // Every hostile task matches "script"; the query itself is shown back too.
        "/search?q=script&archived=1".to_string(),
    ];
    for path in &pages {
        let r = common::get(&router, path).await;
        assert_eq!(r.status, axum::http::StatusCode::OK, "{path}");
        // Shown as text (askama escapes `<` as `&#60;`, the Markdown renderer as `&lt;`).
        // The two empty "new" forms show no stored text at all.
        let shows_stored_text = !matches!(path.as_str(), "/new" | "/p/EVIL/milestones/new");
        assert!(
            !shows_stored_text
                || r.body.contains("&#60;script&#62;")
                || r.body.contains("&lt;script&gt;"),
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

// ---------------------------------------------------------------------------------------------
// Phase 3: forms and the write guard.

/// A route from `web::ROUTES` with its placeholders filled in for the hostile database.
fn concrete(route: &str, milestone: i64) -> String {
    route
        .replace("{KEY-N}", "EVIL-1")
        .replace("{KEY}", "EVIL")
        .replace("{id}", &milestone.to_string())
}

fn post_routes() -> Vec<&'static str> {
    let routes: Vec<&str> = phaseboard::web::ROUTES
        .iter()
        .filter(|(_, methods, _)| methods.split(", ").any(|m| m == "POST"))
        .map(|(path, _, _)| *path)
        .collect();
    assert!(routes.len() >= 7, "too few POST routes: {routes:?}");
    routes
}

async fn activity_rows(router_db: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM activity")
        .fetch_one(router_db)
        .await
        .unwrap()
}

/// A forged request: (`Origin`, `Sec-Fetch-Site`, header token, form token).
type Forgery<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
);

#[tokio::test]
async fn forged_requests_to_every_write_route_are_refused() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    let (_dir, repo, router) = common::app().await;
    repo.create_project(phaseboard::repo::NewProject {
        key: "EVIL".into(),
        name: "x".into(),
        description: None,
    })
    .await
    .unwrap();
    let m = repo
        .create_milestone(
            "EVIL",
            phaseboard::repo::NewMilestone {
                name: "m".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .id;
    repo.create_task(
        "EVIL",
        phaseboard::repo::NewTask {
            title: "t".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let before = activity_rows(repo.pool()).await;
    let own = format!("http://{}", common::own_host());
    let token = common::token();
    let wrong = phaseboard::web::CsrfToken::generate().unwrap();
    let body = "key=NEW&name=x&title=x&stage=Done&version=1";
    let forgeries: [Forgery; 7] = [
        // A cross-site form post: the browser sends the attacker's Origin, no token.
        (Some("http://evil.example"), Some("cross-site"), None, None),
        // Even with a stolen-looking token, a foreign or missing Origin fails.
        (
            Some("http://evil.example"),
            None,
            Some(token.as_str()),
            None,
        ),
        (None, None, None, Some(token.as_str())),
        (Some("null"), None, None, Some(token.as_str())),
        // Our Origin, but no token or a wrong one.
        (Some(own.as_str()), None, None, None),
        (Some(own.as_str()), None, Some(wrong.as_str()), None),
        (Some(own.as_str()), None, None, Some(wrong.as_str())),
    ];
    for route in post_routes() {
        let path = concrete(route, m);
        for (i, (origin, site, header, field)) in forgeries.iter().enumerate() {
            let mut req = Request::post(&path)
                .header("host", common::own_host())
                .header("content-type", "application/x-www-form-urlencoded");
            if let Some(o) = origin {
                req = req.header("origin", *o);
            }
            if let Some(s) = site {
                req = req.header("sec-fetch-site", *s);
            }
            if let Some(h) = header {
                req = req.header("x-phaseboard-csrf", *h);
            }
            let body = match field {
                Some(t) => format!("{body}&_csrf={t}"),
                None => body.to_string(),
            };
            let r = common::send(&router, req.body(Body::from(body)).unwrap()).await;
            assert_eq!(r.status, StatusCode::FORBIDDEN, "{route} forgery {i}");
        }
        // The control: a real request reaches the handler (so the sweep hits real routes).
        let r = common::post_form(&router, &path, &[("name", "")]).await;
        assert!(
            ![
                StatusCode::FORBIDDEN,
                StatusCode::NOT_FOUND,
                StatusCode::METHOD_NOT_ALLOWED
            ]
            .contains(&r.status),
            "{route}: a genuine request got {}",
            r.status
        );
    }
    // The controls above only sent invalid input: nothing at all was written.
    assert_eq!(
        activity_rows(repo.pool()).await,
        before,
        "a write got through"
    );
}

#[tokio::test]
async fn read_only_routes_take_no_post() {
    use axum::http::StatusCode;
    let (_dir, repo, router) = common::app().await;
    repo.create_project(phaseboard::repo::NewProject {
        key: "EVIL".into(),
        name: "x".into(),
        description: None,
    })
    .await
    .unwrap();
    for (route, methods, _) in phaseboard::web::ROUTES {
        if methods.contains("POST") {
            continue;
        }
        let r = common::post_form(&router, &concrete(route, 1), &[("x", "1")]).await;
        assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED, "POST {route}");
    }
}

#[tokio::test]
async fn refused_forms_do_not_let_input_inject_markup() {
    // A 400 or 409 page shows the input again: it must be escaped like stored text.
    let (_dir, router, m) = hostile_db().await;
    let h = hostile();
    let m_s = m.to_string();
    let cases: Vec<(String, Vec<(&str, &str)>)> = vec![
        // Invalid (an empty or control-character title) and every field hostile.
        (
            "/p/EVIL/new".into(),
            vec![
                ("title", "\u{1}"),
                ("description", &h),
                ("stage", &h),
                ("milestone", &h),
                ("priority", &h),
                ("due_date", &h),
                ("tags", &h),
            ],
        ),
        (
            "/t/EVIL-1/edit".into(),
            vec![
                ("title", &h),
                ("description", &h),
                ("tags", &h),
                ("version", "1"),
            ],
        ),
        (
            "/new".into(),
            vec![("key", &h), ("name", &h), ("description", &h)],
        ),
        ("/p/EVIL/edit".into(), vec![("name", &h), ("version", "1")]),
        (
            "/p/EVIL/milestones/new".into(),
            vec![("name", &h), ("due_date", &h), ("description", &h)],
        ),
        (
            format!("/m/{m_s}/edit"),
            vec![("name", &h), ("due_date", &h), ("version", "1")],
        ),
    ];
    for (path, fields) in &cases {
        let r = common::post_form(&router, path, fields).await;
        assert!(
            r.status.is_client_error(),
            "{path}: {} {}",
            r.status,
            r.body
        );
        assert!(
            r.body.contains("<form class=\"edit-form\""),
            "{path}: form shown again"
        );
        assert_no_injection(path, &r.body);
    }
    // A drop answers with plain text, never markup.
    let r = common::post_form(&router, "/t/EVIL-1/place", &[("stage", &h)]).await;
    assert!(
        r.header("content-type").starts_with("text/plain"),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn purge_pages_do_not_let_stored_text_or_input_inject_markup() {
    let (dir, router, m) = hostile_db().await;
    // Archive the hostile task and milestone so their purge pages show (GONE already is).
    let pool = phaseboard::db::open(&dir.path().join("t.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE task SET archived = 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE milestone SET archived = 1")
        .execute(&pool)
        .await
        .unwrap();
    let h = hostile();
    for path in [
        "/t/EVIL-1/purge".to_string(),
        format!("/m/{m}/purge"),
        "/p/GONE/purge".to_string(),
    ] {
        let r = common::get(&router, &path).await;
        assert_eq!(r.status, axum::http::StatusCode::OK, "{path}");
        assert!(
            r.body.contains("&#60;script&#62;"),
            "{path}: hostile text not shown"
        );
        assert_no_injection(&path, &r.body);
        // A wrong typed key shows the page again; the message names the hostile name.
        // (Not the hostile text alone: that is the milestone's name, so it would confirm.)
        let typed = format!("{h} x");
        let r = common::post_form(&router, &path, &[("confirm", &typed)]).await;
        assert_eq!(r.status, axum::http::StatusCode::BAD_REQUEST, "{path}");
        assert_no_injection(&path, &r.body);
    }
    // The lists that link to them.
    for path in ["/t/EVIL-1", "/p/EVIL/milestones", "/?archived=1"] {
        let r = common::get(&router, path).await;
        assert!(r.body.contains("/purge\""), "{path}: no purge link");
        assert_no_injection(path, &r.body);
    }
}

#[tokio::test]
async fn activity_sentences_do_not_let_stored_text_inject_markup() {
    // Real kinds (not the hostile_db's overwritten ones), so every sentence is built from
    // hostile titles, names, stages and tags.
    use phaseboard::repo::{MilestonePatch, NewMilestone, NewProject, NewTask, TaskPatch};
    let (_dir, repo, router) = common::app().await;
    // Short enough for every name and title limit.
    let h = "<script>alert(1)</script> \"><img src=x onerror=alert(1)> '><svg onload=x>";
    let line = |s: &str| s.to_string();
    let tag = "<b>x</b>";
    repo.create_project(NewProject {
        key: "EVIL".into(),
        name: line(h),
        description: None,
    })
    .await
    .unwrap();
    let m = repo
        .create_milestone(
            "EVIL",
            NewMilestone {
                name: line(h),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap()
        .id;
    repo.create_task(
        "EVIL",
        NewTask {
            title: line(h),
            tags: vec![tag.into()],
            ..NewTask::default()
        },
    )
    .await
    .unwrap();
    repo.update_task(
        "EVIL-1",
        TaskPatch {
            title: Some(format!("{} 2", line(h))),
            milestone_id: Some(Some(m)),
            tags: Some(vec!["\"><img src=x onerror=alert(1)>".into()]),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    repo.update_milestone(
        m,
        MilestonePatch {
            name: Some(format!("{} 3", line(h))),
            ..MilestonePatch::default()
        },
    )
    .await
    .unwrap();
    for path in ["/t/EVIL-1", "/p/EVIL/activity"] {
        let r = common::get(&router, path).await;
        assert_eq!(r.status, axum::http::StatusCode::OK, "{path}");
        assert!(r.body.contains("renamed from"), "{path}: sentences shown");
        assert!(
            r.body.contains("&#60;script&#62;"),
            "{path}: hostile text shown"
        );
        assert_no_injection(path, &r.body);
    }
}

#[tokio::test]
async fn search_does_not_reflect_markup_from_the_query() {
    let (_dir, router, _) = hostile_db().await;
    for q in HOSTILE {
        let mut path = String::from("/search?q=");
        path.extend(form_urlencoded::byte_serialize(q.as_bytes()));
        let r = common::get(&router, &path).await;
        assert!(r.status.is_success(), "{q}: {}", r.status);
        assert_no_injection(&path, &r.body);
    }
    // Too long: refused, and the query shown back is still escaped.
    let long = "<script>alert(1)</script>".repeat(10);
    let mut path = String::from("/search?q=");
    path.extend(form_urlencoded::byte_serialize(long.as_bytes()));
    let r = common::get(&router, &path).await;
    assert_eq!(r.status, axum::http::StatusCode::BAD_REQUEST);
    assert_no_injection(&path, &r.body);
}
