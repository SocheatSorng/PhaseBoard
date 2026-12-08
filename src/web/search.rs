//! `GET /search`: tasks across all projects by key, title, description or tag. The header of
//! every page has the search box that comes here.

use askama::Template;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::AppState;
use super::pages::{PageError, render};
use crate::error::Error;
use crate::repo::search::{SEARCH_LIMIT, SEARCH_MAX, excerpt};

/// How long an excerpt is, in characters.
const EXCERPT_WIDTH: usize = 160;

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct SearchQuery {
    q: String,
    archived: Option<String>,
}

struct Hit {
    key: String,
    title: String,
    project_key: String,
    project_name: String,
    stage: String,
    done: bool,
    archived: bool,
    excerpt: String,
}

#[derive(Template)]
#[template(path = "search.html")]
struct SearchPage {
    q: String,
    archived: bool,
    /// False before anything was searched (an empty box).
    searched: bool,
    hits: Vec<Hit>,
    error: Option<String>,
    limit: i64,
    max: usize,
}

pub(super) async fn search(
    State(app): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Response, PageError> {
    let archived = query.archived.is_some();
    let q = query.q.trim().to_string();
    let mut page = SearchPage {
        searched: !q.is_empty(),
        q,
        archived,
        hits: Vec::new(),
        error: None,
        limit: SEARCH_LIMIT,
        max: SEARCH_MAX,
    };
    match app.repo.search_tasks(&page.q, archived).await {
        Ok(hits) => {
            page.hits = hits
                .into_iter()
                .map(|h| Hit {
                    excerpt: excerpt(&h.description, &page.q, EXCERPT_WIDTH),
                    key: h.key,
                    title: h.title,
                    project_key: h.project_key,
                    project_name: h.project_name,
                    stage: h.stage,
                    done: h.done,
                    archived: h.archived,
                })
                .collect();
            Ok(render(&page)?.into_response())
        }
        Err(e @ Error::Invalid(_)) => {
            // Shown back (escaped), cut so the page stays small.
            page.q = page.q.chars().take(SEARCH_MAX).collect();
            page.searched = false;
            page.error = Some(e.to_string());
            Ok((StatusCode::BAD_REQUEST, render(&page)?).into_response())
        }
        Err(e) => Err(e.into()),
    }
}
