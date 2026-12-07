//! Editing from the web: forms, POST-redirect-GET, validation and conflict pages, driven
//! through the real router against a temp database with fake data.

mod common;

use axum::http::StatusCode;
use common::{app, get, post_form, seed};
use phaseboard::repo::{Repo, TaskPatch};

/// The fields of a full task form, as a browser sends them, with `changes` applied.
fn task_fields<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
        ("title", "Board page"),
        ("description", "# Board page\n\nSome **detail**."),
        ("stage", "To Do"),
        ("milestone", ""),
        ("priority", "medium"),
        ("due_date", ""),
        ("tags", "ui"),
    ];
    for (k, v) in changes {
        match fields.iter_mut().find(|(name, _)| name == k) {
            Some(f) => f.1 = v,
            None => fields.push((k, v)),
        }
    }
    fields
}

async fn activity_kinds(repo: &Repo, key: &str) -> Vec<(String, String)> {
    repo.task_activity(key)
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.actor, a.kind))
        .collect()
}

// ---------- new task ----------

#[tokio::test]
async fn new_task_form_offers_the_projects_choices() {
    let (_dir, repo, router) = app().await;
    let (m1, m2) = seed(&repo).await;
    let r = get(&router, "/p/PLUG/new").await;
    assert_eq!(r.status, StatusCode::OK);
    let b = &r.body;
    assert!(
        b.contains("<form class=\"edit-form\" method=\"post\" action=\"/p/PLUG/new\">"),
        "{b}"
    );
    assert!(b.contains(&format!(
        "<input type=\"hidden\" name=\"_csrf\" value=\"{}\">",
        common::token().as_str()
    )));
    for stage in ["Backlog", "To Do", "In Progress", "Review", "Done"] {
        assert!(b.contains(&format!(">{stage}</option>")), "{stage}");
    }
    assert!(b.contains(&format!("<option value=\"{m1}\">Phase 1: core</option>")));
    assert!(b.contains(&format!("<option value=\"{m2}\">Phase 2: web</option>")));
    assert!(b.contains("type=\"date\""));
    assert!(
        !b.contains("name=\"archived\""),
        "no archive box on a new task"
    );
    assert!(!b.contains("name=\"version\""));
}

#[tokio::test]
async fn creating_a_task_redirects_to_it_and_logs_web() {
    let (_dir, repo, router) = app().await;
    let (_, m2) = seed(&repo).await;
    let m2 = m2.to_string();
    let r = post_form(
        &router,
        "/p/plug/new",
        &task_fields(&[
            ("title", "  Drag and drop  "),
            ("stage", "In Progress"),
            ("milestone", &m2),
            ("priority", "high"),
            ("due_date", "2030-01-31"),
            ("tags", "ui, web , UI,,"),
        ]),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    assert_eq!(r.header("location"), "/t/PLUG-7");
    let t = repo.get_task("PLUG-7").await.unwrap();
    assert_eq!(t.title, "Drag and drop");
    assert_eq!(t.stage, "In Progress");
    assert_eq!(t.milestone.as_deref(), Some("Phase 2: web"));
    assert_eq!(t.priority.as_str(), "high");
    assert_eq!(t.due_date.as_deref(), Some("2030-01-31"));
    assert_eq!(t.tags, ["ui", "web"]);
    assert_eq!(
        activity_kinds(&repo, "PLUG-7").await,
        [("web".into(), "task.created".into())]
    );
}

#[tokio::test]
async fn an_invalid_new_task_shows_the_form_again_with_the_input() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    for (field, value, message) in [
        ("title", "   ", "title must not be empty"),
        ("due_date", "31/12/2030", "due_date must be a date"),
        ("priority", "huge", "priority must be"),
        ("milestone", "abc", "milestone must be"),
        ("stage", "Nowhere", "has no stage"),
    ] {
        let r = post_form(
            &router,
            "/p/PLUG/new",
            &task_fields(&[(field, value), ("description", "kept text")]),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}: {}", r.body);
        assert!(r.body.contains(message), "{field}: {}", r.body);
        assert!(
            r.body.contains("kept text</textarea>"),
            "{field}: input kept"
        );
        assert!(r.body.contains("role=\"alert\""), "{field}");
    }
    assert!(repo.get_task("PLUG-7").await.is_err(), "nothing created");
}

#[tokio::test]
async fn an_archived_project_takes_no_new_tasks() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let r = post_form(&router, "/p/OLD/new", &task_fields(&[])).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body.contains("archived"), "{}", r.body);
    // And the board offers no "New task" link for it.
    let board = get(&router, "/p/OLD").await.body;
    assert!(!board.contains("href=\"/p/OLD/new\""));
    let board = get(&router, "/p/PLUG").await.body;
    assert!(board.contains("href=\"/p/PLUG/new\""));
}

// ---------- edit task ----------

#[tokio::test]
async fn edit_form_is_filled_with_the_task() {
    let (_dir, repo, router) = app().await;
    let (_, m2) = seed(&repo).await;
    let version = repo.get_task("PLUG-3").await.unwrap().version;
    let r = get(&router, "/t/PLUG-3/edit").await;
    assert_eq!(r.status, StatusCode::OK);
    let b = &r.body;
    assert!(b.contains("action=\"/t/PLUG-3/edit\""));
    assert!(b.contains("name=\"title\""));
    assert!(b.contains("value=\"Board page\""));
    assert!(b.contains("Some **detail**.</textarea>"));
    assert!(b.contains("<option selected>To Do</option>"), "{b}");
    assert!(b.contains(&format!("<option value=\"{m2}\" selected>")));
    assert!(b.contains("<option value=\"medium\" selected>"));
    assert!(b.contains("value=\"2999-12-31\""));
    assert!(b.contains("name=\"tags\"") && b.contains("value=\"ui\""));
    assert!(b.contains("name=\"archived\""));
    assert!(b.contains(&format!("name=\"version\" value=\"{version}\"")));
    // The task page links to it.
    assert!(
        get(&router, "/t/PLUG-3")
            .await
            .body
            .contains("href=\"/t/PLUG-3/edit\"")
    );
}

#[tokio::test]
async fn saving_an_edit_changes_stage_and_fields() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let version = repo.get_task("PLUG-3").await.unwrap().version.to_string();
    let r = post_form(
        &router,
        "/t/PLUG-3/edit",
        &task_fields(&[
            ("title", "Board page, done"),
            ("stage", "done"),
            ("milestone", ""),
            ("due_date", ""),
            ("tags", "ui, shipped"),
            ("version", &version),
        ]),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    assert_eq!(r.header("location"), "/t/PLUG-3");
    let t = repo.get_task("PLUG-3").await.unwrap();
    assert_eq!(t.title, "Board page, done");
    assert_eq!(t.stage, "Done");
    assert_eq!(t.milestone, None, "cleared");
    assert_eq!(t.due_date, None, "cleared");
    assert_eq!(t.tags, ["shipped", "ui"]);
    let kinds = activity_kinds(&repo, "PLUG-3").await;
    assert_eq!(
        kinds[1..],
        [
            ("web".to_string(), "task.moved".to_string()),
            ("web".to_string(), "task.updated".to_string())
        ]
    );
}

#[tokio::test]
async fn archiving_and_unarchiving_from_the_form() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let v = repo.get_task("PLUG-3").await.unwrap().version.to_string();
    let r = post_form(
        &router,
        "/t/PLUG-3/edit",
        &task_fields(&[("archived", "1"), ("version", &v), ("milestone", "")]),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    assert!(repo.get_task("PLUG-3").await.unwrap().archived);
    // An unticked checkbox is not sent at all: that unarchives.
    let v = repo.get_task("PLUG-3").await.unwrap().version.to_string();
    let r = post_form(
        &router,
        "/t/PLUG-3/edit",
        &task_fields(&[("version", &v), ("milestone", "")]),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    assert!(!repo.get_task("PLUG-3").await.unwrap().archived);
}

#[tokio::test]
async fn a_stale_edit_is_refused_with_both_versions_shown() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    let opened = repo.get_task("PLUG-3").await.unwrap().version.to_string();
    // Claude renames it while the form is open.
    repo.update_task(
        "PLUG-3",
        TaskPatch {
            title: Some("Claude's title".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    let now = repo.get_task("PLUG-3").await.unwrap();
    let r = post_form(
        &router,
        "/t/PLUG-3/edit",
        &task_fields(&[("title", "My title"), ("version", &opened)]),
    )
    .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.body);
    let b = &r.body;
    assert!(b.contains("This task changed since you opened it"), "{b}");
    assert!(b.contains("value=\"My title\""), "your input is kept");
    assert!(
        b.contains("Claude&#39;s title"),
        "the current value is shown: {b}"
    );
    assert!(
        b.contains(&format!("name=\"version\" value=\"{}\"", now.version)),
        "saving again is based on the current version"
    );
    assert_eq!(
        repo.get_task("PLUG-3").await.unwrap().title,
        "Claude's title"
    );
}

#[tokio::test]
async fn edit_errors_have_the_right_status() {
    let (_dir, repo, router) = app().await;
    seed(&repo).await;
    assert_eq!(
        get(&router, "/t/PLUG-99/edit").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&router, "/t/nope/edit").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&router, "/p/NOPE/new").await.status,
        StatusCode::NOT_FOUND
    );
    let r = post_form(
        &router,
        "/t/PLUG-99/edit",
        &task_fields(&[("version", "1")]),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = post_form(&router, "/t/PLUG-3/edit", &task_fields(&[("version", "x")])).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_edit_form_keeps_an_archived_milestone_selectable() {
    let (_dir, repo, router) = app().await;
    let (m1, _) = seed(&repo).await;
    repo.update_milestone(
        m1,
        phaseboard::repo::MilestonePatch {
            archived: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // PLUG-2 is in m1: its form shows m1 selected; the new task form does not offer it.
    let r = get(&router, "/t/PLUG-2/edit").await;
    assert!(
        r.body
            .contains(&format!("<option value=\"{m1}\" selected>")),
        "{}",
        r.body
    );
    let r = get(&router, "/p/PLUG/new").await;
    assert!(!r.body.contains(&format!("<option value=\"{m1}\"")));
    // Saving PLUG-2 without touching the milestone works.
    let v = repo.get_task("PLUG-2").await.unwrap().version.to_string();
    let m1s = m1.to_string();
    let r = post_form(
        &router,
        "/t/PLUG-2/edit",
        &task_fields(&[
            ("title", "Prove concurrency"),
            ("stage", "In Progress"),
            ("milestone", &m1s),
            ("version", &v),
        ]),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
}
