//! The records the repository returns. They are what Claude sees over MCP, so field names are
//! plain and keys (`PLUG`, `PLUG-12`) are used instead of row ids where a person would.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, JsonSchema, sqlx::FromRow)]
pub struct Project {
    pub key: String,
    pub name: String,
    pub description: String,
    pub archived: bool,
    /// Edit counter: goes up by one on every change.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// A project with its task counts, for the project list.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ProjectSummary {
    pub key: String,
    pub name: String,
    pub description: String,
    pub archived: bool,
    /// Tasks (not archived) in a stage that is not done.
    pub open_tasks: i64,
    /// Tasks (not archived) in a done stage.
    pub done_tasks: i64,
}

#[derive(Debug, Clone, Serialize, JsonSchema, sqlx::FromRow)]
pub struct Stage {
    pub name: String,
    pub position: i64,
    /// Tasks in a done stage count as finished.
    pub is_done: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema, sqlx::FromRow)]
pub struct Milestone {
    pub id: i64,
    pub project_key: String,
    pub name: String,
    pub description: String,
    pub due_date: Option<String>,
    pub position: i64,
    pub archived: bool,
    /// Edit counter: goes up by one on every change.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    #[default]
    None,
    Low,
    Medium,
    High,
    Urgent,
}

impl Priority {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    /// Parses the stored form.
    ///
    /// # Errors
    /// For an unknown value.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "none" => Self::None,
            "low" => Self::Low,
            "medium" => Self::Medium,
            "high" => Self::High,
            "urgent" => Self::Urgent,
            other => {
                return Err(Error::Invalid(format!(
                    "priority must be none, low, medium, high or urgent (got {other:?})"
                )));
            }
        })
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Task {
    /// The task key, e.g. `PLUG-12`.
    pub key: String,
    pub project_key: String,
    pub number: i64,
    pub title: String,
    /// Markdown.
    pub description: String,
    pub stage: String,
    /// True when the task's stage is a done stage.
    pub done: bool,
    pub milestone_id: Option<i64>,
    pub milestone: Option<String>,
    pub priority: Priority,
    pub due_date: Option<String>,
    pub tags: Vec<String>,
    pub position: i64,
    pub archived: bool,
    /// Edit counter: goes up by one on every change.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Activity {
    pub id: i64,
    pub project_key: String,
    pub milestone_id: Option<i64>,
    pub task_key: Option<String>,
    /// Who made the change: `web` or `mcp`.
    pub actor: String,
    pub kind: String,
    pub detail: serde_json::Value,
    pub at: String,
}

/// Input for a new project.
#[derive(Debug, Clone, Default)]
pub struct NewProject {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
}

/// Changes to a project; `None` leaves a field as it is.
#[derive(Debug, Clone, Default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub archived: Option<bool>,
    /// The `version` the change was based on (an edit form's hidden field). When set and the
    /// project changed since, the update fails with `Error::Changed` and saves nothing.
    pub expected_version: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct NewMilestone {
    pub name: String,
    pub description: Option<String>,
    pub due_date: Option<String>,
}

/// Changes to a milestone. `due_date: Some(None)` clears the date.
#[derive(Debug, Clone, Default)]
pub struct MilestonePatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub due_date: Option<Option<String>>,
    pub archived: Option<bool>,
    /// As in [`ProjectPatch::expected_version`].
    pub expected_version: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct NewTask {
    pub title: String,
    pub description: Option<String>,
    /// Stage name; the project's first stage when `None`.
    pub stage: Option<String>,
    pub milestone_id: Option<i64>,
    pub priority: Option<Priority>,
    pub due_date: Option<String>,
    pub tags: Vec<String>,
}

/// Changes to a task. `Some(None)` clears an optional field; `tags: Some(..)` replaces the
/// whole tag list.
#[derive(Debug, Clone, Default)]
pub struct TaskPatch {
    pub title: Option<String>,
    /// Stage name (any case); the task goes to the bottom of it, logged as `task.moved`.
    pub stage: Option<String>,
    pub description: Option<String>,
    pub milestone_id: Option<Option<i64>>,
    pub priority: Option<Priority>,
    pub due_date: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub archived: Option<bool>,
    /// As in [`ProjectPatch::expected_version`].
    pub expected_version: Option<i64>,
}

impl TaskPatch {
    /// True when the patch changes nothing (the version alone is not a change).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.stage.is_none()
            && self.description.is_none()
            && self.milestone_id.is_none()
            && self.priority.is_none()
            && self.due_date.is_none()
            && self.tags.is_none()
            && self.archived.is_none()
    }
}

/// Which tasks to list.
#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub milestone_id: Option<i64>,
    pub stage: Option<String>,
    pub include_archived: bool,
}

/// What a purge will remove, for its confirmation page.
#[derive(Debug, Clone, Serialize)]
pub struct PurgePreview {
    /// What is purged, for headings: "task PLUG-12", "milestone Phase 1", "project PLUG".
    pub what: String,
    /// Its title or name.
    pub name: String,
    /// The exact text to type to confirm: the key, or the milestone's name.
    pub confirm: String,
    /// Milestones removed (a project purge).
    pub milestones: i64,
    /// Tasks removed (a task or project purge), or detached from the milestone (a milestone
    /// purge: they stay, without a milestone).
    pub tasks: i64,
    /// Activity rows removed.
    pub activity: i64,
}

/// A finished purge.
#[derive(Debug, Clone)]
pub struct Purged {
    pub preview: PurgePreview,
    /// The copy of the database taken just before.
    pub backup: std::path::PathBuf,
}

/// One search result.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SearchHit {
    /// The task key, e.g. `PLUG-12`.
    pub key: String,
    pub title: String,
    pub project_key: String,
    pub project_name: String,
    pub stage: String,
    pub done: bool,
    /// The task or its project is archived (only listed when asked).
    pub archived: bool,
    /// The description, kept for the excerpt (not shown whole).
    #[serde(skip)]
    pub description: String,
}
