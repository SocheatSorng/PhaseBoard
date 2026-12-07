//! Shared helpers for the web tests: a temp database, the real router, and requests sent to
//! it in-process (no socket).

#![allow(dead_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use phaseboard::db;
use phaseboard::net::DEFAULT_PORT;
use phaseboard::repo::{Actor, Repo};
use phaseboard::web;
use tempfile::TempDir;
use tower::ServiceExt;

/// The `Host` header a browser sends to the real server.
pub fn own_host() -> String {
    format!("127.0.0.1:{DEFAULT_PORT}")
}

/// The CSRF token of every test router (one per test binary).
pub fn token() -> web::CsrfToken {
    static TOKEN: std::sync::OnceLock<web::CsrfToken> = std::sync::OnceLock::new();
    TOKEN
        .get_or_init(|| web::CsrfToken::generate().unwrap())
        .clone()
}

/// A fresh temp database, a repo on it (as `mcp`, the way Claude fills it) and the router.
pub async fn app() -> (TempDir, Repo, Router) {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::open(&dir.path().join("t.db")).await.unwrap();
    let writer = Repo::new(pool.clone(), Actor::Mcp);
    let router = web::router(Repo::new(pool, Actor::Web), DEFAULT_PORT, token());
    (dir, writer, router)
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
}

/// Sends any request through the router.
pub async fn send(router: &Router, req: Request<Body>) -> Reply {
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// A browser-like `GET` with the server's own `Host`.
pub async fn get(router: &Router, path: &str) -> Reply {
    let req = Request::get(path)
        .header("host", own_host())
        .body(Body::empty())
        .unwrap();
    send(router, req).await
}

/// A same-origin form post with the CSRF token, the way a browser sends one from our page.
pub async fn post_form(router: &Router, path: &str, fields: &[(&str, &str)]) -> Reply {
    let mut body = form_urlencoded::Serializer::new(String::new());
    body.append_pair("_csrf", token().as_str());
    for (k, v) in fields {
        body.append_pair(k, v);
    }
    let req = Request::post(path)
        .header("host", own_host())
        .header("origin", format!("http://{}", own_host()))
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.finish()))
        .unwrap();
    send(router, req).await
}

use phaseboard::repo::{NewMilestone, NewProject, NewTask, Priority, ProjectPatch, TaskPatch};

/// Fake data: project PLUG with two milestones and tasks across stages, plus an archived
/// project OLD. Returns the ids of PLUG's milestones (phase 1, phase 2).
pub async fn seed(repo: &Repo) -> (i64, i64) {
    repo.create_project(NewProject {
        key: "PLUG".into(),
        name: "PlugPass".into(),
        description: Some("A plug for passes".into()),
    })
    .await
    .unwrap();
    let m1 = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "Phase 1: core".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap()
        .id;
    let m2 = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "Phase 2: web".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap()
        .id;
    let tasks = [
        // (title, stage, milestone, priority, due, tags)
        (
            "Write schema",
            "Done",
            Some(m1),
            Priority::High,
            Some("2000-01-01"),
            vec!["db"],
        ),
        (
            "Prove concurrency",
            "In Progress",
            Some(m1),
            Priority::Urgent,
            Some("2000-01-02"),
            vec!["db", "risk"],
        ),
        (
            "Board page",
            "To Do",
            Some(m2),
            Priority::Medium,
            Some("2999-12-31"),
            vec!["ui"],
        ),
        ("Task page", "To Do", Some(m2), Priority::None, None, vec![]),
        ("Someday", "Backlog", None, Priority::Low, None, vec![]),
    ];
    for (title, stage, milestone, priority, due, tags) in tasks {
        repo.create_task(
            "PLUG",
            NewTask {
                title: title.into(),
                description: Some(format!("# {title}\n\nSome **detail**.")),
                stage: Some(stage.into()),
                milestone_id: milestone,
                priority: Some(priority),
                due_date: due.map(Into::into),
                tags: tags.into_iter().map(Into::into).collect(),
            },
        )
        .await
        .unwrap();
    }
    seed_archived(repo).await;
    (m1, m2)
}

/// An archived task in PLUG and an archived project OLD: both must stay out of sight.
async fn seed_archived(repo: &Repo) {
    let hidden = repo
        .create_task(
            "PLUG",
            NewTask {
                title: "Archived idea".into(),
                ..NewTask::default()
            },
        )
        .await
        .unwrap();
    repo.update_task(
        &hidden.key,
        TaskPatch {
            archived: Some(true),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();

    repo.create_project(NewProject {
        key: "OLD".into(),
        name: "Old project".into(),
        description: None,
    })
    .await
    .unwrap();
    repo.update_project(
        "OLD",
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
}
