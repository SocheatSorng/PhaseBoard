//! Phase 3 repository writes: version checks (stale edits are refused, never overwritten), a
//! stage change inside an edit, and `place_task` for drag-and-drop.

use phaseboard::db;
use phaseboard::error::Error;
use phaseboard::repo::{
    Actor, MilestonePatch, NewMilestone, NewProject, NewTask, ProjectPatch, Repo, TaskFilter,
    TaskPatch,
};
use tempfile::TempDir;

async fn repo() -> (TempDir, Repo) {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::open(&dir.path().join("t.db")).await.unwrap();
    (dir, Repo::new(pool, Actor::Web))
}

/// Project PLUG with tasks PLUG-1..=n, all in To Do, in order.
async fn plug(repo: &Repo, n: usize) {
    repo.create_project(NewProject {
        key: "PLUG".into(),
        name: "PlugPass".into(),
        description: None,
    })
    .await
    .unwrap();
    for i in 1..=n {
        repo.create_task(
            "PLUG",
            NewTask {
                title: format!("Task {i}"),
                stage: Some("To Do".into()),
                ..NewTask::default()
            },
        )
        .await
        .unwrap();
    }
}

/// Task keys of one stage, in board order.
async fn column(repo: &Repo, stage: &str) -> Vec<String> {
    repo.list_tasks(
        "PLUG",
        TaskFilter {
            stage: Some(stage.into()),
            include_archived: true,
            ..TaskFilter::default()
        },
    )
    .await
    .unwrap()
    .into_iter()
    .map(|t| t.key)
    .collect()
}

/// Positions of one stage, in board order.
async fn positions(repo: &Repo, stage: &str) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT t.position FROM task t JOIN stage s ON s.id = t.stage_id
         WHERE s.name = ? ORDER BY t.position",
    )
    .bind(stage)
    .fetch_all(repo.pool())
    .await
    .unwrap()
}

/// `(actor, kind, detail)` of every activity row of a task, oldest first.
async fn log(repo: &Repo, key: &str) -> Vec<(String, String, serde_json::Value)> {
    repo.task_activity(key)
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.actor, a.kind, a.detail))
        .collect()
}

fn is_changed(e: &Error) -> bool {
    matches!(e, Error::Changed(_))
}

// ---------- version checks ----------

#[tokio::test]
async fn a_stale_task_edit_is_refused_and_changes_nothing() {
    let (_d, repo) = repo().await;
    plug(&repo, 1).await;
    let opened = repo.get_task("PLUG-1").await.unwrap();
    // Someone else (Claude over MCP) edits it after the form was opened.
    let mcp = Repo::new(repo.pool().clone(), Actor::Mcp);
    mcp.update_task(
        "PLUG-1",
        TaskPatch {
            title: Some("Claude's title".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    let before = log(&repo, "PLUG-1").await.len();
    let err = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                title: Some("My title".into()),
                expected_version: Some(opened.version),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(is_changed(&err), "{err:?}");
    assert!(
        err.to_string().contains("changed since you opened it"),
        "{err}"
    );
    assert!(err.is_user_error());
    let now = repo.get_task("PLUG-1").await.unwrap();
    assert_eq!(now.title, "Claude's title", "never overwritten");
    assert_eq!(log(&repo, "PLUG-1").await.len(), before, "nothing logged");
}

#[tokio::test]
async fn a_current_version_saves_and_bumps_it() {
    let (_d, repo) = repo().await;
    plug(&repo, 1).await;
    let opened = repo.get_task("PLUG-1").await.unwrap();
    let saved = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                title: Some("Renamed".into()),
                expected_version: Some(opened.version),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(saved.title, "Renamed");
    assert_eq!(saved.version, opened.version + 1);
    // The old version is now stale, even for a save that changes nothing.
    let err = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                title: Some("Renamed".into()),
                expected_version: Some(opened.version),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(is_changed(&err), "{err:?}");
}

#[tokio::test]
async fn stale_project_and_milestone_edits_are_refused() {
    let (_d, repo) = repo().await;
    plug(&repo, 0).await;
    let p = repo.get_project("PLUG").await.unwrap();
    repo.update_project(
        "PLUG",
        ProjectPatch {
            name: Some("Other".into()),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
    let err = repo
        .update_project(
            "PLUG",
            ProjectPatch {
                name: Some("Mine".into()),
                expected_version: Some(p.version),
                ..ProjectPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(is_changed(&err), "{err:?}");
    assert_eq!(repo.get_project("PLUG").await.unwrap().name, "Other");

    let m = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "M1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    repo.update_milestone(
        m.id,
        MilestonePatch {
            name: Some("M2".into()),
            ..MilestonePatch::default()
        },
    )
    .await
    .unwrap();
    let err = repo
        .update_milestone(
            m.id,
            MilestonePatch {
                name: Some("M3".into()),
                expected_version: Some(m.version),
                ..MilestonePatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(is_changed(&err), "{err:?}");
    assert_eq!(repo.get_milestone(m.id).await.unwrap().name, "M2");
    // The current version works.
    let current = repo.get_milestone(m.id).await.unwrap();
    let saved = repo
        .update_milestone(
            m.id,
            MilestonePatch {
                name: Some("M3".into()),
                expected_version: Some(current.version),
                ..MilestonePatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(saved.name, "M3");
}

// ---------- stage in an edit ----------

#[tokio::test]
async fn an_edit_can_change_the_stage_and_logs_a_move() {
    let (_d, repo) = repo().await;
    plug(&repo, 2).await;
    let t = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                stage: Some("done".into()),
                title: Some("Shipped".into()),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(t.stage, "Done");
    assert!(t.done);
    assert_eq!(t.title, "Shipped");
    let rows = log(&repo, "PLUG-1").await;
    let kinds: Vec<&str> = rows.iter().map(|(_, k, _)| k.as_str()).collect();
    assert_eq!(kinds, ["task.created", "task.moved", "task.updated"]);
    assert_eq!(rows[1].0, "web");
    assert_eq!(rows[1].2["from"], "To Do");
    assert_eq!(rows[1].2["to"], "Done");
    assert!(rows[2].2.get("stage").is_none(), "the move is its own row");
    assert_eq!(column(&repo, "To Do").await, ["PLUG-2"]);

    // Only the stage: just a move. The same stage: nothing at all.
    repo.update_task(
        "PLUG-1",
        TaskPatch {
            stage: Some("Review".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    repo.update_task(
        "PLUG-1",
        TaskPatch {
            stage: Some("Review".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    let kinds: Vec<String> = log(&repo, "PLUG-1")
        .await
        .into_iter()
        .map(|r| r.1)
        .collect();
    assert_eq!(
        kinds,
        ["task.created", "task.moved", "task.updated", "task.moved"]
    );
}

#[tokio::test]
async fn an_unknown_stage_in_an_edit_changes_nothing() {
    let (_d, repo) = repo().await;
    plug(&repo, 1).await;
    let err = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                stage: Some("Nowhere".into()),
                title: Some("Changed".into()),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err:?}");
    assert_eq!(repo.get_task("PLUG-1").await.unwrap().title, "Task 1");
}

// ---------- place_task ----------

#[tokio::test]
async fn reorder_within_a_column_keeps_positions_dense() {
    let (_d, repo) = repo().await;
    plug(&repo, 4).await;
    // Move PLUG-4 to the top.
    let t = repo
        .place_task("PLUG-4", "To Do", Some("PLUG-1"))
        .await
        .unwrap();
    assert_eq!(t.stage, "To Do");
    assert_eq!(
        column(&repo, "To Do").await,
        ["PLUG-4", "PLUG-1", "PLUG-2", "PLUG-3"]
    );
    assert_eq!(positions(&repo, "To Do").await, [1, 2, 3, 4]);
    // Move PLUG-1 to the bottom (no card after it).
    repo.place_task("PLUG-1", "To Do", None).await.unwrap();
    assert_eq!(
        column(&repo, "To Do").await,
        ["PLUG-4", "PLUG-2", "PLUG-3", "PLUG-1"]
    );
    // Move PLUG-2 down one, before PLUG-1.
    repo.place_task("PLUG-2", "To Do", Some("PLUG-1"))
        .await
        .unwrap();
    assert_eq!(
        column(&repo, "To Do").await,
        ["PLUG-4", "PLUG-3", "PLUG-2", "PLUG-1"]
    );
    assert_eq!(positions(&repo, "To Do").await, [1, 2, 3, 4]);
    let rows = log(&repo, "PLUG-4").await;
    let last = rows.last().unwrap();
    assert_eq!(last.1, "task.reordered");
    assert_eq!(last.2["stage"], "To Do");
    assert_eq!(last.2["before"], "PLUG-1");
}

#[tokio::test]
async fn place_across_columns_renumbers_both() {
    let (_d, repo) = repo().await;
    plug(&repo, 3).await;
    repo.move_task("PLUG-3", "Review").await.unwrap();
    repo.place_task("PLUG-1", "Review", Some("PLUG-3"))
        .await
        .unwrap();
    assert_eq!(column(&repo, "Review").await, ["PLUG-1", "PLUG-3"]);
    assert_eq!(column(&repo, "To Do").await, ["PLUG-2"]);
    assert_eq!(positions(&repo, "Review").await, [1, 2]);
    assert_eq!(positions(&repo, "To Do").await, [1]);
    let last = log(&repo, "PLUG-1").await.pop().unwrap();
    assert_eq!(last.1, "task.moved");
    assert_eq!(last.2["from"], "To Do");
    assert_eq!(last.2["to"], "Review");
    assert_eq!(last.2["before"], "PLUG-3");
    // Into an empty column.
    let t = repo.place_task("PLUG-2", "Done", None).await.unwrap();
    assert!(t.done);
    assert_eq!(column(&repo, "Done").await, ["PLUG-2"]);
}

#[tokio::test]
async fn a_placement_that_changes_nothing_is_not_logged() {
    let (_d, repo) = repo().await;
    plug(&repo, 3).await;
    let before = log(&repo, "PLUG-2").await.len();
    let t0 = repo.get_task("PLUG-2").await.unwrap();
    // Already right before PLUG-3; and before itself.
    let t = repo
        .place_task("PLUG-2", "To Do", Some("PLUG-3"))
        .await
        .unwrap();
    repo.place_task("PLUG-2", "To Do", Some("PLUG-2"))
        .await
        .unwrap();
    assert_eq!(t.version, t0.version);
    assert_eq!(log(&repo, "PLUG-2").await.len(), before);
    assert_eq!(column(&repo, "To Do").await, ["PLUG-1", "PLUG-2", "PLUG-3"]);
}

#[tokio::test]
async fn a_stale_neighbour_is_a_conflict() {
    let (_d, repo) = repo().await;
    plug(&repo, 3).await;
    // The browser still shows PLUG-3 in To Do, but Claude moved it to Review.
    repo.move_task("PLUG-3", "Review").await.unwrap();
    let err = repo
        .place_task("PLUG-1", "To Do", Some("PLUG-3"))
        .await
        .unwrap_err();
    assert!(is_changed(&err), "{err:?}");
    assert_eq!(column(&repo, "To Do").await, ["PLUG-1", "PLUG-2"]);
}

#[tokio::test]
async fn place_refuses_bad_input() {
    let (_d, repo) = repo().await;
    plug(&repo, 2).await;
    repo.create_project(NewProject {
        key: "OTHER".into(),
        name: "Other".into(),
        description: None,
    })
    .await
    .unwrap();
    repo.create_task(
        "OTHER",
        NewTask {
            title: "x".into(),
            stage: Some("To Do".into()),
            ..NewTask::default()
        },
    )
    .await
    .unwrap();
    for (key, stage, before) in [
        ("PLUG-1", "Nowhere", None),
        ("PLUG-1", "To Do", Some("OTHER-1")),
        ("PLUG-1", "To Do", Some("not a key")),
        ("PLUG-1", "To Do", Some("PLUG-99")),
        ("PLUG-99", "To Do", None),
        ("bad", "To Do", None),
    ] {
        let err = repo.place_task(key, stage, before).await.unwrap_err();
        assert!(err.is_user_error(), "{key} {stage} {before:?}: {err:?}");
    }
    assert_eq!(column(&repo, "To Do").await, ["PLUG-1", "PLUG-2"]);
}

#[tokio::test]
async fn archived_tasks_keep_their_place_but_are_not_neighbours() {
    let (_d, repo) = repo().await;
    plug(&repo, 3).await;
    repo.update_task(
        "PLUG-2",
        TaskPatch {
            archived: Some(true),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    // The board shows PLUG-1, PLUG-3; drop PLUG-1 below PLUG-3.
    repo.place_task("PLUG-1", "To Do", None).await.unwrap();
    assert_eq!(
        positions(&repo, "To Do").await,
        [1, 2, 3],
        "dense and unique"
    );
    let visible: Vec<String> = repo
        .list_tasks(
            "PLUG",
            TaskFilter {
                stage: Some("To Do".into()),
                ..TaskFilter::default()
            },
        )
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.key)
        .collect();
    assert_eq!(visible, ["PLUG-3", "PLUG-1"]);
    // An archived task cannot be the card you drop before, nor be dragged.
    assert!(is_changed(
        &repo
            .place_task("PLUG-3", "To Do", Some("PLUG-2"))
            .await
            .unwrap_err()
    ));
    assert!(
        repo.place_task("PLUG-2", "Done", None)
            .await
            .unwrap_err()
            .is_user_error()
    );
}

#[tokio::test]
async fn an_archived_project_is_read_only_for_new_writes() {
    let (_d, repo) = repo().await;
    plug(&repo, 2).await;
    repo.update_project(
        "PLUG",
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
    let err = repo.place_task("PLUG-1", "Done", None).await.unwrap_err();
    assert!(err.to_string().contains("archived"), "{err}");
    let err = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                stage: Some("Done".into()),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("archived"), "{err}");
    assert_eq!(column(&repo, "To Do").await, ["PLUG-1", "PLUG-2"]);
}

#[tokio::test]
async fn an_archived_project_cannot_be_renamed_until_unarchived() {
    // From the phase 3 security review: update_project let an archived project be renamed.
    let (_d, repo) = repo().await;
    plug(&repo, 0).await;
    let archive = ProjectPatch {
        archived: Some(true),
        ..ProjectPatch::default()
    };
    repo.update_project("PLUG", archive).await.unwrap();
    for patch in [
        ProjectPatch {
            name: Some("Renamed".into()),
            ..ProjectPatch::default()
        },
        ProjectPatch {
            description: Some("Changed".into()),
            archived: Some(true),
            ..ProjectPatch::default()
        },
    ] {
        let err = repo.update_project("PLUG", patch).await.unwrap_err();
        assert!(err.to_string().contains("archived"), "{err}");
    }
    let p = repo.get_project("PLUG").await.unwrap();
    assert_eq!((p.name.as_str(), p.archived), ("PlugPass", true));
    // The same save may unarchive and rename.
    let p = repo
        .update_project(
            "PLUG",
            ProjectPatch {
                name: Some("Renamed".into()),
                archived: Some(false),
                ..ProjectPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((p.name.as_str(), p.archived), ("Renamed", false));
}
