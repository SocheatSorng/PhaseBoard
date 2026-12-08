//! The web UI driven through the real router, in-process, against temp databases.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{app, get, own_host, send};

/// Every route the server has, plus a missing one, for rules that must hold everywhere.
const PATHS: &[&str] = &[
    "/",
    "/?archived=1",
    "/p/PLUG",
    "/p/PLUG/board",
    "/t/PLUG-1",
    "/static/app.css",
    "/static/app.js",
    "/no/such/page",
    // Rejected by axum's extractors (duplicate query field, invalid UTF-8 in the path).
    "/?archived=1&archived=2",
    "/t/%FF",
];

#[tokio::test]
async fn foreign_or_missing_host_is_refused_everywhere() {
    let (_dir, _repo, router) = app().await;
    let p = phaseboard::net::DEFAULT_PORT;
    let bad_hosts = [
        Some(format!("evil.example:{p}")),
        Some(format!("127.0.0.1.evil.example:{p}")),
        Some(format!("localhost:{}", p + 1)),
        Some("127.0.0.1".to_string()),
        Some(String::new()),
        None,
    ];
    for path in PATHS {
        for host in &bad_hosts {
            let mut req = Request::get(*path);
            if let Some(h) = host {
                req = req.header("host", h);
            }
            let r = send(&router, req.body(Body::empty()).unwrap()).await;
            assert_eq!(
                r.status,
                StatusCode::MISDIRECTED_REQUEST,
                "{path} with Host {host:?}"
            );
            assert!(
                !r.body.contains("PhaseBoard</title>"),
                "{path}: page leaked"
            );
        }
    }
}

#[tokio::test]
async fn two_host_headers_are_refused() {
    let (_dir, _repo, router) = app().await;
    let req = Request::get("/")
        .header("host", own_host())
        .header("host", "evil.example")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(&router, req).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
}

#[tokio::test]
async fn absolute_form_uri_must_name_this_server() {
    let (_dir, _repo, router) = app().await;
    let req = Request::get("http://evil.example/")
        .header("host", own_host())
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(&router, req).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
}

#[tokio::test]
async fn only_get_head_and_post_are_accepted() {
    let (_dir, _repo, router) = app().await;
    for path in PATHS {
        for method in ["PUT", "PATCH", "DELETE", "OPTIONS"] {
            let req = Request::builder()
                .method(method)
                .uri(*path)
                .header("host", own_host())
                .header("origin", format!("http://{}", own_host()))
                .header("x-phaseboard-csrf", common::token().as_str())
                .body(Body::empty())
                .unwrap();
            let r = send(&router, req).await;
            assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED, "{method} {path}");
            assert_eq!(r.header("allow"), "GET, HEAD, POST", "{method} {path}");
        }
    }
}

#[tokio::test]
async fn a_post_without_the_token_is_refused_everywhere() {
    let (_dir, _repo, router) = app().await;
    for path in PATHS {
        let req = Request::post(*path)
            .header("host", own_host())
            .header("origin", format!("http://{}", own_host()))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("title=x"))
            .unwrap();
        let r = send(&router, req).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "POST {path}");
    }
}

#[tokio::test]
async fn head_is_answered_without_a_body() {
    let (_dir, _repo, router) = app().await;
    let req = Request::head("/")
        .header("host", own_host())
        .body(Body::empty())
        .unwrap();
    let r = send(&router, req).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, "");
}

#[tokio::test]
async fn security_headers_are_on_every_response() {
    let (_dir, _repo, router) = app().await;
    for path in PATHS {
        for host in [own_host(), "evil.example".to_string()] {
            let req = Request::get(*path)
                .header("host", &host)
                .body(Body::empty())
                .unwrap();
            let r = send(&router, req).await;
            let csp = r.header("content-security-policy");
            assert!(csp.contains("default-src 'none'"), "{path} {host}: {csp}");
            assert!(csp.contains("script-src 'self'"), "{path} {host}: {csp}");
            assert!(csp.contains("frame-ancestors 'none'"), "{path} {host}");
            assert!(!csp.contains("unsafe"), "{path} {host}: {csp}");
            assert_eq!(r.header("x-content-type-options"), "nosniff", "{path}");
            assert_eq!(r.header("referrer-policy"), "same-origin", "{path}");
            assert!(!r.header("cache-control").is_empty(), "{path} {host}");
            assert_eq!(
                r.header("cross-origin-resource-policy"),
                "same-origin",
                "{path} {host}"
            );
            assert_eq!(
                r.header("cross-origin-opener-policy"),
                "same-origin",
                "{path} {host}"
            );
            let ct = r.header("content-type");
            assert!(
                ["text/html", "text/plain", "text/css", "text/javascript"]
                    .iter()
                    .any(|t| ct.starts_with(t)),
                "{path} {host}: content-type {ct:?}"
            );
        }
    }
}

#[tokio::test]
async fn unknown_page_is_a_404_page() {
    let (_dir, _repo, router) = app().await;
    let r = get(&router, "/no/such/page").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.header("content-type").starts_with("text/html"));
}

// ---------------------------------------------------------------------------------------------
// serve

#[tokio::test]
async fn serve_reports_a_taken_port() {
    let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = taken.local_addr().unwrap().port();
    let (_dir, repo, _router) = app().await;
    let err = phaseboard::web::serve(repo, port).await.unwrap_err();
    assert!(
        matches!(err, phaseboard::web::ServeError::PortInUse(p) if p == port),
        "{err}"
    );
    assert!(err.to_string().contains("already in use"), "{err}");
}

// ---------------------------------------------------------------------------------------------
// Layout, static files, project list

use common::seed;

#[tokio::test]
async fn static_files_have_the_right_types() {
    let (_dir, _repo, router) = app().await;
    let css = get(&router, "/static/app.css").await;
    assert_eq!(css.status, StatusCode::OK);
    assert_eq!(css.header("content-type"), "text/css; charset=utf-8");
    assert!(css.body.contains("prefers-color-scheme: dark"));
    let js = get(&router, "/static/app.js").await;
    assert_eq!(js.status, StatusCode::OK);
    assert_eq!(js.header("content-type"), "text/javascript; charset=utf-8");
    assert!(js.body.contains("data") && js.body.contains("refresh"));
}

#[tokio::test]
async fn pages_are_html_and_not_cached() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    for path in ["/", "/p/PLUG", "/p/PLUG/board", "/t/PLUG-1"] {
        let r = get(&router, path).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(
            r.header("content-type"),
            "text/html; charset=utf-8",
            "{path}"
        );
        assert_eq!(r.header("cache-control"), "no-store", "{path}");
    }
}

#[tokio::test]
async fn empty_project_list_says_how_to_start() {
    let (_dir, _repo, router) = app().await;
    let r = get(&router, "/").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("No projects yet"), "{}", r.body);
}

#[tokio::test]
async fn project_list_shows_counts_and_hides_archived() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/").await;
    assert!(r.body.contains("href=\"/p/PLUG\""));
    assert!(r.body.contains("PlugPass"));
    // 5 live tasks: 1 in Done, 4 open; the archived task is not counted.
    assert!(r.body.contains("4 open"), "{}", r.body);
    assert!(r.body.contains("1 done"), "{}", r.body);
    assert!(!r.body.contains("Old project"));
    assert!(r.body.contains("href=\"/?archived=1\""));

    let r = get(&router, "/?archived=1").await;
    assert!(r.body.contains("Old project"));
    assert!(r.body.contains("Archived"));
    assert!(r.body.contains("Hide archived"));
}

// ---------------------------------------------------------------------------------------------
// Board

/// The text between `start` and the next `end` after it.
fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let i = s.find(start).unwrap_or_else(|| panic!("{start} not found")) + start.len();
    let j = s[i..].find(end).map_or(s.len(), |j| i + j);
    &s[i..j]
}

#[tokio::test]
async fn board_has_a_column_per_stage_in_order() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/PLUG").await;
    let mut last = 0;
    for stage in ["Backlog", "To Do", "In Progress", "Review", "Done"] {
        let at = r
            .body
            .find(&format!("aria-label=\"{stage}\""))
            .unwrap_or_else(|| panic!("no column {stage}"));
        assert!(at > last, "{stage} out of order");
        last = at;
    }
    assert!(r.body.contains("column is-done"));
}

#[tokio::test]
async fn cards_show_their_fields_in_board_order() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/PLUG").await;
    let todo = between(&r.body, "aria-label=\"To Do\"", "</section>");
    let board = todo.find("Board page").unwrap();
    let task = todo.find("Task page").unwrap();
    assert!(board < task, "position order");
    assert!(todo.contains("href=\"/t/PLUG-3\""));
    assert!(todo.contains("PLUG-3"));
    assert!(todo.contains("priority-medium"));
    assert!(todo.contains("Phase 2: web"));
    assert!(todo.contains("Due 2999-12-31"));
    assert!(todo.contains("<li class=\"tag\">ui</li>"));
    assert!(!todo.contains("is-overdue"));
    let progress = between(&r.body, "aria-label=\"In Progress\"", "</section>");
    assert!(progress.contains("<li class=\"tag\">db</li><li class=\"tag\">risk</li>"));
}

#[tokio::test]
async fn overdue_is_marked_unless_done() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/PLUG").await;
    let progress = between(&r.body, "aria-label=\"In Progress\"", "</section>");
    assert!(progress.contains("due is-overdue"), "{progress}");
    assert!(progress.contains("Overdue 2000-01-02"));
    let done = between(&r.body, "aria-label=\"Done\"", "</section>");
    assert!(done.contains("Due 2000-01-01"), "{done}");
    assert!(!done.contains("is-overdue"), "{done}");
}

#[tokio::test]
async fn archived_tasks_are_hidden_from_the_board() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/PLUG").await;
    assert!(!r.body.contains("Archived idea"));
}

#[tokio::test]
async fn milestone_filter_keeps_only_its_tasks() {
    let (_dir, repo, router) = app().await;
    let (m1, m2) = seed(&repo).await;
    let r = get(&router, &format!("/p/PLUG?milestone={m2}")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("Board page") && r.body.contains("Task page"));
    assert!(!r.body.contains("Write schema") && !r.body.contains("Someday"));
    assert!(
        r.body
            .contains(&format!("<option value=\"{m2}\" selected>"))
    );
    assert!(r.body.contains(&format!("<option value=\"{m1}\">")));
    // The refresh fragment keeps the filter.
    assert!(
        r.body
            .contains(&format!("data-refresh=\"/p/PLUG/board?milestone={m2}\""))
    );
    // "All milestones" (empty value) shows everything.
    let r = get(&router, "/p/PLUG?milestone=").await;
    assert!(r.body.contains("Write schema") && r.body.contains("Board page"));
}

#[tokio::test]
async fn board_errors_have_the_right_status() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    for (path, status) in [
        ("/p/NOPE", StatusCode::NOT_FOUND),
        ("/p/NOPE/board", StatusCode::NOT_FOUND),
        ("/p/bad-key!", StatusCode::BAD_REQUEST),
        ("/p/PLUG?milestone=abc", StatusCode::BAD_REQUEST),
        ("/p/PLUG?milestone=999", StatusCode::NOT_FOUND),
        ("/p/OLD?milestone=1", StatusCode::NOT_FOUND),
        ("/t/PLUG-99", StatusCode::NOT_FOUND),
        ("/t/PLUG", StatusCode::BAD_REQUEST),
        ("/t/PLUG-0", StatusCode::BAD_REQUEST),
    ] {
        let r = get(&router, path).await;
        assert_eq!(r.status, status, "{path}");
        assert!(
            r.body.contains("Back to the projects"),
            "{path}: {}",
            r.body
        );
    }
}

#[tokio::test]
async fn board_page_carries_the_csrf_token() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/PLUG").await;
    let want = format!(
        "<meta name=\"csrf-token\" content=\"{}\">",
        common::token().as_str()
    );
    assert!(r.body.contains(&want), "{}", r.body);
    // Not in the refresh fragment: it is swapped into the page, which already has it.
    let r = get(&router, "/p/PLUG/board").await;
    assert!(!r.body.contains(common::token().as_str()));
}

#[tokio::test]
async fn archived_project_board_says_it_is_read_only() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = get(&router, "/p/old").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("This project is archived"));
}

// ---------------------------------------------------------------------------------------------
// Auto-refresh fragment

#[tokio::test]
async fn fragment_is_exactly_the_boards_contents() {
    let (_dir, repo, router) = app().await;
    let (_, m2) = seed(&repo).await;
    for query in [String::new(), format!("?milestone={m2}")] {
        let page = get(&router, &format!("/p/PLUG{query}")).await;
        let fragment = get(&router, &format!("/p/PLUG/board{query}")).await;
        assert_eq!(fragment.status, StatusCode::OK);
        assert!(!fragment.body.contains("<html"), "fragment is not a page");
        // The board div holds exactly the fragment, nothing before or after it.
        let want = format!(
            "data-refresh=\"/p/PLUG/board{query}\">{}</div>",
            fragment.body
        );
        assert!(page.body.contains(&want), "query {query:?}");
    }
}

#[tokio::test]
async fn fragment_shows_changes_made_over_mcp() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let before = get(&router, "/p/PLUG/board").await.body;
    repo.move_task("PLUG-4", "Review").await.unwrap();
    let after = get(&router, "/p/PLUG/board").await.body;
    assert_ne!(before, after);
    assert!(between(&after, "aria-label=\"Review\"", "</section>").contains("PLUG-4"));
}

// ---------------------------------------------------------------------------------------------
// Task page

#[tokio::test]
async fn task_page_shows_fields_markdown_and_activity() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    repo.move_task("PLUG-2", "Review").await.unwrap();
    let r = get(&router, "/t/plug-2").await;
    assert_eq!(r.status, StatusCode::OK);
    let b = &r.body;
    assert!(b.contains("Prove concurrency"));
    assert!(b.contains("href=\"/p/PLUG\""));
    assert!(b.contains("<dd>Review</dd>"), "{b}");
    assert!(b.contains("priority-urgent"));
    assert!(b.contains("Phase 1: core"));
    assert!(b.contains("Overdue 2000-01-02"));
    assert!(b.contains("<h1>Prove concurrency</h1>"), "Markdown heading");
    assert!(b.contains("<strong>detail</strong>"), "Markdown bold");
    let log = between(b, "class=\"activity-log\"", "</ol>");
    // Sentences, not JSON (phase 4).
    let created = log.find("created \u{201c}Prove concurrency\u{201d} in In Progress");
    let moved = log.find("moved from In Progress to Review");
    assert!(created.is_some() && moved.is_some(), "{log}");
    assert!(created < moved, "oldest first");
    assert!(!log.contains("&#34;from&#34;"), "raw JSON shown: {log}");
    assert!(log.contains("actor actor-mcp"));
    assert!(log.contains(" UTC</time>"));
    assert!(log.contains("<time datetime=\"20"), "{log}");
}

#[tokio::test]
async fn task_page_marks_web_actor_and_archived_tasks() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let web = phaseboard::repo::Repo::new(repo.pool().clone(), phaseboard::repo::Actor::Web);
    web.move_task("PLUG-5", "To Do").await.unwrap();
    let r = get(&router, "/t/PLUG-5").await;
    assert!(r.body.contains("actor actor-web"));
    let r = get(&router, "/t/PLUG-6").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("This task is archived"));
    assert!(r.body.contains("No description."));
}

#[test]
fn archived_items_are_muted_on_the_name_only() {
    // Phase 4: opacity on a whole archived row dimmed its badges and muted text below 4.5:1.
    let css = include_str!("../static/app.css");
    for rule in css.split('}') {
        if rule.contains("is-archived") {
            assert!(
                !rule.contains("opacity"),
                "archived rule uses opacity: {rule}"
            );
        }
    }
    assert!(css.contains(".project.is-archived .project-name"));
}
