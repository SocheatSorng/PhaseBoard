//! `phaseboard mcp`: the MCP server Claude talks to over stdio.
//!
//! Every tool goes through the repository with [`Actor::Mcp`], so each change Claude makes
//! is validated the same way as a web change and shows in the activity log as `mcp`. There is
//! no delete tool: `archived: true` on the update tools hides things instead.
//!
//! stdout carries the protocol; anything for a person goes to stderr.

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{Json, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::repo::{
    Activity, Actor, Milestone, MilestonePatch, NewMilestone, NewProject, NewTask, Priority,
    Project, ProjectPatch, Repo, Stage, Task, TaskFilter, TaskPatch,
};

/// What a tool returns on failure: a message for Claude, shown as a tool error.
type ToolResult<T> = Result<Json<T>, String>;

/// Newest activity rows `get_task` returns.
pub const ACTIVITY_LIMIT: usize = 50;
/// Characters of each description `list_tasks` returns (`get_task` gives the full text).
pub const LIST_DESCRIPTION_MAX: usize = 300;

/// The message a tool error carries. Request errors say what was wrong; system errors (SQLite,
/// files) go to stderr in full and reach the client only as a generic message, so schema
/// details and paths stay out of the model's context.
fn fail(e: &Error) -> String {
    if e.is_user_error() {
        e.to_string()
    } else {
        eprintln!("phaseboard mcp: {e}");
        "internal error in PhaseBoard; details are in the MCP server log".to_string()
    }
}

/// Cuts a description to `max` characters for list views.
fn preview(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut cut: String = text.chars().take(max).collect();
        cut.push_str("... (cut; get_task has the full text)");
        cut
    }
}

fn ok<T>(r: crate::error::Result<T>) -> ToolResult<T> {
    r.map(Json).map_err(|e| fail(&e))
}

/// Turns the pair (`value`, `clear_value`) into a patch field.
#[allow(
    clippy::option_option,
    reason = "same shape as the patch fields: None keeps, Some(None) clears"
)]
fn clearable<T>(
    field: &str,
    value: Option<T>,
    clear: Option<bool>,
) -> Result<Option<Option<T>>, String> {
    match (value, clear.unwrap_or(false)) {
        (Some(_), true) => Err(format!("give either {field} or clear_{field}, not both")),
        (Some(v), false) => Ok(Some(Some(v))),
        (None, true) => Ok(Some(None)),
        (None, false) => Ok(None),
    }
}

// ---------- tool inputs ----------

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListProjectsInput {
    /// Include archived projects (default false).
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateProjectInput {
    /// Short key used in task keys: 2 to 10 letters or digits, starting with a letter (e.g. PLUG).
    pub key: String,
    pub name: String,
    /// Markdown.
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateProjectInput {
    /// The project key, e.g. PLUG.
    pub key: String,
    pub name: Option<String>,
    pub description: Option<String>,
    /// true hides the project (nothing is deleted); false brings it back.
    pub archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectKeyInput {
    pub project_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListMilestonesInput {
    pub project_key: String,
    /// Include archived milestones (default false).
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateMilestoneInput {
    pub project_key: String,
    pub name: String,
    /// Markdown.
    pub description: Option<String>,
    /// YYYY-MM-DD.
    pub due_date: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMilestoneInput {
    /// The milestone id from `list_milestones`.
    pub id: i64,
    pub name: Option<String>,
    pub description: Option<String>,
    /// YYYY-MM-DD.
    pub due_date: Option<String>,
    /// true removes the due date.
    pub clear_due_date: Option<bool>,
    /// true hides the milestone (nothing is deleted); false brings it back.
    pub archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListTasksInput {
    pub project_key: String,
    /// Only tasks in this milestone.
    pub milestone_id: Option<i64>,
    /// Only tasks in this stage (name, any case).
    pub stage: Option<String>,
    /// Include archived tasks (default false).
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskKeyInput {
    /// The task key, e.g. PLUG-12.
    pub key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTaskInput {
    pub project_key: String,
    pub title: String,
    /// Markdown.
    pub description: Option<String>,
    /// Stage name; default is the project's first stage (Backlog).
    pub stage: Option<String>,
    pub milestone_id: Option<i64>,
    pub priority: Option<Priority>,
    /// YYYY-MM-DD.
    pub due_date: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTaskInput {
    /// The task key, e.g. PLUG-12.
    pub key: String,
    pub title: Option<String>,
    /// Markdown.
    pub description: Option<String>,
    pub milestone_id: Option<i64>,
    /// true takes the task out of its milestone.
    pub clear_milestone: Option<bool>,
    pub priority: Option<Priority>,
    /// YYYY-MM-DD.
    pub due_date: Option<String>,
    /// true removes the due date.
    pub clear_due_date: Option<bool>,
    /// Replaces the whole tag list.
    pub tags: Option<Vec<String>>,
    /// true hides the task (nothing is deleted); false brings it back.
    pub archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveTaskInput {
    /// The task key, e.g. PLUG-12.
    pub key: String,
    /// Target stage name (any case), e.g. "In Progress" or "Done".
    pub stage: String,
}

// ---------- tool outputs (object-rooted, so they travel as structured content) ----------

#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    pub projects: Vec<Project>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StageList {
    pub stages: Vec<Stage>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MilestoneList {
    pub milestones: Vec<Milestone>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TaskList {
    pub tasks: Vec<Task>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TaskDetail {
    pub task: Task,
    /// The newest changes to the task (at most 50), oldest first, with who made each one
    /// (web or mcp).
    pub activity: Vec<Activity>,
    /// How many activity rows the task has in all.
    pub activity_total: usize,
}

// ---------- the server ----------

#[derive(Debug, Clone)]
pub struct PhaseBoardMcp {
    repo: Repo,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl PhaseBoardMcp {
    #[must_use]
    pub fn new(repo: Repo) -> Self {
        Self {
            repo,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "List projects (key, name, description).",
        annotations(read_only_hint = true)
    )]
    async fn list_projects(
        &self,
        Parameters(p): Parameters<ListProjectsInput>,
    ) -> ToolResult<ProjectList> {
        ok(self
            .repo
            .list_projects(p.include_archived.unwrap_or(false))
            .await
            .map(|projects| ProjectList { projects }))
    }

    #[tool(
        description = "Create a project. It starts with the stages Backlog, To Do, In Progress, Review, Done.",
        annotations(destructive_hint = false, idempotent_hint = false)
    )]
    async fn create_project(
        &self,
        Parameters(p): Parameters<CreateProjectInput>,
    ) -> ToolResult<Project> {
        ok(self
            .repo
            .create_project(NewProject {
                key: p.key,
                name: p.name,
                description: p.description,
            })
            .await)
    }

    #[tool(
        description = "Change a project's name or description, or archive it (archived: true). An archived project is read-only until archived: false. Nothing is ever deleted.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn update_project(
        &self,
        Parameters(p): Parameters<UpdateProjectInput>,
    ) -> ToolResult<Project> {
        ok(self
            .repo
            .update_project(
                &p.key,
                ProjectPatch {
                    name: p.name,
                    description: p.description,
                    archived: p.archived,
                    ..ProjectPatch::default()
                },
            )
            .await)
    }

    #[tool(
        description = "List a project's stages (board columns) in order; is_done marks finished stages.",
        annotations(read_only_hint = true)
    )]
    async fn list_stages(
        &self,
        Parameters(p): Parameters<ProjectKeyInput>,
    ) -> ToolResult<StageList> {
        ok(self
            .repo
            .list_stages(&p.project_key)
            .await
            .map(|stages| StageList { stages }))
    }

    #[tool(
        description = "List a project's milestones in order, with their ids.",
        annotations(read_only_hint = true)
    )]
    async fn list_milestones(
        &self,
        Parameters(p): Parameters<ListMilestonesInput>,
    ) -> ToolResult<MilestoneList> {
        ok(self
            .repo
            .list_milestones(&p.project_key, p.include_archived.unwrap_or(false))
            .await
            .map(|milestones| MilestoneList { milestones }))
    }

    #[tool(
        description = "Add a milestone (e.g. one per phase) to a project.",
        annotations(destructive_hint = false, idempotent_hint = false)
    )]
    async fn create_milestone(
        &self,
        Parameters(p): Parameters<CreateMilestoneInput>,
    ) -> ToolResult<Milestone> {
        ok(self
            .repo
            .create_milestone(
                &p.project_key,
                NewMilestone {
                    name: p.name,
                    description: p.description,
                    due_date: p.due_date,
                },
            )
            .await)
    }

    #[tool(
        description = "Change a milestone's name, description or due date, or archive it (archived: true).",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn update_milestone(
        &self,
        Parameters(p): Parameters<UpdateMilestoneInput>,
    ) -> ToolResult<Milestone> {
        let due_date = clearable("due_date", p.due_date, p.clear_due_date)?;
        ok(self
            .repo
            .update_milestone(
                p.id,
                MilestonePatch {
                    name: p.name,
                    description: p.description,
                    due_date,
                    archived: p.archived,
                    ..MilestonePatch::default()
                },
            )
            .await)
    }

    #[tool(
        description = "List a project's tasks in board order, optionally only one milestone or stage.",
        annotations(read_only_hint = true)
    )]
    async fn list_tasks(&self, Parameters(p): Parameters<ListTasksInput>) -> ToolResult<TaskList> {
        ok(self
            .repo
            .list_tasks(
                &p.project_key,
                TaskFilter {
                    milestone_id: p.milestone_id,
                    stage: p.stage,
                    include_archived: p.include_archived.unwrap_or(false),
                },
            )
            .await
            .map(|mut tasks| {
                for t in &mut tasks {
                    t.description = preview(&t.description, LIST_DESCRIPTION_MAX);
                }
                TaskList { tasks }
            }))
    }

    #[tool(
        description = "Get one task by key (e.g. PLUG-12) with its full activity log.",
        annotations(read_only_hint = true)
    )]
    async fn get_task(&self, Parameters(p): Parameters<TaskKeyInput>) -> ToolResult<TaskDetail> {
        let task = self.repo.get_task(&p.key).await.map_err(|e| fail(&e))?;
        let mut activity = self
            .repo
            .task_activity(&task.key)
            .await
            .map_err(|e| fail(&e))?;
        let activity_total = activity.len();
        activity.drain(..activity_total.saturating_sub(ACTIVITY_LIMIT));
        Ok(Json(TaskDetail {
            task,
            activity,
            activity_total,
        }))
    }

    #[tool(
        description = "Create a task in a project. It gets the next key (e.g. PLUG-13) and goes to the bottom of its stage (default: the first stage).",
        annotations(destructive_hint = false, idempotent_hint = false)
    )]
    async fn create_task(&self, Parameters(p): Parameters<CreateTaskInput>) -> ToolResult<Task> {
        ok(self
            .repo
            .create_task(
                &p.project_key,
                NewTask {
                    title: p.title,
                    description: p.description,
                    stage: p.stage,
                    milestone_id: p.milestone_id,
                    priority: p.priority,
                    due_date: p.due_date,
                    tags: p.tags.unwrap_or_default(),
                },
            )
            .await)
    }

    #[tool(
        description = "Change a task's title, description, milestone, priority, due date or tags, or archive it (archived: true). Use move_task to change its stage.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn update_task(&self, Parameters(p): Parameters<UpdateTaskInput>) -> ToolResult<Task> {
        let milestone_id = clearable("milestone", p.milestone_id, p.clear_milestone)?;
        let due_date = clearable("due_date", p.due_date, p.clear_due_date)?;
        ok(self
            .repo
            .update_task(
                &p.key,
                TaskPatch {
                    title: p.title,
                    description: p.description,
                    milestone_id,
                    priority: p.priority,
                    due_date,
                    tags: p.tags,
                    archived: p.archived,
                    ..TaskPatch::default()
                },
            )
            .await)
    }

    #[tool(
        description = "Move a task to another stage (by name), at the bottom of that column. Moving to a done stage marks it finished; it can be moved back.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn move_task(&self, Parameters(p): Parameters<MoveTaskInput>) -> ToolResult<Task> {
        ok(self.repo.move_task(&p.key, &p.stage).await)
    }
}

#[allow(
    clippy::unused_async_trait_impl,
    reason = "the async fns are generated by the rmcp tool_handler macro"
)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for PhaseBoardMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("phaseboard", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "PhaseBoard is the user's local project tracker: projects (key like PLUG), \
                 milestones (usually one per phase) and tasks (keys like PLUG-12) on a kanban \
                 board of stages. Every change you make is logged as `mcp` in the task's \
                 activity. Nothing can be deleted; set archived: true to hide something.",
            )
    }
}

/// The names of every MCP tool, for docs and safety tests.
#[must_use]
pub fn tool_names() -> Vec<String> {
    PhaseBoardMcp::tool_router()
        .list_all()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect()
}

/// Runs the MCP server on stdin/stdout until the client disconnects.
///
/// # Errors
/// When the database cannot be opened or the transport fails.
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let path = crate::db::resolve_path()?;
    let pool = crate::db::open(&path).await?;
    eprintln!("phaseboard mcp: using {}", path.display());
    let server = PhaseBoardMcp::new(Repo::new(pool.clone(), Actor::Mcp))
        .serve(rmcp::transport::stdio())
        .await?;
    server.waiting().await?;
    pool.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_errors_are_not_passed_to_the_client() {
        let db = Error::Db(sqlx::Error::Protocol(
            "UNIQUE constraint failed: task.number".into(),
        ));
        assert!(!fail(&db).contains("UNIQUE"));
        let user = Error::Invalid("title must not be empty".into());
        assert_eq!(fail(&user), "title must not be empty");
    }

    #[test]
    fn previews_cut_long_descriptions() {
        assert_eq!(preview("short", 10), "short");
        let p = preview(&"é".repeat(1000), 300);
        assert!(p.starts_with(&"é".repeat(300)) && p.contains("get_task"));
    }

    #[test]
    fn clearable_rules() {
        assert_eq!(clearable::<i64>("x", None, None), Ok(None));
        assert_eq!(clearable("x", Some(1), Some(false)), Ok(Some(Some(1))));
        assert_eq!(clearable::<i64>("x", None, Some(true)), Ok(Some(None)));
        assert!(clearable("x", Some(1), Some(true)).is_err());
    }

    #[test]
    fn every_tool_is_listed_and_none_deletes() {
        let names: Vec<String> = PhaseBoardMcp::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for expected in [
            "list_projects",
            "create_project",
            "update_project",
            "list_stages",
            "list_milestones",
            "create_milestone",
            "update_milestone",
            "list_tasks",
            "get_task",
            "create_task",
            "update_task",
            "move_task",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "missing tool {expected}"
            );
        }
        assert_eq!(names.len(), 12, "unexpected tools: {names:?}");
        assert!(
            !names
                .iter()
                .any(|n| n.contains("delete") || n.contains("purge") || n.contains("remove")),
            "MCP must never hard-delete: {names:?}"
        );
    }
}
