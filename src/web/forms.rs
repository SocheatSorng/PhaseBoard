//! Edit forms. Plain HTML forms that work without JavaScript: a `GET` shows the form, a
//! `POST` saves through the repository and answers `303` to the saved page
//! (POST-redirect-GET). A refused save shows the form again with the input kept: `400` with
//! the message for invalid input, `409` with the current values when the thing changed since
//! the form was opened (the edit form's hidden `version`).
//!
//! The guard has already checked `Origin` and the CSRF token before any handler here runs.

use askama::Template;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::AppState;
use super::pages::{PageError, PageResult, render};
use crate::error::Error;
use crate::repo::{NewTask, Priority, Project, Task, TaskPatch};

/// Priorities in the order the form offers them.
const PRIORITIES: [&str; 5] = ["none", "low", "medium", "high", "urgent"];

type SaveResult = Result<Response, PageError>;

/// The field a repository message is about, so the form can mark it. Messages start with the
/// field name ("title must not be empty") except a few written as sentences.
fn field_of(message: &str) -> &'static str {
    const FIELDS: [&str; 8] = [
        "title",
        "description",
        "due_date",
        "priority",
        "milestone",
        "tag",
        "name",
        "key",
    ];
    if message.contains("has no stage") {
        return "stage";
    }
    if message.starts_with("a task can have at most") {
        return "tag";
    }
    if message.starts_with("project key") {
        return "key";
    }
    FIELDS
        .into_iter()
        .find(|f| {
            message
                .strip_prefix(f)
                .is_some_and(|rest| rest.starts_with(' '))
        })
        .unwrap_or("")
}

/// The status a refused save answers with, or `None` when it is not the user's doing (then
/// it is shown as an error page, not the form).
fn refusal_status(e: &Error) -> Option<StatusCode> {
    match e {
        Error::Invalid(_) => Some(StatusCode::BAD_REQUEST),
        Error::Conflict(_) | Error::Changed(_) => Some(StatusCode::CONFLICT),
        _ => None,
    }
}

/// Reads an edit form's hidden version.
fn parse_version(raw: Option<&str>) -> Result<i64, PageError> {
    raw.and_then(|v| v.trim().parse().ok()).ok_or_else(|| {
        PageError::new(
            StatusCode::BAD_REQUEST,
            "This form has no valid version. Reload the page and try again.",
        )
    })
}

/// Empty means none.
fn optional(raw: &str) -> Option<String> {
    let v = raw.trim();
    (!v.is_empty()).then(|| v.to_string())
}

fn with_status(status: StatusCode, page: Html<String>) -> Response {
    (status, page).into_response()
}

// ---------------------------------------------------------------------------------------------
// Tasks

/// A task form as the browser sends it. Every field has a default, so a missing field is an
/// empty value, not a rejected request. Unknown fields (`_csrf`) are ignored.
#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct TaskForm {
    title: String,
    description: String,
    stage: String,
    milestone: String,
    priority: String,
    due_date: String,
    /// Comma-separated.
    tags: String,
    /// Present (any value) when the box is ticked.
    archived: Option<String>,
    version: Option<String>,
}

impl TaskForm {
    fn from_task(t: &Task) -> Self {
        Self {
            title: t.title.clone(),
            description: t.description.clone(),
            stage: t.stage.clone(),
            milestone: t.milestone_id.map_or_else(String::new, |id| id.to_string()),
            priority: t.priority.as_str().to_string(),
            due_date: t.due_date.clone().unwrap_or_default(),
            tags: t.tags.join(", "),
            archived: t.archived.then(|| "1".to_string()),
            version: Some(t.version.to_string()),
        }
    }

    fn milestone_id(&self) -> Result<Option<i64>, Error> {
        optional(&self.milestone)
            .map(|m| {
                m.parse()
                    .map_err(|_| Error::Invalid("milestone must be a number".into()))
            })
            .transpose()
    }

    fn priority(&self) -> Result<Priority, Error> {
        match self.priority.trim() {
            "" => Ok(Priority::None),
            p => Priority::parse(p),
        }
    }

    fn tag_list(&self) -> Vec<String> {
        self.tags
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect()
    }

    fn new_task(&self) -> Result<NewTask, Error> {
        Ok(NewTask {
            title: self.title.clone(),
            description: Some(self.description.clone()),
            stage: optional(&self.stage),
            milestone_id: self.milestone_id()?,
            priority: Some(self.priority()?),
            due_date: optional(&self.due_date),
            tags: self.tag_list(),
        })
    }

    fn patch(&self, version: i64) -> Result<TaskPatch, Error> {
        Ok(TaskPatch {
            title: Some(self.title.clone()),
            stage: optional(&self.stage),
            description: Some(self.description.clone()),
            milestone_id: Some(self.milestone_id()?),
            priority: Some(self.priority()?),
            due_date: Some(optional(&self.due_date)),
            tags: Some(self.tag_list()),
            archived: Some(self.archived.is_some()),
            expected_version: Some(version),
        })
    }
}

struct MilestoneChoice {
    id: String,
    name: String,
}

#[derive(Template)]
#[template(path = "task_form.html")]
struct TaskFormPage {
    csrf: String,
    project: Project,
    /// The task being edited; `None` on the new task form.
    task_key: Option<String>,
    action: String,
    form: TaskForm,
    /// The version the next save is based on (edit form only).
    version: Option<i64>,
    stages: Vec<String>,
    milestones: Vec<MilestoneChoice>,
    priorities: [&'static str; 5],
    error: Option<String>,
    error_field: &'static str,
    /// The task as it is now, when a save was refused because it changed.
    current: Option<Task>,
}

impl TaskFormPage {
    fn stage_selected(&self, s: &str) -> bool {
        self.form.stage.trim().eq_ignore_ascii_case(s)
    }

    fn milestone_selected(&self, id: &str) -> bool {
        self.form.milestone.trim() == id
    }

    fn priority_selected(&self, p: &str) -> bool {
        self.form.priority.trim() == p || (p == "none" && self.form.priority.trim().is_empty())
    }

    fn invalid(&self, field: &str) -> bool {
        self.error.is_some() && self.error_field == field
    }
}

/// What a task form page needs besides the form itself.
struct TaskFormContext {
    project: Project,
    task_key: Option<String>,
    version: Option<i64>,
    error: Option<String>,
    current: Option<Task>,
}

async fn task_form_page(app: &AppState, form: TaskForm, ctx: TaskFormContext) -> PageResult {
    let stages = app
        .repo
        .list_stages(&ctx.project.key)
        .await?
        .into_iter()
        .map(|s| s.name)
        .collect();
    let milestones = app
        .repo
        .list_milestones(&ctx.project.key, true)
        .await?
        .into_iter()
        .filter(|m| !m.archived || form.milestone.trim() == m.id.to_string())
        .map(|m| MilestoneChoice {
            id: m.id.to_string(),
            name: m.name,
        })
        .collect();
    let action = match &ctx.task_key {
        Some(key) => format!("/t/{key}/edit"),
        None => format!("/p/{}/new", ctx.project.key),
    };
    render(&TaskFormPage {
        csrf: app.csrf.as_str().to_string(),
        error_field: ctx.error.as_deref().map_or("", field_of),
        project: ctx.project,
        task_key: ctx.task_key,
        action,
        form,
        version: ctx.version,
        stages,
        milestones,
        priorities: PRIORITIES,
        error: ctx.error,
        current: ctx.current,
    })
}

pub(super) async fn new_task_form(
    State(app): State<AppState>,
    Path(key): Path<String>,
) -> PageResult {
    let project = app.repo.get_project(&key).await?;
    let first = app.repo.list_stages(&project.key).await?;
    let form = TaskForm {
        stage: first.first().map_or_else(String::new, |s| s.name.clone()),
        priority: "none".into(),
        ..TaskForm::default()
    };
    let ctx = TaskFormContext {
        project,
        task_key: None,
        version: None,
        error: None,
        current: None,
    };
    task_form_page(&app, form, ctx).await
}

pub(super) async fn create_task(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Form(form): Form<TaskForm>,
) -> SaveResult {
    let project = app.repo.get_project(&key).await?;
    let saved = match form.new_task() {
        Ok(input) => app.repo.create_task(&project.key, input).await,
        Err(e) => Err(e),
    };
    match saved {
        Ok(task) => Ok(Redirect::to(&format!("/t/{}", task.key)).into_response()),
        Err(e) => {
            let Some(status) = refusal_status(&e) else {
                return Err(e.into());
            };
            let ctx = TaskFormContext {
                project,
                task_key: None,
                version: None,
                error: Some(e.to_string()),
                current: None,
            };
            Ok(with_status(status, task_form_page(&app, form, ctx).await?))
        }
    }
}

pub(super) async fn edit_task_form(
    State(app): State<AppState>,
    Path(key): Path<String>,
) -> PageResult {
    let task = app.repo.get_task(&key).await?;
    let project = app.repo.get_project(&task.project_key).await?;
    let ctx = TaskFormContext {
        project,
        task_key: Some(task.key.clone()),
        version: Some(task.version),
        error: None,
        current: None,
    };
    task_form_page(&app, TaskForm::from_task(&task), ctx).await
}

pub(super) async fn update_task(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Form(form): Form<TaskForm>,
) -> SaveResult {
    let task = app.repo.get_task(&key).await?;
    let project = app.repo.get_project(&task.project_key).await?;
    let version = parse_version(form.version.as_deref())?;
    let saved = match form.patch(version) {
        Ok(patch) => app.repo.update_task(&task.key, patch).await,
        Err(e) => Err(e),
    };
    match saved {
        Ok(task) => Ok(Redirect::to(&format!("/t/{}", task.key)).into_response()),
        Err(Error::Changed(_)) => {
            // Show the current values and base the next save on them: saving again is a
            // deliberate choice to replace them.
            let current = app.repo.get_task(&task.key).await?;
            let ctx = TaskFormContext {
                project,
                task_key: Some(task.key),
                version: Some(current.version),
                error: Some(
                    "This task changed since you opened it, so nothing was saved. Its current \
                     values are below; save again to replace them with yours."
                        .into(),
                ),
                current: Some(current),
            };
            Ok(with_status(
                StatusCode::CONFLICT,
                task_form_page(&app, form, ctx).await?,
            ))
        }
        Err(e) => {
            let Some(status) = refusal_status(&e) else {
                return Err(e.into());
            };
            let ctx = TaskFormContext {
                project,
                task_key: Some(task.key),
                version: Some(version),
                error: Some(e.to_string()),
                current: None,
            };
            Ok(with_status(status, task_form_page(&app, form, ctx).await?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::field_of;

    #[test]
    fn messages_are_matched_to_their_field() {
        assert_eq!(field_of("title must not be empty"), "title");
        assert_eq!(
            field_of("due_date must be a date like 2026-12-31"),
            "due_date"
        );
        assert_eq!(
            field_of("project PLUG has no stage \"x\"; stages are: A"),
            "stage"
        );
        assert_eq!(field_of("a task can have at most 20 tags"), "tag");
        assert_eq!(field_of("tag must not be empty"), "tag");
        assert_eq!(field_of("project PLUG is archived; unarchive it first"), "");
        assert_eq!(field_of("titles"), "");
    }
}
