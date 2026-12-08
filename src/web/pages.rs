//! Page handlers and the view models their templates render. Templates (askama) escape every
//! value; the only unescaped value is the description, which [`markdown::render`] cleaned.

use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde::Deserialize;

use super::{AppState, markdown};
use crate::error::Error;
use crate::repo::{Activity, Milestone, Project, ProjectSummary, Stage, Task, TaskFilter};

/// An error shown as a page: user errors with their message, system errors as a generic one
/// (the details go to the console only).
pub(super) struct PageError {
    status: StatusCode,
    message: String,
}

impl PageError {
    pub(super) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn internal(detail: &dyn std::fmt::Display) -> Self {
        eprintln!("phaseboard serve: {detail}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong reading the database. The details are in the console.",
        )
    }
}

impl From<Error> for PageError {
    fn from(e: Error) -> Self {
        match e {
            Error::Invalid(m) => Self::new(StatusCode::BAD_REQUEST, m),
            Error::NotFound(what) => Self::new(StatusCode::NOT_FOUND, format!("{what} not found")),
            Error::Conflict(m) => Self::new(StatusCode::CONFLICT, m),
            e @ Error::Changed(_) => Self::new(
                StatusCode::CONFLICT,
                format!("{e}. Nothing was saved: reload the page to see the current version."),
            ),
            other => Self::internal(&other),
        }
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage<'a> {
    title: &'a str,
    message: &'a str,
}

impl PageError {
    /// The error as short plain text, for `fetch` callers.
    fn into_text_response(self) -> Response {
        (self.status, self.message).into_response()
    }
}

impl IntoResponse for PageError {
    fn into_response(self) -> Response {
        let title = self.status.canonical_reason().unwrap_or("Error");
        let page = ErrorPage {
            title,
            message: &self.message,
        };
        match page.render() {
            Ok(body) => (self.status, Html(body)).into_response(),
            Err(_) => (self.status, self.message).into_response(),
        }
    }
}

pub(super) type PageResult = Result<Html<String>, PageError>;

pub(super) fn render(page: &impl Template) -> PageResult {
    page.render().map(Html).map_err(|e| PageError::internal(&e))
}

pub(super) async fn not_found() -> PageError {
    PageError::new(StatusCode::NOT_FOUND, "There is no page at this address.")
}

pub(super) async fn app_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../../static/app.css"),
    )
}

pub(super) async fn app_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../../static/app.js"),
    )
}

// ---------------------------------------------------------------------------------------------
// Project list

#[derive(Deserialize)]
pub(super) struct ProjectsQuery {
    archived: Option<String>,
}

#[derive(Template)]
#[template(path = "projects.html")]
struct ProjectsPage {
    show_archived: bool,
    projects: Vec<ProjectSummary>,
}

pub(super) async fn projects(
    State(app): State<AppState>,
    Query(q): Query<ProjectsQuery>,
) -> PageResult {
    let show_archived = q.archived.as_deref() == Some("1");
    let projects = app.repo.project_summaries(show_archived).await?;
    render(&ProjectsPage {
        show_archived,
        projects,
    })
}

// ---------------------------------------------------------------------------------------------
// Board

#[derive(Deserialize)]
pub(super) struct BoardQuery {
    milestone: Option<String>,
}

/// The board columns: rendered inside the board page and alone as the refresh fragment, from
/// the same template, so the two cannot drift apart.
pub(super) struct BoardView {
    columns: Vec<Column>,
    /// False for an archived project: cards are not draggable.
    editable: bool,
}

struct Column {
    name: String,
    done: bool,
    cards: Vec<Card>,
}

struct Card {
    key: String,
    title: String,
    /// Empty for no priority.
    priority: &'static str,
    tags: Vec<String>,
    due: Option<String>,
    overdue: bool,
    milestone: Option<String>,
}

struct MilestoneOption {
    id: i64,
    name: String,
    selected: bool,
}

#[derive(Template)]
#[template(path = "board.html")]
struct BoardPage {
    /// The CSRF token, for `app.js` (drag-and-drop) and the board's forms.
    csrf: String,
    project: Project,
    milestones: Vec<MilestoneOption>,
    /// The milestone filter as a query string (`?milestone=3`), or empty.
    filter_query: String,
    board: BoardView,
}

#[derive(Template)]
#[template(path = "board_fragment.html")]
struct BoardFragment {
    board: BoardView,
}

/// The project, its milestones and the selected milestone, after checking the filter.
async fn board_data(
    app: &AppState,
    key: &str,
    q: &BoardQuery,
) -> Result<(Project, Vec<Milestone>, Option<i64>, BoardView), PageError> {
    let (project, milestones, selected) = board_filter(app, key, q).await?;
    let stages = app.repo.list_stages(&project.key).await?;
    let tasks = app
        .repo
        .list_tasks(
            &project.key,
            TaskFilter {
                milestone_id: selected,
                ..TaskFilter::default()
            },
        )
        .await?;
    let today = today(app).await?;
    let board = build_board(stages, tasks, &today, !project.archived);
    Ok((project, milestones, selected, board))
}

/// The project, its milestones and the milestone the board is filtered to, after checking
/// the filter belongs to the project.
async fn board_filter(
    app: &AppState,
    key: &str,
    q: &BoardQuery,
) -> Result<(Project, Vec<Milestone>, Option<i64>), PageError> {
    let project = app.repo.get_project(key).await?;
    let milestones = app.repo.list_milestones(&project.key, true).await?;
    let selected = match q.milestone.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            let id: i64 = raw.parse().map_err(|_| {
                PageError::new(StatusCode::BAD_REQUEST, "milestone must be a number")
            })?;
            if !milestones.iter().any(|m| m.id == id) {
                return Err(PageError::new(
                    StatusCode::NOT_FOUND,
                    format!("milestone {id} is not in project {}", project.key),
                ));
            }
            Some(id)
        }
    };
    Ok((project, milestones, selected))
}

/// Today's date on this PC (`YYYY-MM-DD`), for marking overdue tasks.
async fn today(app: &AppState) -> Result<String, PageError> {
    sqlx::query_scalar("SELECT date('now', 'localtime')")
        .fetch_one(app.repo.pool())
        .await
        .map_err(|e| PageError::internal(&e))
}

fn build_board(stages: Vec<Stage>, tasks: Vec<Task>, today: &str, editable: bool) -> BoardView {
    let mut columns: Vec<Column> = stages
        .into_iter()
        .map(|s| Column {
            name: s.name,
            done: s.is_done,
            cards: Vec::new(),
        })
        .collect();
    for t in tasks {
        let Some(column) = columns.iter_mut().find(|c| c.name == t.stage) else {
            continue;
        };
        column.cards.push(Card {
            overdue: is_overdue(&t, today),
            key: t.key,
            title: t.title,
            priority: match t.priority.as_str() {
                "none" => "",
                p => p,
            },
            tags: t.tags,
            due: t.due_date,
            milestone: t.milestone,
        });
    }
    BoardView { columns, editable }
}

fn is_overdue(t: &Task, today: &str) -> bool {
    !t.done && t.due_date.as_deref().is_some_and(|d| d < today)
}

pub(super) async fn board(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Query(q): Query<BoardQuery>,
) -> PageResult {
    let (project, milestones, selected, board) = board_data(&app, &key, &q).await?;
    let milestones = milestones
        .into_iter()
        .filter(|m| !m.archived || Some(m.id) == selected)
        .map(|m| MilestoneOption {
            selected: Some(m.id) == selected,
            id: m.id,
            name: m.name,
        })
        .collect();
    render(&BoardPage {
        csrf: app.csrf.as_str().to_string(),
        project,
        milestones,
        filter_query: selected.map_or_else(String::new, |id| format!("?milestone={id}")),
        board,
    })
}

pub(super) async fn board_fragment(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Query(q): Query<BoardQuery>,
) -> PageResult {
    let (_, _, _, board) = board_data(&app, &key, &q).await?;
    render(&BoardFragment { board })
}

/// A drop on the board, as `app.js` sends it.
#[derive(Deserialize)]
pub(super) struct PlaceForm {
    /// Missing means empty, so the repository says what is wrong.
    #[serde(default)]
    stage: String,
    /// The card the task was dropped above; empty or missing for the bottom of the column.
    #[serde(default)]
    before: String,
}

/// Saves a drag-and-drop and answers with the new board columns (same filter as the board
/// it came from, via the query string). Refusals are short plain text that `app.js` shows
/// as it is, never markup.
pub(super) async fn place_task(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Query(q): Query<BoardQuery>,
    Form(form): Form<PlaceForm>,
) -> Response {
    let before = Some(form.before.trim()).filter(|b| !b.is_empty());
    // Check the board filter first: once the drop is saved, the answer must be the board.
    let checked = match crate::repo::validate::task_key(&key) {
        Ok((project_key, _)) => board_filter(&app, &project_key, &q).await.map(|_| ()),
        Err(e) => Err(e.into()),
    };
    let placed = match checked {
        Ok(()) => match app.repo.place_task(&key, &form.stage, before).await {
            Ok(task) => board_data(&app, &task.project_key, &q).await,
            Err(Error::Changed(_)) => Err(PageError::new(
                StatusCode::CONFLICT,
                "the board changed since it was loaded, so nothing was saved.",
            )),
            Err(e) => Err(e.into()),
        },
        Err(e) => Err(e),
    };
    match placed.and_then(|(_, _, _, board)| render(&BoardFragment { board })) {
        Ok(html) => html.into_response(),
        Err(e) => e.into_text_response(),
    }
}

// ---------------------------------------------------------------------------------------------
// Task

struct ActivityRow {
    at: String,
    actor: String,
    kind: String,
    /// The change as compact JSON text (escaped by the template like any other text).
    detail: String,
}

impl From<Activity> for ActivityRow {
    fn from(a: Activity) -> Self {
        Self {
            at: short_time(&a.at),
            actor: a.actor,
            kind: a.kind,
            detail: match &a.detail {
                serde_json::Value::Object(o) if o.is_empty() => String::new(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            },
        }
    }
}

/// `2026-12-07T15:04:05.123Z` as `2026-12-07 15:04 UTC`.
fn short_time(at: &str) -> String {
    match at.get(..16) {
        Some(head) if at.ends_with('Z') => format!("{} UTC", head.replacen('T', " ", 1)),
        _ => at.to_string(),
    }
}

#[derive(Template)]
#[template(path = "task.html")]
struct TaskPage {
    project: Project,
    task: Task,
    priority: &'static str,
    overdue: bool,
    description_html: String,
    activity: Vec<ActivityRow>,
}

pub(super) async fn task(State(app): State<AppState>, Path(key): Path<String>) -> PageResult {
    let task = app.repo.get_task(&key).await?;
    let project = app.repo.get_project(&task.project_key).await?;
    let activity = app.repo.task_activity(&task.key).await?;
    let today = today(&app).await?;
    render(&TaskPage {
        overdue: is_overdue(&task, &today),
        priority: match task.priority.as_str() {
            "none" => "",
            p => p,
        },
        description_html: markdown::render(&task.description),
        activity: activity.into_iter().map(ActivityRow::from).collect(),
        project,
        task,
    })
}

#[cfg(test)]
mod tests {
    use super::short_time;

    #[test]
    fn times_are_shortened_to_minutes() {
        assert_eq!(
            short_time("2026-12-07T15:04:05.123Z"),
            "2026-12-07 15:04 UTC"
        );
        assert_eq!(short_time("odd"), "odd");
    }
}
