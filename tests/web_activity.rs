//! Phase 4 readable activity: the project activity page, its filter and its links.

mod common;

use axum::http::StatusCode;
use common::get;
use phaseboard::repo::{Actor, Repo, TaskPatch};

fn rows(body: &str) -> Vec<&str> {
    let start = body.find("class=\"activity-log").unwrap();
    let end = start + body[start..].find("</ol>").unwrap();
    body[start..end].split("<li>").skip(1).collect()
}

#[tokio::test]
async fn project_activity_is_newest_first_with_links() {
    let (_dir, repo, router) = common::app().await;
    let (m1, _) = common::seed(&repo).await;
    let web = Repo::new(repo.pool().clone(), Actor::Web);
    web.move_task("PLUG-1", "Review").await.unwrap();

    let board = get(&router, "/p/PLUG").await.body;
    assert!(board.contains("href=\"/p/PLUG/activity\""));

    let r = get(&router, "/p/PLUG/activity").await;
    assert_eq!(r.status, StatusCode::OK);
    let rows = rows(&r.body);
    assert!(rows[0].contains("moved from Done to Review"), "{}", rows[0]);
    assert!(rows[0].contains("actor actor-web"));
    assert!(rows[0].contains("href=\"/t/PLUG-1\""));
    let last = rows.last().unwrap();
    assert!(last.contains("created the project"), "{last}");
    assert!(
        rows.iter()
            .any(|r| r.contains(&format!("href=\"/m/{m1}/edit\"")) && r.contains("Phase 1: core")),
        "milestone rows link to the milestone"
    );
    // Nothing from the other project.
    assert!(!r.body.contains("Old project"));
}

#[tokio::test]
async fn actor_filter_shows_one_side() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let web = Repo::new(repo.pool().clone(), Actor::Web);
    web.update_task(
        "PLUG-1",
        TaskPatch {
            title: Some("Renamed".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();

    let only_web = get(&router, "/p/PLUG/activity?actor=web").await;
    let web_rows = rows(&only_web.body);
    assert_eq!(web_rows.len(), 1);
    assert!(web_rows[0].contains("renamed from Write schema to Renamed"));
    assert!(only_web.body.contains("aria-current=\"page\">You (web)"));

    let only_mcp = get(&router, "/p/PLUG/activity?actor=mcp").await.body;
    assert!(rows(&only_mcp).iter().all(|r| r.contains("actor-mcp")));
    assert!(!only_mcp.contains("Renamed"));

    let r = get(&router, "/p/PLUG/activity?actor=root").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        get(&router, "/p/NOPE/activity").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_page_shows_at_most_the_limit() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    for i in 0..210 {
        repo.update_task(
            "PLUG-5",
            TaskPatch {
                title: Some(format!("t{i}")),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap();
    }
    let body = get(&router, "/p/PLUG/activity").await.body;
    let rows = rows(&body);
    assert_eq!(rows.len(), 200);
    assert!(rows[0].contains("renamed from t208 to t209"));
    assert!(body.contains("The latest 200 changes are shown."));
}

#[tokio::test]
async fn purges_and_unknown_kinds_are_listed() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let web = Repo::new(repo.pool().clone(), Actor::Web);
    web.purge_task("PLUG-6", "PLUG-6").await.unwrap();
    // A row from a future version: shown as its kind and JSON.
    sqlx::query(
        "INSERT INTO activity (project_id, actor, kind, detail)
         SELECT id, 'mcp', 'project.exploded', '{\"why\":\"test\"}' FROM project WHERE key = 'PLUG'",
    )
    .execute(repo.pool())
    .await
    .unwrap();
    let body = get(&router, "/p/PLUG/activity").await.body;
    let rows = rows(&body);
    assert!(
        rows[0].contains("project.exploded {&#34;why&#34;:&#34;test&#34;}"),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].contains("purged task PLUG-6 \u{201c}Archived idea\u{201d}"),
        "{}",
        rows[1]
    );
    assert!(
        !rows[1].contains("href=\"/t/PLUG-6\""),
        "no link to a purged task"
    );
}

#[tokio::test]
async fn error_messages_are_sentences() {
    let (_dir, _repo, router) = common::app().await;
    let r = get(&router, "/p/NOPE").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.body.contains("Project NOPE not found"), "{}", r.body);
    let r = get(&router, "/t/NOPE-1/purge").await;
    assert!(r.body.contains("Task NOPE-1 not found"), "{}", r.body);
}
