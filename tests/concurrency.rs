//! The riskiest assumption of the design: the web server and the MCP process each open their
//! own pool on the same `SQLite` file and write at the same time. Every write must succeed (no
//! `database is locked`), none may be lost, and task numbers must stay unique and gap-free.
//!
//! This file proves it with two independent pools in one process; `tests/mcp.rs` proves it again
//! with two real `phaseboard mcp` processes.

use std::sync::Arc;

use phaseboard::db;
use phaseboard::repo::{Actor, NewProject, NewTask, Repo, TaskFilter, TaskPatch};
use tokio::sync::Barrier;

const WRITERS_PER_POOL: usize = 8;
const TASKS_PER_WRITER: usize = 15;

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn two_pools_write_the_same_file_without_lock_errors_or_lost_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.db");
    // Two pools opened independently, like `serve` and `mcp` in separate processes.
    let web = Repo::new(db::open(&path).await.unwrap(), Actor::Web);
    let mcp = Repo::new(db::open(&path).await.unwrap(), Actor::Mcp);
    web.create_project(NewProject {
        key: "RACE".into(),
        name: "Race".into(),
        description: None,
    })
    .await
    .unwrap();

    let gate = Arc::new(Barrier::new(2 * WRITERS_PER_POOL));
    let mut handles = Vec::new();
    for repo in [&web, &mcp] {
        for w in 0..WRITERS_PER_POOL {
            let (repo, gate) = (repo.clone(), gate.clone());
            handles.push(tokio::spawn(async move {
                gate.wait().await;
                for i in 0..TASKS_PER_WRITER {
                    // create, then update and move it: three writes per task, each a
                    // read-then-write transaction.
                    let t = repo
                        .create_task(
                            "RACE",
                            NewTask {
                                title: format!("w{w} t{i}"),
                                ..NewTask::default()
                            },
                        )
                        .await?;
                    repo.update_task(
                        &t.key,
                        TaskPatch {
                            tags: Some(vec![format!("w{w}"), "shared".into()]),
                            ..TaskPatch::default()
                        },
                    )
                    .await?;
                    repo.move_task(&t.key, if i % 2 == 0 { "In Progress" } else { "Done" })
                        .await?;
                }
                Ok::<_, phaseboard::error::Error>(())
            }));
        }
    }
    let mut errors = Vec::new();
    for h in handles {
        if let Err(e) = h.await.unwrap() {
            errors.push(e.to_string());
        }
    }
    assert!(errors.is_empty(), "writes failed: {errors:?}");

    let total = 2 * WRITERS_PER_POOL * TASKS_PER_WRITER;
    let tasks = web.list_tasks("RACE", TaskFilter::default()).await.unwrap();
    assert_eq!(tasks.len(), total, "lost task creates");
    let mut numbers: Vec<i64> = tasks.iter().map(|t| t.number).collect();
    numbers.sort_unstable();
    let expected: Vec<i64> = (1..=i64::try_from(total).unwrap()).collect();
    assert_eq!(
        numbers, expected,
        "task numbers must be unique and gap-free"
    );
    assert!(
        tasks
            .iter()
            .all(|t| t.tags.len() == 2 && t.stage != "Backlog"),
        "lost updates or moves"
    );

    // 1 project row + 3 rows per task, split between the two actors.
    let by_actor: Vec<(String, i64)> =
        sqlx::query_as("SELECT actor, COUNT(*) FROM activity GROUP BY actor ORDER BY actor")
            .fetch_all(mcp.pool())
            .await
            .unwrap();
    let per_pool = i64::try_from(3 * WRITERS_PER_POOL * TASKS_PER_WRITER).unwrap();
    assert_eq!(
        by_actor,
        [
            ("mcp".to_string(), per_pool),
            ("web".to_string(), per_pool + 1)
        ]
    );
}
