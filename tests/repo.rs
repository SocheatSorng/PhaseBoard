//! Repository behaviour on a temp database: validation, numbering, stages, milestones, tags and
//! the activity row every write must leave.

use phaseboard::db;
use phaseboard::error::Error;
use phaseboard::repo::{
    Actor, MilestonePatch, NewMilestone, NewProject, NewTask, Priority, ProjectPatch, Repo,
    TaskFilter, TaskPatch,
};
use tempfile::TempDir;

async fn repo(actor: Actor) -> (TempDir, Repo) {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::open(&dir.path().join("t.db")).await.unwrap();
    (dir, Repo::new(pool, actor))
}

async fn plug(repo: &Repo) {
    repo.create_project(NewProject {
        key: "plug".into(),
        name: "PlugPass".into(),
        description: Some("A plug".into()),
    })
    .await
    .unwrap();
}

fn task(title: &str) -> NewTask {
    NewTask {
        title: title.into(),
        ..NewTask::default()
    }
}

async fn activity_count(repo: &Repo) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM activity")
        .fetch_one(repo.pool())
        .await
        .unwrap()
}

// ---------- projects ----------

#[tokio::test]
async fn project_gets_default_stages_and_activity() {
    let (_d, repo) = repo(Actor::Web).await;
    plug(&repo).await;
    let p = repo.get_project("PLUG").await.unwrap();
    assert_eq!(p.key, "PLUG");
    let stages: Vec<_> = repo
        .list_stages("plug")
        .await
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.is_done))
        .collect();
    assert_eq!(
        stages,
        [
            ("Backlog".into(), false),
            ("To Do".into(), false),
            ("In Progress".into(), false),
            ("Review".into(), false),
            ("Done".into(), true)
        ]
    );
    let act = repo.project_activity("PLUG").await.unwrap();
    assert_eq!(act.len(), 1);
    assert_eq!(act[0].kind, "project.created");
    assert_eq!(act[0].actor, "web");
}

#[tokio::test]
async fn project_validation_and_conflicts() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    let dup = repo
        .create_project(NewProject {
            key: "PLUG".into(),
            name: "x".into(),
            description: None,
        })
        .await;
    assert!(matches!(dup, Err(Error::Conflict(_))), "{dup:?}");
    for (key, name) in [("P", "ok"), ("PL-UG", "ok"), ("OK", ""), ("OK", "a\nb")] {
        let r = repo
            .create_project(NewProject {
                key: key.into(),
                name: name.into(),
                description: None,
            })
            .await;
        assert!(
            matches!(r, Err(Error::Invalid(_))),
            "{key:?} {name:?}: {r:?}"
        );
    }
    assert!(matches!(
        repo.get_project("NOPE").await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        activity_count(&repo).await,
        1,
        "failed writes leave no activity"
    );
}

#[tokio::test]
async fn project_update_and_archive_are_logged() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    let p = repo
        .update_project(
            "PLUG",
            ProjectPatch {
                name: Some("Plug Pass".into()),
                archived: Some(true),
                ..ProjectPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(p.name, "Plug Pass");
    assert!(p.archived);
    assert!(repo.list_projects(false).await.unwrap().is_empty());
    assert_eq!(repo.list_projects(true).await.unwrap().len(), 1);

    let act = repo.project_activity("PLUG").await.unwrap();
    let last = act.last().unwrap();
    assert_eq!(last.kind, "project.updated");
    assert_eq!(last.actor, "mcp");
    assert_eq!(last.detail["name"]["from"], "PlugPass");
    assert_eq!(last.detail["name"]["to"], "Plug Pass");
    assert_eq!(last.detail["archived"]["to"], true);

    // archived projects take no new tasks or milestones
    assert!(matches!(
        repo.create_task("PLUG", task("x")).await,
        Err(Error::Invalid(_))
    ));
    // a no-op update writes nothing
    let before = activity_count(&repo).await;
    repo.update_project(
        "PLUG",
        ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(activity_count(&repo).await, before);
    assert!(
        repo.update_project("PLUG", ProjectPatch::default())
            .await
            .is_err()
    );
}

// ---------- milestones ----------

#[tokio::test]
async fn milestones_are_ordered_validated_and_logged() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    let m1 = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "Phase 1".into(),
                due_date: Some("2026-12-31".into()),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    let m2 = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "Phase 2".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((m1.position, m2.position), (1, 2));
    assert_eq!(m1.due_date.as_deref(), Some("2026-12-31"));

    let bad = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "x".into(),
                due_date: Some("2026-02-30".into()),
                ..NewMilestone::default()
            },
        )
        .await;
    assert!(matches!(bad, Err(Error::Invalid(_))));

    let m1 = repo
        .update_milestone(
            m1.id,
            MilestonePatch {
                due_date: Some(None),
                archived: Some(true),
                ..MilestonePatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(m1.due_date, None);
    let names: Vec<_> = repo
        .list_milestones("PLUG", false)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert_eq!(names, ["Phase 2"]);
    assert!(matches!(
        repo.update_milestone(
            999,
            MilestonePatch {
                name: Some("x".into()),
                ..MilestonePatch::default()
            }
        )
        .await,
        Err(Error::NotFound(_))
    ));

    let kinds: Vec<_> = repo
        .project_activity("PLUG")
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.kind, a.milestone_id))
        .collect();
    assert_eq!(
        kinds,
        [
            ("project.created".into(), None),
            ("milestone.created".into(), Some(m1.id)),
            ("milestone.created".into(), Some(m2.id)),
            ("milestone.updated".into(), Some(m1.id)),
        ]
    );
}

// ---------- tasks ----------

#[tokio::test]
async fn tasks_are_numbered_per_project() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_project(NewProject {
        key: "DOC".into(),
        name: "Docs".into(),
        description: None,
    })
    .await
    .unwrap();
    let a = repo.create_task("PLUG", task("a")).await.unwrap();
    let b = repo.create_task("PLUG", task("b")).await.unwrap();
    let c = repo.create_task("DOC", task("c")).await.unwrap();
    assert_eq!(
        (a.key.as_str(), b.key.as_str(), c.key.as_str()),
        ("PLUG-1", "PLUG-2", "DOC-1")
    );
    assert_eq!(a.stage, "Backlog");
    assert_eq!((a.position, b.position), (1, 2));
    assert_eq!(repo.get_task("plug-2").await.unwrap().title, "b");
    assert!(matches!(
        repo.get_task("PLUG-9").await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        repo.get_task("PLUG9").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn task_fields_tags_and_activity() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    let m = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "Phase 1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    let t = repo
        .create_task(
            "PLUG",
            NewTask {
                title: "  Build the schema ".into(),
                description: Some("**bold**\n- item".into()),
                stage: Some("to do".into()),
                milestone_id: Some(m.id),
                priority: Some(Priority::High),
                due_date: Some("2026-12-24".into()),
                tags: vec!["db".into(), "DB".into(), "core".into()],
            },
        )
        .await
        .unwrap();
    assert_eq!(t.title, "Build the schema");
    assert_eq!(t.stage, "To Do");
    assert_eq!(t.milestone.as_deref(), Some("Phase 1"));
    assert_eq!(t.priority, Priority::High);
    assert_eq!(t.tags, ["core", "db"]);
    assert!(!t.done);

    let t = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                tags: Some(vec!["db".into(), "risky".into()]),
                milestone_id: Some(None),
                due_date: Some(None),
                priority: Some(Priority::Urgent),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(t.tags, ["db", "risky"]);
    assert_eq!((t.milestone_id, t.due_date.as_deref()), (None, None));

    let act = repo.task_activity("PLUG-1").await.unwrap();
    assert_eq!(act.len(), 2);
    assert_eq!(act[0].kind, "task.created");
    assert_eq!(act[0].task_key.as_deref(), Some("PLUG-1"));
    assert_eq!(act[1].kind, "task.updated");
    assert_eq!(act[1].actor, "mcp");
    assert_eq!(act[1].detail["priority"]["from"], "high");
    assert_eq!(act[1].detail["priority"]["to"], "urgent");
    assert_eq!(
        act[1].detail["tags"]["to"],
        serde_json::json!(["db", "risky"])
    );
    assert!(
        act[1].detail.get("title").is_none(),
        "unchanged fields are not logged"
    );
}

#[tokio::test]
async fn task_refuses_other_projects_milestones_and_unknown_stages() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_project(NewProject {
        key: "DOC".into(),
        name: "Docs".into(),
        description: None,
    })
    .await
    .unwrap();
    let other = repo
        .create_milestone(
            "DOC",
            NewMilestone {
                name: "D1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    let r = repo
        .create_task(
            "PLUG",
            NewTask {
                title: "x".into(),
                milestone_id: Some(other.id),
                ..NewTask::default()
            },
        )
        .await;
    assert!(matches!(r, Err(Error::Invalid(_))), "{r:?}");
    let r = repo
        .create_task(
            "PLUG",
            NewTask {
                title: "x".into(),
                stage: Some("Nope".into()),
                ..NewTask::default()
            },
        )
        .await;
    let Err(Error::Invalid(msg)) = r else {
        panic!("{r:?}")
    };
    assert!(
        msg.contains("Backlog, To Do"),
        "lists the real stages: {msg}"
    );

    repo.create_task("PLUG", task("ok")).await.unwrap();
    let r = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                milestone_id: Some(Some(other.id)),
                ..TaskPatch::default()
            },
        )
        .await;
    assert!(matches!(r, Err(Error::Invalid(_))));
    // numbers are not consumed by failed creates
    assert_eq!(
        repo.create_task("PLUG", task("next")).await.unwrap().number,
        2
    );
}

#[tokio::test]
async fn move_task_including_into_done_is_logged() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_task("PLUG", task("a")).await.unwrap();
    repo.create_task(
        "PLUG",
        NewTask {
            stage: Some("Done".into()),
            ..task("b")
        },
    )
    .await
    .unwrap();
    let a = repo.move_task("PLUG-1", "done").await.unwrap();
    assert_eq!(a.stage, "Done");
    assert!(a.done);
    assert_eq!(a.position, 2, "moved to the bottom of the stage");

    let before = activity_count(&repo).await;
    repo.move_task("PLUG-1", "Done").await.unwrap();
    assert_eq!(
        activity_count(&repo).await,
        before,
        "no-op move writes nothing"
    );

    let act = repo.task_activity("PLUG-1").await.unwrap();
    let last = act.last().unwrap();
    assert_eq!(last.kind, "task.moved");
    assert_eq!(
        last.detail,
        serde_json::json!({"from": "Backlog", "to": "Done"})
    );
    assert_eq!(last.actor, "mcp");
    assert!(matches!(
        repo.move_task("PLUG-1", "Shipped").await,
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn list_tasks_filters_and_archive() {
    let (_d, repo) = repo(Actor::Web).await;
    plug(&repo).await;
    let m = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "P1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    repo.create_task(
        "PLUG",
        NewTask {
            milestone_id: Some(m.id),
            tags: vec!["x".into()],
            ..task("in milestone")
        },
    )
    .await
    .unwrap();
    repo.create_task(
        "PLUG",
        NewTask {
            stage: Some("Review".into()),
            ..task("in review")
        },
    )
    .await
    .unwrap();
    repo.create_task("PLUG", task("archived")).await.unwrap();
    repo.update_task(
        "PLUG-3",
        TaskPatch {
            archived: Some(true),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();

    let titles =
        |v: Vec<phaseboard::repo::Task>| v.into_iter().map(|t| t.title).collect::<Vec<_>>();
    assert_eq!(
        titles(
            repo.list_tasks("PLUG", TaskFilter::default())
                .await
                .unwrap()
        ),
        ["in milestone", "in review"]
    );
    let all = repo
        .list_tasks(
            "PLUG",
            TaskFilter {
                include_archived: true,
                ..TaskFilter::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].tags, ["x"]);
    assert_eq!(
        titles(
            repo.list_tasks(
                "PLUG",
                TaskFilter {
                    milestone_id: Some(m.id),
                    ..TaskFilter::default()
                }
            )
            .await
            .unwrap()
        ),
        ["in milestone"]
    );
    assert_eq!(
        titles(
            repo.list_tasks(
                "PLUG",
                TaskFilter {
                    stage: Some("review".into()),
                    ..TaskFilter::default()
                }
            )
            .await
            .unwrap()
        ),
        ["in review"]
    );
}

#[tokio::test]
async fn foreign_keys_are_enforced_by_the_database() {
    let (_d, repo) = repo(Actor::Web).await;
    plug(&repo).await;
    let r = sqlx::query(
        "INSERT INTO task (project_id, number, title, stage_id, position) VALUES (1, 99, 'x', 9999, 1)",
    )
    .execute(repo.pool())
    .await;
    assert!(
        r.is_err(),
        "a task in a stage that does not exist must be refused"
    );
}

// ---------- security review follow-ups ----------

#[tokio::test]
async fn description_changes_are_logged_by_length_not_text() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_task("PLUG", task("a")).await.unwrap();
    repo.update_task(
        "PLUG-1",
        TaskPatch {
            description: Some("x".repeat(5000)),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    let act = repo.task_activity("PLUG-1").await.unwrap();
    let d = &act.last().unwrap().detail["description"];
    assert_eq!(
        *d,
        serde_json::json!({"changed": true, "from_len": 0, "to_len": 5000})
    );
}

#[tokio::test]
async fn tag_case_changes_outside_ascii_are_not_lost() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_task(
        "PLUG",
        NewTask {
            tags: vec!["É".into()],
            ..task("a")
        },
    )
    .await
    .unwrap();
    let t = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                tags: Some(vec!["é".into()]),
                ..TaskPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(t.tags, ["é"]);
    assert_eq!(repo.task_activity("PLUG-1").await.unwrap().len(), 2);
}

#[tokio::test]
async fn stage_names_are_validated_and_not_echoed_in_full() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    repo.create_task("PLUG", task("a")).await.unwrap();
    let Err(e) = repo.move_task("PLUG-1", &"z".repeat(100_000)).await else {
        panic!()
    };
    assert!(e.to_string().len() < 300, "{e}");
    assert_eq!(
        repo.move_task("PLUG-1", "  review ").await.unwrap().stage,
        "Review"
    );
}

#[tokio::test]
async fn archived_project_is_read_only_until_unarchived() {
    let (_d, repo) = repo(Actor::Mcp).await;
    plug(&repo).await;
    let m = repo
        .create_milestone(
            "PLUG",
            NewMilestone {
                name: "P1".into(),
                ..NewMilestone::default()
            },
        )
        .await
        .unwrap();
    repo.create_task("PLUG", task("a")).await.unwrap();
    let archive = |archived| ProjectPatch {
        archived: Some(archived),
        ..ProjectPatch::default()
    };
    repo.update_project("PLUG", archive(true)).await.unwrap();
    let before = activity_count(&repo).await;

    let r = repo
        .update_task(
            "PLUG-1",
            TaskPatch {
                title: Some("b".into()),
                ..TaskPatch::default()
            },
        )
        .await;
    assert!(
        matches!(&r, Err(Error::Invalid(m)) if m.contains("archived")),
        "{r:?}"
    );
    assert!(matches!(
        repo.move_task("PLUG-1", "Done").await,
        Err(Error::Invalid(_))
    ));
    let r = repo
        .update_milestone(
            m.id,
            MilestonePatch {
                name: Some("x".into()),
                ..MilestonePatch::default()
            },
        )
        .await;
    assert!(matches!(r, Err(Error::Invalid(_))), "{r:?}");
    assert_eq!(
        activity_count(&repo).await,
        before,
        "refused edits write nothing"
    );
    // reads still work
    assert_eq!(repo.get_task("PLUG-1").await.unwrap().title, "a");

    repo.update_project("PLUG", archive(false)).await.unwrap();
    assert_eq!(
        repo.move_task("PLUG-1", "Done").await.unwrap().stage,
        "Done"
    );
}
