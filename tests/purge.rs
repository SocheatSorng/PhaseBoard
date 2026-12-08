//! Phase 4 purge: the only hard delete. Archived items only, the typed key, a backup first,
//! every child row gone, nothing else touched, foreign keys still valid.

use phaseboard::db;
use phaseboard::error::Error;
use phaseboard::repo::{
    Actor, MilestonePatch, NewMilestone, NewProject, NewTask, ProjectPatch, Repo, TaskPatch,
};
use tempfile::TempDir;

async fn repo() -> (TempDir, Repo) {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::open(&dir.path().join("t.db")).await.unwrap();
    (dir, Repo::new(pool, Actor::Web))
}

/// A project with a milestone and three tagged tasks (the first two in the milestone).
async fn project(repo: &Repo, key: &str) -> i64 {
    repo.create_project(NewProject {
        key: key.into(),
        name: format!("{key} project"),
        description: None,
    })
    .await
    .unwrap();
    let m = repo
        .create_milestone(
            key,
            NewMilestone {
                name: "Phase 1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap()
        .id;
    for i in 1..=3 {
        repo.create_task(
            key,
            NewTask {
                title: format!("Task {i}"),
                milestone_id: (i < 3).then_some(m),
                tags: vec!["db".into(), format!("t{i}")],
                ..NewTask::default()
            },
        )
        .await
        .unwrap();
    }
    m
}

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

async fn archive_milestone(repo: &Repo, id: i64) {
    repo.update_milestone(
        id,
        MilestonePatch {
            archived: Some(true),
            ..MilestonePatch::default()
        },
    )
    .await
    .unwrap();
}

async fn archive_project(repo: &Repo, key: &str) {
    repo.update_project(
        key,
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
}

/// Row counts of every table that belongs to one project.
async fn counts(repo: &Repo, key: &str) -> [i64; 7] {
    let q = |sql: &'static str| {
        let key = key.to_string();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(key)
                .fetch_one(repo.pool())
                .await
                .unwrap()
        }
    };
    [
        q("SELECT COUNT(*) FROM project WHERE key = ?").await,
        q("SELECT COUNT(*) FROM stage WHERE project_id IN (SELECT id FROM project WHERE key = ?)")
            .await,
        q("SELECT COUNT(*) FROM milestone WHERE project_id IN (SELECT id FROM project WHERE key = ?)")
            .await,
        q("SELECT COUNT(*) FROM task WHERE project_id IN (SELECT id FROM project WHERE key = ?)")
            .await,
        q("SELECT COUNT(*) FROM tag WHERE project_id IN (SELECT id FROM project WHERE key = ?)")
            .await,
        q("SELECT COUNT(*) FROM task_tag WHERE task_id IN
             (SELECT t.id FROM task t JOIN project p ON p.id = t.project_id WHERE p.key = ?)")
        .await,
        q("SELECT COUNT(*) FROM activity WHERE project_id IN (SELECT id FROM project WHERE key = ?)")
            .await,
    ]
}

async fn foreign_keys_ok(repo: &Repo) {
    let bad: Vec<(String,)> = sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check")
        .fetch_all(repo.pool())
        .await
        .unwrap();
    assert!(bad.is_empty(), "foreign key violations: {bad:?}");
}

fn backups(dir: &TempDir) -> Vec<std::path::PathBuf> {
    match std::fs::read_dir(dir.path().join("backups")) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn is_invalid(r: &Result<impl std::fmt::Debug, Error>) -> bool {
    matches!(r, Err(Error::Invalid(_)))
}

#[tokio::test]
async fn only_archived_items_can_be_purged() {
    let (dir, repo) = repo().await;
    let m = project(&repo, "PLUG").await;
    assert!(is_invalid(&repo.purge_task("PLUG-1", "PLUG-1").await));
    assert!(is_invalid(&repo.purge_milestone(m, "Phase 1").await));
    assert!(is_invalid(&repo.purge_project("PLUG", "PLUG").await));
    assert!(is_invalid(&repo.purge_preview_task("PLUG-1").await));
    assert_eq!(counts(&repo, "PLUG").await[3], 3);
    assert!(backups(&dir).is_empty(), "no backup for a refused purge");
}

#[tokio::test]
async fn the_typed_key_must_match() {
    let (dir, repo) = repo().await;
    let m = project(&repo, "PLUG").await;
    archive_task(&repo, "PLUG-1").await;
    archive_milestone(&repo, m).await;
    for typed in ["", "PLUG-2", "PLUG", " ", "PLUG-1x"] {
        assert!(
            is_invalid(&repo.purge_task("PLUG-1", typed).await),
            "{typed:?}"
        );
    }
    for typed in ["", "phase 2", "Phase", "1"] {
        assert!(
            is_invalid(&repo.purge_milestone(m, typed).await),
            "{typed:?}"
        );
    }
    assert_eq!(counts(&repo, "PLUG").await[3], 3);
    assert_eq!(backups(&dir).len(), 0);
    // Keys are not case-sensitive and spaces around are ignored.
    repo.purge_task("PLUG-1", " plug-1 ").await.unwrap();
}

#[tokio::test]
async fn purging_a_task_removes_its_rows_and_leaves_one_record() {
    let (dir, repo) = repo().await;
    project(&repo, "PLUG").await;
    project(&repo, "OTHER").await;
    let other = counts(&repo, "OTHER").await;
    archive_task(&repo, "PLUG-2").await;

    let preview = repo.purge_preview_task("PLUG-2").await.unwrap();
    assert_eq!(preview.confirm, "PLUG-2");
    assert_eq!(preview.tasks, 1);
    assert!(preview.activity >= 2, "{preview:?}");

    let done = repo.purge_task("PLUG-2", "PLUG-2").await.unwrap();
    assert!(matches!(
        repo.get_task("PLUG-2").await,
        Err(Error::NotFound(_))
    ));
    let tag_links: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM task_tag WHERE task_id NOT IN (SELECT id FROM task)",
    )
    .fetch_one(repo.pool())
    .await
    .unwrap();
    assert_eq!(tag_links, 0);
    let c = counts(&repo, "PLUG").await;
    assert_eq!(c[3], 2, "two tasks left");
    assert_eq!(c[5], 4, "their four tag links left");
    assert_eq!(
        other,
        counts(&repo, "OTHER").await,
        "other project untouched"
    );
    assert!(repo.get_task("PLUG-1").await.is_ok() && repo.get_task("PLUG-3").await.is_ok());
    foreign_keys_ok(&repo).await;

    // One record in the project's activity: key and title, nothing else.
    let log = repo.project_activity("PLUG").await.unwrap();
    let last = log.last().unwrap();
    assert_eq!(last.kind, "task.purged");
    assert_eq!(last.actor, "web");
    assert_eq!(last.task_key, None);
    assert_eq!(
        last.detail,
        serde_json::json!({ "key": "PLUG-2", "title": "Task 2" })
    );
    assert!(
        log.iter().all(|a| a.task_key.as_deref() != Some("PLUG-2")),
        "the task's own history is gone"
    );

    // The task number is never reused.
    let next = repo
        .create_task(
            "PLUG",
            NewTask {
                title: "New".into(),
                ..NewTask::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(next.key, "PLUG-4");

    assert_eq!(backups(&dir), std::slice::from_ref(&done.backup));
}

#[tokio::test]
async fn purging_a_milestone_keeps_its_tasks() {
    let (_dir, repo) = repo().await;
    let m = project(&repo, "PLUG").await;
    project(&repo, "OTHER").await;
    let other = counts(&repo, "OTHER").await;
    archive_milestone(&repo, m).await;
    let v1 = repo.get_task("PLUG-1").await.unwrap().version;

    let preview = repo.purge_preview_milestone(m).await.unwrap();
    assert_eq!(preview.confirm, "Phase 1");
    assert_eq!(preview.tasks, 2, "tasks that lose the milestone");

    repo.purge_milestone(m, "Phase 1").await.unwrap();
    assert!(matches!(
        repo.get_milestone(m).await,
        Err(Error::NotFound(_))
    ));
    let t1 = repo.get_task("PLUG-1").await.unwrap();
    assert_eq!(t1.milestone_id, None);
    assert!(
        t1.version > v1,
        "open edit forms must not re-save the old milestone"
    );
    let c = counts(&repo, "PLUG").await;
    assert_eq!((c[2], c[3]), (0, 3));
    assert_eq!(other, counts(&repo, "OTHER").await);
    let dangling: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activity WHERE milestone_id IS NOT NULL
           AND milestone_id NOT IN (SELECT id FROM milestone)",
    )
    .fetch_one(repo.pool())
    .await
    .unwrap();
    assert_eq!(dangling, 0);
    foreign_keys_ok(&repo).await;
    // The tasks' own history stays.
    assert!(
        repo.task_activity("PLUG-1")
            .await
            .unwrap()
            .iter()
            .any(|a| a.kind == "task.created")
    );
    let last = repo.project_activity("PLUG").await.unwrap().pop().unwrap();
    assert_eq!(last.kind, "milestone.purged");
    assert_eq!(last.milestone_id, None);
    assert_eq!(last.detail["name"], "Phase 1");
    assert_eq!(last.detail["tasks_detached"], 2);
}

#[tokio::test]
async fn purging_a_project_removes_everything_of_it_and_nothing_else() {
    let (dir, repo) = repo().await;
    project(&repo, "PLUG").await;
    project(&repo, "OTHER").await;
    let other = counts(&repo, "OTHER").await;
    archive_project(&repo, "PLUG").await;

    let preview = repo.purge_preview_project("PLUG").await.unwrap();
    assert_eq!(preview.confirm, "PLUG");
    assert_eq!((preview.milestones, preview.tasks), (1, 3));
    assert_eq!(preview.activity, counts(&repo, "PLUG").await[6]);

    assert!(is_invalid(&repo.purge_project("PLUG", "OTHER").await));
    let done = repo.purge_project("PLUG", "plug").await.unwrap();
    assert_eq!(counts(&repo, "PLUG").await, [0; 7]);
    assert_eq!(other, counts(&repo, "OTHER").await);
    assert!(matches!(
        repo.get_project("PLUG").await,
        Err(Error::NotFound(_))
    ));
    foreign_keys_ok(&repo).await;
    assert_eq!(backups(&dir).len(), 1);

    // The backup is a whole, valid database that still has the project.
    let copy = db::open(&done.backup).await.unwrap();
    let check: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert_eq!(check, "ok");
    let restored = Repo::new(copy, Actor::Web);
    assert_eq!(counts(&restored, "PLUG").await[3], 3);

    // The key is free again.
    project(&repo, "PLUG").await;
}

#[tokio::test]
async fn items_inside_an_archived_project_are_purged_with_the_project() {
    let (_dir, repo) = repo().await;
    let m = project(&repo, "PLUG").await;
    archive_task(&repo, "PLUG-1").await;
    archive_milestone(&repo, m).await;
    archive_project(&repo, "PLUG").await;
    assert!(is_invalid(&repo.purge_task("PLUG-1", "PLUG-1").await));
    assert!(is_invalid(&repo.purge_milestone(m, "Phase 1").await));
    assert_eq!(counts(&repo, "PLUG").await[3], 3);
}

#[tokio::test]
async fn unknown_items_are_not_found() {
    let (_dir, repo) = repo().await;
    assert!(matches!(
        repo.purge_task("NOPE-1", "NOPE-1").await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        repo.purge_milestone(99, "x").await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        repo.purge_project("NOPE", "NOPE").await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn each_purge_writes_its_own_backup() {
    let (dir, repo) = repo().await;
    project(&repo, "PLUG").await;
    archive_task(&repo, "PLUG-1").await;
    archive_task(&repo, "PLUG-2").await;
    let a = repo.purge_task("PLUG-1", "PLUG-1").await.unwrap().backup;
    let b = repo.purge_task("PLUG-2", "PLUG-2").await.unwrap().backup;
    assert_ne!(a, b);
    assert_eq!(backups(&dir).len(), 2);
    assert!(a.starts_with(dir.path().join("backups")));
    let name = a.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("phaseboard-") && name.ends_with("-PLUG-1.db"),
        "{name}"
    );
}
