//! Phase 4 purge pages: confirmation with counts, the typed key, `303` back to the list, and
//! nothing removed on a refusal.

mod common;

use axum::http::StatusCode;
use common::{get, post_form};
use phaseboard::error::Error;
use phaseboard::repo::{MilestonePatch, ProjectPatch, Repo, TaskPatch};

async fn archive_task(repo: &Repo, key: &str) {
    repo.update_task(
        key,
        TaskPatch {
            archived: Some(true),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
}

async fn tasks(repo: &Repo) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM task")
        .fetch_one(repo.pool())
        .await
        .unwrap()
}

fn backups(dir: &tempfile::TempDir) -> usize {
    std::fs::read_dir(dir.path().join("backups")).map_or(0, Iterator::count)
}

#[tokio::test]
async fn task_purge_page_shows_what_goes_and_asks_for_the_key() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    // PLUG-6 is the seed's archived task.
    let r = get(&router, "/t/PLUG-6").await;
    assert!(
        r.body.contains("href=\"/t/PLUG-6/purge\""),
        "link on the task page"
    );
    let r = get(&router, "/t/PLUG-6/purge").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("Purge task PLUG-6"));
    assert!(r.body.contains("Archived idea"));
    assert!(r.body.contains("1 task"));
    assert!(r.body.contains("name=\"_csrf\""));
    assert!(r.body.contains("name=\"confirm\""));
    assert!(r.body.contains("backups"));
    // An active task has no link and no page.
    assert!(!get(&router, "/t/PLUG-1").await.body.contains("/purge"));
    let r = get(&router, "/t/PLUG-1/purge").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body.contains("not archived"));
}

#[tokio::test]
async fn wrong_or_missing_key_purges_nothing() {
    let (dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let before = tasks(&repo).await;
    for fields in [vec![], vec![("confirm", "")], vec![("confirm", "PLUG-5")]] {
        let r = post_form(&router, "/t/PLUG-6/purge", &fields).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{fields:?}");
        assert!(r.body.contains("Type PLUG-6 exactly"), "{}", r.body);
        assert!(r.body.contains("aria-invalid=\"true\""));
    }
    assert_eq!(tasks(&repo).await, before);
    assert_eq!(backups(&dir), 0);
}

#[tokio::test]
async fn active_items_cannot_be_purged_by_post() {
    let (dir, repo, router) = common::app().await;
    let (m1, _) = common::seed(&repo).await;
    let before = tasks(&repo).await;
    for (path, key) in [
        ("/t/PLUG-1/purge".to_string(), "PLUG-1"),
        (format!("/m/{m1}/purge"), "Phase 1: core"),
        ("/p/PLUG/purge".to_string(), "PLUG"),
    ] {
        let r = post_form(&router, &path, &[("confirm", key)]).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}");
    }
    assert_eq!(tasks(&repo).await, before);
    assert!(repo.get_milestone(m1).await.is_ok());
    assert_eq!(backups(&dir), 0);
}

#[tokio::test]
async fn purging_a_task_goes_back_to_the_board() {
    let (dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let r = post_form(&router, "/t/PLUG-6/purge", &[("confirm", "plug-6")]).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.header("location"), "/p/PLUG");
    assert!(matches!(
        repo.get_task("PLUG-6").await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        get(&router, "/t/PLUG-6").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(backups(&dir), 1);
    let last = repo.project_activity("PLUG").await.unwrap().pop().unwrap();
    assert_eq!(
        (last.actor.as_str(), last.kind.as_str()),
        ("web", "task.purged")
    );
}

#[tokio::test]
async fn purging_a_milestone_goes_back_to_the_milestones() {
    let (_dir, repo, router) = common::app().await;
    let (m1, m2) = common::seed(&repo).await;
    repo.update_milestone(
        m1,
        MilestonePatch {
            archived: Some(true),
            ..MilestonePatch::default()
        },
    )
    .await
    .unwrap();
    let list = get(&router, "/p/PLUG/milestones").await.body;
    assert!(list.contains(&format!("href=\"/m/{m1}/purge\"")));
    assert!(!list.contains(&format!("href=\"/m/{m2}/purge\"")));
    let page = get(&router, &format!("/m/{m1}/purge")).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("2 tasks stay"), "{}", page.body);

    let r = post_form(
        &router,
        &format!("/m/{m1}/purge"),
        &[("confirm", "Phase 1: core")],
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.header("location"), "/p/PLUG/milestones");
    assert!(repo.get_milestone(m1).await.is_err());
    assert_eq!(repo.get_task("PLUG-1").await.unwrap().milestone_id, None);
}

#[tokio::test]
async fn purging_a_project_goes_back_to_the_archived_list() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let list = get(&router, "/?archived=1").await.body;
    assert!(list.contains("href=\"/p/OLD/purge\""));
    assert!(!list.contains("href=\"/p/PLUG/purge\""));
    let page = get(&router, "/p/OLD/purge").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("0 tasks"));
    let r = post_form(&router, "/p/OLD/purge", &[("confirm", "OLD")]).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.header("location"), "/?archived=1");
    assert!(repo.get_project("OLD").await.is_err());
    assert!(repo.get_project("PLUG").await.is_ok());
}

#[tokio::test]
async fn items_in_an_archived_project_offer_no_purge() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    archive_task(&repo, "PLUG-1").await;
    repo.update_project(
        "PLUG",
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
    assert!(!get(&router, "/t/PLUG-1").await.body.contains("/purge"));
    let r = get(&router, "/t/PLUG-1/purge").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body.contains("purge the whole project"));
}

#[tokio::test]
async fn refusal_pages_read_as_sentences() {
    let (_dir, repo, router) = common::app().await;
    let (m1, _) = common::seed(&repo).await;
    let r = get(&router, &format!("/m/{m1}/purge")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(
        r.body.contains("Milestone Phase 1: core is not archived"),
        "{}",
        r.body
    );
}
