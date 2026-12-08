//! Phase 4 search: key, title, description and tags across projects; wildcards match
//! literally; archived only when asked; long queries refused politely.

mod common;

use axum::http::StatusCode;
use common::get;
use phaseboard::error::Error;
use phaseboard::repo::{NewProject, NewTask, Repo, TaskPatch};

async fn keys(repo: &Repo, q: &str, archived: bool) -> Vec<String> {
    let mut k: Vec<String> = repo
        .search_tasks(q, archived)
        .await
        .unwrap()
        .into_iter()
        .map(|h| h.key)
        .collect();
    k.sort();
    k
}

async fn task(repo: &Repo, project: &str, title: &str, description: &str, tags: &[&str]) {
    repo.create_task(
        project,
        NewTask {
            title: title.into(),
            description: Some(description.into()),
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            ..NewTask::default()
        },
    )
    .await
    .unwrap();
}

async fn setup() -> (tempfile::TempDir, Repo, axum::Router) {
    let (dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    repo.create_project(NewProject {
        key: "DOCS".into(),
        name: "Docs".into(),
        description: None,
    })
    .await
    .unwrap();
    task(&repo, "DOCS", "Price list", "Save 50% today", &[]).await;
    task(&repo, "DOCS", "Snake", "use snake_case names", &["naming"]).await;
    task(&repo, "DOCS", "Paths", r"C:\Temp folder", &[]).await;
    (dir, repo, router)
}

#[tokio::test]
async fn finds_by_key_title_description_and_tag_in_every_project() {
    let (_dir, repo, _router) = setup().await;
    assert_eq!(keys(&repo, "plug-3", false).await, ["PLUG-3"]);
    assert_eq!(keys(&repo, "BOARD PAGE", false).await, ["PLUG-3"]);
    assert_eq!(keys(&repo, "save 50", false).await, ["DOCS-1"]);
    assert_eq!(keys(&repo, "naming", false).await, ["DOCS-2"]);
    assert_eq!(keys(&repo, "risk", false).await, ["PLUG-2"]);
    // "detail" is in every seeded PLUG description (and the archived task's has none).
    assert_eq!(keys(&repo, "detail", false).await.len(), 5);
    assert_eq!(keys(&repo, "  ", false).await, Vec::<String>::new());
    assert_eq!(
        keys(&repo, "nothing like this", false).await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn wildcards_match_literally() {
    let (_dir, repo, _router) = setup().await;
    assert_eq!(keys(&repo, "%", false).await, ["DOCS-1"]);
    assert_eq!(keys(&repo, "50%", false).await, ["DOCS-1"]);
    assert_eq!(keys(&repo, "_", false).await, ["DOCS-2"]);
    assert_eq!(keys(&repo, "snake_c", false).await, ["DOCS-2"]);
    assert_eq!(keys(&repo, "snake%c", false).await, Vec::<String>::new());
    assert_eq!(keys(&repo, r"C:\Temp", false).await, ["DOCS-3"]);
    assert_eq!(keys(&repo, r"\", false).await, ["DOCS-3"]);
    assert_eq!(keys(&repo, r"\%", false).await, Vec::<String>::new());
}

#[tokio::test]
async fn archived_tasks_and_projects_only_when_asked() {
    let (_dir, repo, _router) = setup().await;
    // PLUG-6 is archived; OLD is an archived project.
    task(&repo, "DOCS", "Archived thing", "", &[]).await;
    repo.update_task(
        "DOCS-4",
        TaskPatch {
            archived: Some(true),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(keys(&repo, "archived", false).await, Vec::<String>::new());
    assert_eq!(keys(&repo, "archived", true).await, ["DOCS-4", "PLUG-6"]);
}

#[tokio::test]
async fn newest_change_first_and_at_most_fifty() {
    let (_dir, repo, _router) = common::app().await;
    repo.create_project(NewProject {
        key: "MANY".into(),
        name: "Many".into(),
        description: None,
    })
    .await
    .unwrap();
    for i in 1..=60 {
        task(&repo, "MANY", &format!("item {i}"), "", &[]).await;
    }
    repo.update_task(
        "MANY-3",
        TaskPatch {
            title: Some("item three".into()),
            ..TaskPatch::default()
        },
    )
    .await
    .unwrap();
    let hits = repo.search_tasks("item", false).await.unwrap();
    assert_eq!(hits.len(), 50);
    assert_eq!(hits[0].key, "MANY-3");
    assert_eq!(hits[1].key, "MANY-60");
}

#[tokio::test]
async fn long_queries_are_refused() {
    let (_dir, repo, router) = setup().await;
    let long = "a".repeat(201);
    assert!(matches!(
        repo.search_tasks(&long, false).await,
        Err(Error::Invalid(_))
    ));
    assert!(repo.search_tasks(&"é".repeat(200), false).await.is_ok());
    let r = get(&router, &format!("/search?q={long}")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body.contains("search must be at most 200 characters"));
    assert!(r.body.contains("aria-invalid=\"true\""));
}

#[tokio::test]
async fn search_page_lists_hits_with_excerpts() {
    let (_dir, _repo, router) = setup().await;
    // Every page has the box.
    for path in ["/", "/p/PLUG", "/t/PLUG-1"] {
        let body = get(&router, path).await.body;
        assert!(body.contains("action=\"/search\""), "{path}");
    }
    let empty = get(&router, "/search").await;
    assert_eq!(empty.status, StatusCode::OK);
    assert!(!empty.body.contains("search-results"));

    let r = get(&router, "/search?q=snake_case").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("href=\"/t/DOCS-2\""));
    assert!(r.body.contains("use snake_case names"), "excerpt");
    assert!(
        r.body.contains("value=\"snake_case\""),
        "query kept in the box"
    );
    assert!(r.body.contains("1 task,"));

    let none = get(&router, "/search?q=zzzz").await.body;
    assert!(none.contains("No tasks contain"));
    assert!(none.contains("archived ones were not searched"));

    let archived = get(&router, "/search?q=archived&archived=1").await.body;
    assert!(archived.contains("href=\"/t/PLUG-6\""));
    assert!(archived.contains("checked"));
    // Markdown shows as plain text, never rendered.
    let md = get(&router, "/search?q=detail").await.body;
    assert!(md.contains("**detail**"), "raw Markdown in the excerpt");
    assert!(!md.contains("<strong>"));
}
