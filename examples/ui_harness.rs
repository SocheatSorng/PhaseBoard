//! UI harness: serves the real web UI on fake data, for screenshots and design passes.
//!
//! - The database is a new temp file filled with made-up projects; your real data in
//!   `%LOCALAPPDATA%\PhaseBoard` is never opened.
//! - It listens on 127.0.0.1:7879 (not 7878), so it never clashes with a real `serve`.
//! - Ctrl+C stops it and deletes the temp database.
//!
//! Run: `cargo run --example ui_harness` (see `tools/ui-harness/README.md`).

use std::error::Error;

use phaseboard::db;
use phaseboard::repo::{
    Actor, NewMilestone, NewProject, NewTask, Priority, ProjectPatch, Repo, TaskPatch,
};

/// The harness port: next to the real one, never the same.
const PORT: u16 = 7879;

const LONG_DESCRIPTION: &str = "\
## What this task covers

The board must stay readable with **many** cards and long titles. This description shows the
Markdown the task page keeps:

- lists, with `inline code`
- [a link](https://example.com/docs) that opens safely
- ~~struck~~ text and *emphasis*

```rust
fn main() {
    println!(\"code blocks scroll sideways when they are long enough to need it, like this one\");
}
```

| Column | Meaning |
| ------ | ------- |
| Stage  | Where the task is |
| Due    | When it is needed |

<script>alert('raw HTML is shown as text')</script>
";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::Builder::new()
        .prefix("phaseboard-ui-harness-")
        .tempdir()?;
    let path = dir.path().join("harness.db");
    let pool = db::open(&path).await?;
    seed(&Repo::new(pool.clone(), Actor::Mcp)).await?;
    eprintln!("UI harness database (fake data): {}", path.display());
    eprintln!("To change it over MCP, run phaseboard mcp with PHASEBOARD_DB set to that path.");
    phaseboard::web::serve(Repo::new(pool.clone(), Actor::Web), PORT).await?;
    pool.close().await;
    Ok(())
}

struct T {
    title: &'static str,
    stage: &'static str,
    milestone: usize,
    priority: Priority,
    due: Option<&'static str>,
    tags: &'static [&'static str],
}

const TASKS: &[T] = &[
    T {
        title: "Schema and migrations",
        stage: "Done",
        milestone: 1,
        priority: Priority::High,
        due: Some("2026-11-20"),
        tags: &["db"],
    },
    T {
        title: "Two processes write the same file without lock errors",
        stage: "Done",
        milestone: 1,
        priority: Priority::Urgent,
        due: Some("2026-11-25"),
        tags: &["db", "risk"],
    },
    T {
        title: "MCP server with list/create/update/move tools",
        stage: "Review",
        milestone: 1,
        priority: Priority::High,
        due: Some("2026-11-30"),
        tags: &["mcp"],
    },
    T {
        title: "Host guard and security headers",
        stage: "In Progress",
        milestone: 2,
        priority: Priority::Urgent,
        due: Some("2026-12-01"),
        tags: &["security", "web"],
    },
    T {
        title: "Project list with open and done counts",
        stage: "In Progress",
        milestone: 2,
        priority: Priority::Medium,
        due: Some("2026-12-20"),
        tags: &["web"],
    },
    T {
        title: "Kanban board with a column per stage, cards showing key, title, priority, tags, due date and milestone, filtered by milestone",
        stage: "To Do",
        milestone: 2,
        priority: Priority::Medium,
        due: Some("2026-12-22"),
        tags: &["web", "ui", "board"],
    },
    T {
        title: "Task page with Markdown and activity",
        stage: "To Do",
        milestone: 2,
        priority: Priority::Low,
        due: None,
        tags: &["web"],
    },
    T {
        title: "Auto-refresh",
        stage: "To Do",
        milestone: 2,
        priority: Priority::None,
        due: None,
        tags: &[],
    },
    T {
        title: "Drag and drop between stages",
        stage: "Backlog",
        milestone: 3,
        priority: Priority::Medium,
        due: None,
        tags: &["web", "ui"],
    },
    T {
        title: "CSRF tokens",
        stage: "Backlog",
        milestone: 3,
        priority: Priority::High,
        due: None,
        tags: &["security"],
    },
    T {
        title: "Search",
        stage: "Backlog",
        milestone: 0,
        priority: Priority::None,
        due: None,
        tags: &[],
    },
    T {
        title: "Keyboard shortcuts",
        stage: "Backlog",
        milestone: 0,
        priority: Priority::Low,
        due: Some("2027-03-01"),
        tags: &["ui"],
    },
];

async fn seed(repo: &Repo) -> Result<(), Box<dyn Error>> {
    repo.create_project(NewProject {
        key: "PLUG".into(),
        name: "PlugPass".into(),
        description: Some(
            "Sign in to Windows with a USB key. A made-up project for the UI harness.".into(),
        ),
    })
    .await?;
    let mut milestones = Vec::new();
    for (name, due) in [
        ("Phase 1: database core + MCP", Some("2026-11-30")),
        ("Phase 2: web read views", Some("2026-12-24")),
        ("Phase 3: web editing", None),
    ] {
        let m = repo
            .create_milestone(
                "PLUG",
                NewMilestone {
                    name: name.into(),
                    description: None,
                    due_date: due.map(Into::into),
                },
            )
            .await?;
        milestones.push(m.id);
    }
    for (i, t) in TASKS.iter().enumerate() {
        repo.create_task(
            "PLUG",
            NewTask {
                title: t.title.into(),
                description: Some(if i == 5 {
                    LONG_DESCRIPTION.into()
                } else {
                    format!("Short note for **{}**.", t.title)
                }),
                stage: Some(t.stage.into()),
                milestone_id: t
                    .milestone
                    .checked_sub(1)
                    .and_then(|m| milestones.get(m).copied()),
                priority: Some(t.priority),
                due_date: t.due.map(Into::into),
                tags: t.tags.iter().map(|s| (*s).to_string()).collect(),
            },
        )
        .await?;
    }
    // A few web-side changes, so the activity log shows both actors.
    let web = Repo::new(repo.pool().clone(), Actor::Web);
    web.move_task("PLUG-4", "In Progress").await?;
    web.update_task(
        "PLUG-6",
        TaskPatch {
            priority: Some(Priority::High),
            ..TaskPatch::default()
        },
    )
    .await?;
    repo.move_task("PLUG-6", "In Progress").await?;

    for (key, name, archived) in [
        ("SHELF", "ShelfDrop", false),
        ("DRIVE", "DriveSync", false),
        ("OLD", "An old archived project", true),
    ] {
        repo.create_project(NewProject {
            key: key.into(),
            name: name.into(),
            description: None,
        })
        .await?;
        repo.create_task(
            key,
            NewTask {
                title: "First task".into(),
                ..NewTask::default()
            },
        )
        .await?;
        if archived {
            repo.update_project(
                key,
                ProjectPatch {
                    archived: Some(true),
                    ..ProjectPatch::default()
                },
            )
            .await?;
        }
    }
    Ok(())
}
