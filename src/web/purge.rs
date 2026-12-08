//! Purge confirmation pages. A `GET` shows what will be removed and asks for the key (or the
//! milestone's name) to be typed; the `POST` (guarded and CSRF-checked like every write)
//! purges through the repository, which backs the database up first, and answers `303` to
//! the list the item was in. A wrong or missing typed key shows the page again (`400`) and
//! removes nothing.

use askama::Template;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::AppState;
use super::pages::{PageError, PageResult, render};
use crate::error::Error;
use crate::repo::{PurgePreview, Purged};

#[derive(Template)]
#[template(path = "purge.html")]
struct PurgePage {
    csrf: String,
    preview: PurgePreview,
    /// Breadcrumbs after the brand: (href, text); an empty href is the current page.
    crumbs: Vec<(String, String)>,
    action: String,
    cancel: String,
    error: Option<String>,
    /// A milestone purge keeps the tasks; other purges remove them.
    keeps_tasks: bool,
}

/// The confirmation form: only the typed text (`_csrf` is checked by the guard).
#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct ConfirmForm {
    confirm: String,
}

/// Where a purge page sits and where it goes.
struct Place {
    crumbs: Vec<(String, String)>,
    action: String,
    cancel: String,
    done: String,
    keeps_tasks: bool,
}

impl Place {
    fn page(self, csrf: &str, preview: PurgePreview, error: Option<String>) -> PurgePage {
        PurgePage {
            csrf: csrf.to_string(),
            preview,
            crumbs: self.crumbs,
            action: self.action,
            cancel: self.cancel,
            error,
            keeps_tasks: self.keeps_tasks,
        }
    }

    /// `303` to the list on success; the page again with the message for a wrong typed key.
    fn answer(
        self,
        app: &AppState,
        preview: PurgePreview,
        purged: Result<Purged, Error>,
    ) -> Result<Response, PageError> {
        match purged {
            Ok(_) => Ok(Redirect::to(&self.done).into_response()),
            Err(e @ Error::Invalid(_)) => {
                let page = self.page(app.csrf.as_str(), preview, Some(e.to_string()));
                Ok((StatusCode::BAD_REQUEST, render(&page)?).into_response())
            }
            Err(e) => Err(e.into()),
        }
    }
}

fn crumb(href: String, text: impl Into<String>) -> (String, String) {
    (href, text.into())
}

fn task_place(key: &str) -> Place {
    let project = key.rsplit_once('-').map_or(key, |(p, _)| p).to_string();
    Place {
        crumbs: vec![
            crumb(format!("/p/{project}"), project.clone()),
            crumb(format!("/t/{key}"), key),
            crumb(String::new(), "Purge"),
        ],
        action: format!("/t/{key}/purge"),
        cancel: format!("/t/{key}"),
        done: format!("/p/{project}"),
        keeps_tasks: false,
    }
}

pub(super) async fn task_form(State(app): State<AppState>, Path(key): Path<String>) -> PageResult {
    let preview = app.repo.purge_preview_task(&key).await?;
    let place = task_place(&preview.confirm);
    render(&place.page(app.csrf.as_str(), preview, None))
}

pub(super) async fn purge_task(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Form(form): Form<ConfirmForm>,
) -> Result<Response, PageError> {
    let preview = app.repo.purge_preview_task(&key).await?;
    let purged = app.repo.purge_task(&preview.confirm, &form.confirm).await;
    task_place(&preview.confirm.clone()).answer(&app, preview, purged)
}

fn milestone_id(raw: &str) -> Result<i64, PageError> {
    raw.parse()
        .map_err(|_| PageError::new(StatusCode::BAD_REQUEST, "milestone id must be a number"))
}

fn milestone_place(id: i64, project: &str) -> Place {
    Place {
        crumbs: vec![
            crumb(format!("/p/{project}"), project),
            crumb(format!("/p/{project}/milestones"), "Milestones"),
            crumb(String::new(), "Purge"),
        ],
        action: format!("/m/{id}/purge"),
        cancel: format!("/m/{id}/edit"),
        done: format!("/p/{project}/milestones"),
        keeps_tasks: true,
    }
}

pub(super) async fn milestone_form(
    State(app): State<AppState>,
    Path(id): Path<String>,
) -> PageResult {
    let m = app.repo.get_milestone(milestone_id(&id)?).await?;
    let preview = app.repo.purge_preview_milestone(m.id).await?;
    render(&milestone_place(m.id, &m.project_key).page(app.csrf.as_str(), preview, None))
}

pub(super) async fn purge_milestone(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Form(form): Form<ConfirmForm>,
) -> Result<Response, PageError> {
    let m = app.repo.get_milestone(milestone_id(&id)?).await?;
    let preview = app.repo.purge_preview_milestone(m.id).await?;
    let purged = app.repo.purge_milestone(m.id, &form.confirm).await;
    milestone_place(m.id, &m.project_key).answer(&app, preview, purged)
}

fn project_place(key: &str) -> Place {
    Place {
        crumbs: vec![
            crumb(format!("/p/{key}"), key),
            crumb(String::new(), "Purge"),
        ],
        action: format!("/p/{key}/purge"),
        cancel: "/?archived=1".into(),
        done: "/?archived=1".into(),
        keeps_tasks: false,
    }
}

pub(super) async fn project_form(
    State(app): State<AppState>,
    Path(key): Path<String>,
) -> PageResult {
    let preview = app.repo.purge_preview_project(&key).await?;
    render(&project_place(&preview.confirm).page(app.csrf.as_str(), preview, None))
}

pub(super) async fn purge_project(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Form(form): Form<ConfirmForm>,
) -> Result<Response, PageError> {
    let preview = app.repo.purge_preview_project(&key).await?;
    let purged = app
        .repo
        .purge_project(&preview.confirm, &form.confirm)
        .await;
    project_place(&preview.confirm.clone()).answer(&app, preview, purged)
}
