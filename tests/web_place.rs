//! Drag-and-drop, server side: the board marks what can be dragged, and
//! `POST /t/{KEY-N}/place` saves a drop and answers with the new board columns.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{Reply, app, get, own_host, seed, send};

/// What `app.js` sends on a drop: the token in a header, the placement in the body.
async fn place(router: &axum::Router, path: &str, body: &str) -> Reply {
    let req = Request::post(path)
        .header("host", own_host())
        .header("origin", format!("http://{}", own_host()))
        .header("sec-fetch-site", "same-origin")
        .header("x-phaseboard-csrf", common::token().as_str())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap();
    send(router, req).await
}

/// The text between `start` and the next `end` after it.
fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let i = s.find(start).unwrap_or_else(|| panic!("{start} not found")) + start.len();
    let j = s[i..].find(end).map_or(s.len(), |j| i + j);
    &s[i..j]
}

#[tokio::test]
async fn the_board_marks_cards_and_columns_for_dragging() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let b = get(&router, "/p/PLUG").await.body;
    assert!(b.contains("data-stage=\"To Do\""), "{b}");
    assert!(b.contains("draggable=\"true\" data-key=\"PLUG-3\""), "{b}");
    assert!(
        b.contains("class=\"card-link\" draggable=\"false\""),
        "the link is not dragged on its own"
    );
    assert!(b.contains("id=\"board-status\""));
    // An archived project's board cannot be dragged.
    let b = get(&router, "/p/OLD").await.body;
    assert!(!b.contains("draggable=\"true\""));
}

#[tokio::test]
async fn a_drop_within_a_column_is_saved_and_returns_the_board() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = place(&router, "/t/PLUG-4/place", "stage=To+Do&before=PLUG-3").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(r.header("content-type").starts_with("text/html"));
    assert!(!r.body.contains("<html"), "a fragment, not a page");
    let todo = between(&r.body, "data-stage=\"To Do\"", "</section>");
    let four = todo.find("PLUG-4").unwrap();
    let three = todo.find("PLUG-3").unwrap();
    assert!(four < three, "{todo}");
    // Exactly what the refresh fragment now shows.
    assert_eq!(r.body, get(&router, "/p/PLUG/board").await.body);
    let log = repo.task_activity("PLUG-4").await.unwrap();
    let last = log.last().unwrap();
    assert_eq!(
        (last.actor.as_str(), last.kind.as_str()),
        ("web", "task.reordered")
    );
}

#[tokio::test]
async fn a_drop_into_another_column_keeps_the_milestone_filter() {
    let (_dir, repo, router) = app().await;
    let (_, m2) = seed(&repo).await;
    let path = format!("/t/PLUG-3/place?milestone={m2}");
    let r = place(&router, &path, "stage=Review").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(between(&r.body, "data-stage=\"Review\"", "</section>").contains("PLUG-3"));
    assert!(
        !r.body.contains("Write schema"),
        "filtered to milestone {m2}"
    );
    assert_eq!(
        r.body,
        get(&router, &format!("/p/PLUG/board?milestone={m2}"))
            .await
            .body
    );
    assert_eq!(repo.get_task("PLUG-3").await.unwrap().stage, "Review");
}

#[tokio::test]
async fn refused_drops_answer_with_a_short_text() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    // The browser's board is stale: PLUG-3 is no longer in To Do.
    repo.move_task("PLUG-3", "Done").await.unwrap();
    for (path, body, status, text) in [
        (
            "/t/PLUG-4/place",
            "stage=To+Do&before=PLUG-3",
            StatusCode::CONFLICT,
            "changed",
        ),
        (
            "/t/PLUG-4/place",
            "stage=Nowhere",
            StatusCode::BAD_REQUEST,
            "has no stage",
        ),
        (
            "/t/PLUG-99/place",
            "stage=Done",
            StatusCode::NOT_FOUND,
            "not found",
        ),
        (
            "/t/PLUG-6/place",
            "stage=Done",
            StatusCode::BAD_REQUEST,
            "archived",
        ),
        (
            "/t/PLUG-4/place",
            "before=PLUG-1",
            StatusCode::BAD_REQUEST,
            "stage",
        ),
        (
            "/t/PLUG-4/place?milestone=abc",
            "stage=Done",
            StatusCode::BAD_REQUEST,
            "milestone",
        ),
    ] {
        let r = place(&router, path, body).await;
        assert_eq!(r.status, status, "{path} {body}: {}", r.body);
        assert!(r.header("content-type").starts_with("text/plain"), "{path}");
        assert!(r.body.contains(text), "{path} {body}: {}", r.body);
        assert!(r.body.len() < 300, "short message: {}", r.body);
    }
    assert_eq!(repo.get_task("PLUG-4").await.unwrap().stage, "To Do");
}

#[tokio::test]
async fn a_bad_board_filter_saves_nothing() {
    // Found in slice 5: the drop was saved, then the bad filter made the answer an error, so
    // the browser said "not moved" about a move that had happened.
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    for query in ["?milestone=abc", "?milestone=999"] {
        let r = place(&router, &format!("/t/PLUG-4/place{query}"), "stage=Done").await;
        assert!(r.status.is_client_error(), "{query}: {}", r.status);
        assert_eq!(
            repo.get_task("PLUG-4").await.unwrap().stage,
            "To Do",
            "{query}"
        );
    }
}

#[tokio::test]
async fn a_drop_needs_the_token() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let req = Request::post("/t/PLUG-4/place")
        .header("host", own_host())
        .header("origin", format!("http://{}", own_host()))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from("stage=Done"))
        .unwrap();
    assert_eq!(send(&router, req).await.status, StatusCode::FORBIDDEN);
    assert_eq!(repo.get_task("PLUG-4").await.unwrap().stage, "To Do");
}

#[tokio::test]
async fn app_js_sends_drops_with_the_token_header() {
    let (_dir, _repo, router) = app().await;
    let js = get(&router, "/static/app.js").await.body;
    assert!(js.contains("X-PhaseBoard-CSRF"));
    assert!(js.contains("/place"));
    assert!(js.contains("dragstart") && js.contains("drop"));
    // No way to run text from the server as code or markup other than the board fragment.
    assert!(!js.contains("eval("));
    assert!(!js.contains("new Function"));
    assert_eq!(js.matches("innerHTML").count(), 1, "only the board swap");
}
