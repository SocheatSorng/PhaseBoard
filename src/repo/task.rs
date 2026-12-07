//! Tasks: numbered per project (`PLUG-12`), placed in a stage, optionally in a milestone.

use std::collections::HashMap;

use serde_json::json;
use sqlx::SqliteConnection;

use super::{Changes, Repo, Target, now_sql, validate};
use crate::error::{Error, Result};
use crate::repo::model::{NewTask, Priority, Task, TaskFilter, TaskPatch};

macro_rules! task_select {
    () => {
        "SELECT t.id, p.key AS project_key, t.number, t.title, t.description,
                s.name AS stage, s.is_done AS done, t.milestone_id, m.name AS milestone,
                t.priority, t.due_date, t.position, t.archived, t.version, t.created_at, t.updated_at
         FROM task t
         JOIN project p ON p.id = t.project_id
         JOIN stage s ON s.id = t.stage_id
         LEFT JOIN milestone m ON m.id = t.milestone_id"
    };
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: i64,
    project_key: String,
    number: i64,
    title: String,
    description: String,
    stage: String,
    done: bool,
    milestone_id: Option<i64>,
    milestone: Option<String>,
    priority: String,
    due_date: Option<String>,
    position: i64,
    archived: bool,
    version: i64,
    created_at: String,
    updated_at: String,
}

impl TaskRow {
    fn into_task(self, tags: Vec<String>) -> Result<Task> {
        Ok(Task {
            key: format!("{}-{}", self.project_key, self.number),
            project_key: self.project_key,
            number: self.number,
            title: self.title,
            description: self.description,
            stage: self.stage,
            done: self.done,
            milestone_id: self.milestone_id,
            milestone: self.milestone,
            priority: Priority::parse(&self.priority)?,
            due_date: self.due_date,
            tags,
            position: self.position,
            archived: self.archived,
            version: self.version,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

/// A stage row resolved inside a project.
struct StageRef {
    id: i64,
    name: String,
}

impl Repo {
    /// Creates a task with the project's next number, at the bottom of its stage.
    ///
    /// # Errors
    /// Unknown or archived project, unknown stage, milestone from another project or archived,
    /// invalid values.
    pub async fn create_task(&self, project_key: &str, input: NewTask) -> Result<Task> {
        let title = validate::line("title", &input.title, validate::TITLE_MAX)?;
        let description = validate::text(
            "description",
            input.description.as_deref().unwrap_or(""),
            validate::DESCRIPTION_MAX,
        )?;
        let due_date = input
            .due_date
            .map(|d| validate::date("due_date", &d))
            .transpose()?;
        let tags = validate::tags(&input.tags)?;
        let priority = input.priority.unwrap_or_default();

        let mut tx = self.write_tx().await?;
        let (project_id, key) = self.project_id(&mut *tx, project_key).await?;
        self.ensure_active_project(&mut tx, project_id, &key)
            .await?;
        let stage = match input.stage.as_deref() {
            Some(name) => resolve_stage(&mut tx, project_id, &key, name).await?,
            None => first_stage(&mut tx, project_id).await?,
        };
        if let Some(mid) = input.milestone_id {
            check_milestone(&mut tx, project_id, &key, mid).await?;
        }
        // Read and bump the counter inside the write transaction: no two writers can get the
        // same number, even from different processes.
        let number: i64 = sqlx::query_scalar(
            "UPDATE project SET next_task_number = next_task_number + 1 WHERE id = ?
             RETURNING next_task_number - 1",
        )
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
        let task_id: i64 = sqlx::query_scalar(
            "INSERT INTO task (project_id, number, title, description, stage_id, milestone_id,
                               priority, due_date, position)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?,
                     (SELECT COALESCE(MAX(position), 0) + 1 FROM task WHERE stage_id = ?))
             RETURNING id",
        )
        .bind(project_id)
        .bind(number)
        .bind(&title)
        .bind(&description)
        .bind(stage.id)
        .bind(input.milestone_id)
        .bind(priority.as_str())
        .bind(&due_date)
        .bind(stage.id)
        .fetch_one(&mut *tx)
        .await?;
        set_tags(&mut tx, project_id, task_id, &tags).await?;
        let target = Target {
            project: project_id,
            milestone: input.milestone_id,
            task: Some(task_id),
        };
        self.log(
            &mut tx,
            target,
            "task.created",
            &json!({
                "title": title,
                "stage": stage.name,
                "milestone_id": input.milestone_id,
                "priority": priority,
                "due_date": due_date,
                "tags": tags,
            }),
        )
        .await?;
        let task = fetch_task(&mut tx, &key, number).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// A project's tasks in board order (stage, then position).
    ///
    /// # Errors
    /// Unknown project or stage.
    pub async fn list_tasks(&self, project_key: &str, filter: TaskFilter) -> Result<Vec<Task>> {
        let mut conn = self.pool.acquire().await?;
        let (project_id, key) = self.project_id(&mut *conn, project_key).await?;
        let stage_id = match filter.stage.as_deref() {
            Some(name) => Some(resolve_stage(&mut conn, project_id, &key, name).await?.id),
            None => None,
        };
        let rows: Vec<TaskRow> = sqlx::query_as(concat!(
            task_select!(),
            " WHERE t.project_id = ?
                AND (? IS NULL OR t.milestone_id = ?)
                AND (? IS NULL OR t.stage_id = ?)
                AND (t.archived = 0 OR ?)
              ORDER BY s.position, t.position"
        ))
        .bind(project_id)
        .bind(filter.milestone_id)
        .bind(filter.milestone_id)
        .bind(stage_id)
        .bind(stage_id)
        .bind(filter.include_archived)
        .fetch_all(&mut *conn)
        .await?;

        let tag_rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT tt.task_id, g.name FROM task_tag tt
             JOIN tag g ON g.id = tt.tag_id
             JOIN task t ON t.id = tt.task_id
             WHERE t.project_id = ? ORDER BY g.name",
        )
        .bind(project_id)
        .fetch_all(&mut *conn)
        .await?;
        let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
        for (task_id, name) in tag_rows {
            tags.entry(task_id).or_default().push(name);
        }
        rows.into_iter()
            .map(|r| {
                let t = tags.remove(&r.id).unwrap_or_default();
                r.into_task(t)
            })
            .collect()
    }

    /// # Errors
    /// Malformed key or unknown task.
    pub async fn get_task(&self, task_key: &str) -> Result<Task> {
        let (key, number) = validate::task_key(task_key)?;
        let mut conn = self.pool.acquire().await?;
        fetch_task(&mut conn, &key, number).await
    }

    /// Changes a task's fields and, with `patch.stage`, its stage (to the bottom of that
    /// column), in one transaction. A stage change is logged as `task.moved`, the other fields
    /// as `task.updated`.
    ///
    /// # Errors
    /// Unknown task or stage, invalid values, milestone from another project, nothing to
    /// change, or [`Error::Changed`] when `patch.expected_version` is stale.
    pub async fn update_task(&self, task_key: &str, patch: TaskPatch) -> Result<Task> {
        if patch.is_empty() {
            return Err(Error::Invalid("give at least one field to change".into()));
        }
        let (key, number) = validate::task_key(task_key)?;
        let title = patch
            .title
            .map(|t| validate::line("title", &t, validate::TITLE_MAX))
            .transpose()?;
        let description = patch
            .description
            .map(|d| validate::text("description", &d, validate::DESCRIPTION_MAX))
            .transpose()?;
        let due_date = patch
            .due_date
            .map(|d| d.map(|d| validate::date("due_date", &d)).transpose())
            .transpose()?;
        let tags = patch.tags.map(|t| validate::tags(&t)).transpose()?;

        let mut tx = self.write_tx().await?;
        let old = fetch_task(&mut tx, &key, number).await?;
        super::check_version(patch.expected_version, old.version, || {
            format!("task {key}-{number}")
        })?;
        let (task_id, project_id) = task_ids(&mut tx, &key, number).await?;
        self.ensure_active_project(&mut tx, project_id, &key)
            .await?;
        let new_stage = match patch.stage.as_deref() {
            Some(name) => Some(resolve_stage(&mut tx, project_id, &key, name).await?)
                .filter(|s| s.name != old.stage),
            None => None,
        };
        if let Some(Some(mid)) = patch.milestone_id
            && Some(mid) != old.milestone_id
        {
            check_milestone(&mut tx, project_id, &key, mid).await?;
        }
        let title = title.unwrap_or_else(|| old.title.clone());
        let description = description.unwrap_or_else(|| old.description.clone());
        let milestone_id = patch.milestone_id.unwrap_or(old.milestone_id);
        let priority = patch.priority.unwrap_or(old.priority);
        let due_date = due_date.unwrap_or_else(|| old.due_date.clone());
        let archived = patch.archived.unwrap_or(old.archived);

        let mut changes = Changes::default();
        changes.note("title", &old.title, &title);
        changes.note_text("description", &old.description, &description);
        changes.note("milestone_id", &old.milestone_id, &milestone_id);
        changes.note("priority", &old.priority, &priority);
        changes.note("due_date", &old.due_date, &due_date);
        changes.note("archived", &old.archived, &archived);
        if let Some(new_tags) = &tags {
            note_tags(&mut changes, &old.tags, new_tags);
        }
        if changes.is_empty() && new_stage.is_none() {
            return Ok(old);
        }
        let target = Target {
            project: project_id,
            milestone: milestone_id,
            task: Some(task_id),
        };
        if let Some(stage) = &new_stage {
            to_bottom_of(&mut tx, task_id, stage.id).await?;
            self.log(
                &mut tx,
                target,
                "task.moved",
                &json!({ "from": old.stage, "to": stage.name }),
            )
            .await?;
        }
        if !changes.is_empty() {
            sqlx::query(concat!(
                "UPDATE task SET title = ?, description = ?, milestone_id = ?, priority = ?,
                     due_date = ?, archived = ?, version = version + 1, updated_at = ",
                now_sql!(),
                " WHERE id = ?"
            ))
            .bind(&title)
            .bind(&description)
            .bind(milestone_id)
            .bind(priority.as_str())
            .bind(&due_date)
            .bind(archived)
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
            if let Some(new_tags) = &tags {
                set_tags(&mut tx, project_id, task_id, new_tags).await?;
            }
            self.log(&mut tx, target, "task.updated", &changes.into_value())
                .await?;
        }
        let task = fetch_task(&mut tx, &key, number).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// Moves a task to the bottom of another stage (by name, ignoring case). Moving into a done
    /// stage is allowed for every actor and is logged like any other move.
    ///
    /// # Errors
    /// Unknown task or stage.
    pub async fn move_task(&self, task_key: &str, stage: &str) -> Result<Task> {
        let (key, number) = validate::task_key(task_key)?;
        let mut tx = self.write_tx().await?;
        let old = fetch_task(&mut tx, &key, number).await?;
        let (task_id, project_id) = task_ids(&mut tx, &key, number).await?;
        self.ensure_active_project(&mut tx, project_id, &key)
            .await?;
        let target_stage = resolve_stage(&mut tx, project_id, &key, stage).await?;
        if target_stage.name == old.stage {
            return Ok(old);
        }
        to_bottom_of(&mut tx, task_id, target_stage.id).await?;
        let target = Target {
            project: project_id,
            milestone: old.milestone_id,
            task: Some(task_id),
        };
        self.log(
            &mut tx,
            target,
            "task.moved",
            &json!({ "from": old.stage, "to": target_stage.name }),
        )
        .await?;
        let task = fetch_task(&mut tx, &key, number).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// Drag-and-drop: puts a task into `stage` just above the card `before` (a task key), or
    /// at the bottom when `before` is `None`, and renumbers the columns it left and entered
    /// (positions 1, 2, 3, ...) in the same transaction. Placing by a neighbour's key, not an
    /// index, stays right when the browser's board is a few seconds old; when the neighbour
    /// is no longer in that column, nothing is saved. Logged as `task.moved` (another stage)
    /// or `task.reordered` (same stage); a placement that changes nothing is not logged.
    ///
    /// # Errors
    /// Unknown or archived task, unknown stage, a neighbour from another project or unknown,
    /// an archived project, or [`Error::Changed`] when the neighbour moved meanwhile.
    pub async fn place_task(
        &self,
        task_key: &str,
        stage: &str,
        before: Option<&str>,
    ) -> Result<Task> {
        let (key, number) = validate::task_key(task_key)?;
        let before = before.map(validate::task_key).transpose()?;
        let mut tx = self.write_tx().await?;
        let old = fetch_task(&mut tx, &key, number).await?;
        let (task_id, project_id) = task_ids(&mut tx, &key, number).await?;
        self.ensure_active_project(&mut tx, project_id, &key)
            .await?;
        if old.archived {
            return Err(Error::Invalid(format!(
                "task {key}-{number} is archived; unarchive it first"
            )));
        }
        let target_stage = resolve_stage(&mut tx, project_id, &key, stage).await?;
        let before_id = match &before {
            None => None,
            Some((bkey, bnum)) if *bkey == key && *bnum == number => return Ok(old),
            Some((bkey, bnum)) => {
                if *bkey != key {
                    return Err(Error::Invalid(format!(
                        "task {bkey}-{bnum} is not in project {key}"
                    )));
                }
                let row: Option<(i64, i64, bool)> = sqlx::query_as(
                    "SELECT id, stage_id, archived FROM task WHERE project_id = ? AND number = ?",
                )
                .bind(project_id)
                .bind(bnum)
                .fetch_optional(&mut *tx)
                .await?;
                match row {
                    None => return Err(Error::NotFound(format!("task {bkey}-{bnum}"))),
                    Some((id, stage_id, false)) if stage_id == target_stage.id => Some(id),
                    Some(_) => return Err(Error::Changed("the board".into())),
                }
            }
        };
        let current = column_ids(&mut tx, target_stage.id).await?;
        let mut order: Vec<i64> = current
            .iter()
            .copied()
            .filter(|&id| id != task_id)
            .collect();
        let at = before_id
            .and_then(|b| order.iter().position(|&id| id == b))
            .unwrap_or(order.len());
        order.insert(at, task_id);
        let same_stage = target_stage.name == old.stage;
        if same_stage && order == current {
            return Ok(old);
        }
        if same_stage {
            sqlx::query(concat!(
                "UPDATE task SET version = version + 1, updated_at = ",
                now_sql!(),
                " WHERE id = ?"
            ))
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
        } else {
            to_bottom_of(&mut tx, task_id, target_stage.id).await?;
            let old_stage: i64 =
                sqlx::query_scalar("SELECT id FROM stage WHERE project_id = ? AND name = ?")
                    .bind(project_id)
                    .bind(&old.stage)
                    .fetch_one(&mut *tx)
                    .await?;
            let left = column_ids(&mut tx, old_stage).await?;
            renumber(&mut tx, &left).await?;
        }
        renumber(&mut tx, &order).await?;
        let before_key = before.map(|(k, n)| format!("{k}-{n}"));
        let (kind, detail) = if same_stage {
            (
                "task.reordered",
                json!({ "stage": target_stage.name, "before": before_key }),
            )
        } else {
            (
                "task.moved",
                json!({ "from": old.stage, "to": target_stage.name, "before": before_key }),
            )
        };
        let target = Target {
            project: project_id,
            milestone: old.milestone_id,
            task: Some(task_id),
        };
        self.log(&mut tx, target, kind, &detail).await?;
        let task = fetch_task(&mut tx, &key, number).await?;
        tx.commit().await?;
        Ok(task)
    }
}

/// Notes a tag-list change, ignoring order and (ASCII) case, the same as the tag dedupe and
/// SQLite's NOCASE.
fn note_tags(changes: &mut Changes, old: &[String], new: &[String]) {
    let mut sorted = new.to_vec();
    sorted.sort_by_key(|t| t.to_ascii_lowercase());
    let lower = |v: &[String]| {
        let mut v: Vec<String> = v.iter().map(|t| t.to_ascii_lowercase()).collect();
        v.sort();
        v
    };
    if lower(&sorted) != lower(old) {
        changes.note("tags", &old, &sorted.as_slice());
    }
}

/// Moves a task to the bottom of another stage and marks it changed.
async fn to_bottom_of(conn: &mut SqliteConnection, task_id: i64, stage_id: i64) -> Result<()> {
    sqlx::query(concat!(
        "UPDATE task SET stage_id = ?,
             position = (SELECT COALESCE(MAX(position), 0) + 1 FROM task WHERE stage_id = ?),
             version = version + 1, updated_at = ",
        now_sql!(),
        " WHERE id = ?"
    ))
    .bind(stage_id)
    .bind(stage_id)
    .bind(task_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// The ids of a stage's tasks (archived ones too: they keep their place), in board order.
async fn column_ids(conn: &mut SqliteConnection, stage_id: i64) -> Result<Vec<i64>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM task WHERE stage_id = ? ORDER BY position, id")
            .bind(stage_id)
            .fetch_all(conn)
            .await?,
    )
}

/// Gives a column the positions 1, 2, 3, ... in the order given. Only rows whose position
/// changes are written.
async fn renumber(conn: &mut SqliteConnection, order: &[i64]) -> Result<()> {
    for (position, id) in (1_i64..).zip(order) {
        sqlx::query("UPDATE task SET position = ? WHERE id = ? AND position != ?")
            .bind(position)
            .bind(id)
            .bind(position)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

async fn fetch_task(conn: &mut SqliteConnection, key: &str, number: i64) -> Result<Task> {
    let row: TaskRow = sqlx::query_as(concat!(task_select!(), " WHERE p.key = ? AND t.number = ?"))
        .bind(key)
        .bind(number)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("task {key}-{number}")))?;
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT g.name FROM task_tag tt JOIN tag g ON g.id = tt.tag_id
         WHERE tt.task_id = ? ORDER BY g.name",
    )
    .bind(row.id)
    .fetch_all(&mut *conn)
    .await?;
    row.into_task(tags)
}

async fn task_ids(conn: &mut SqliteConnection, key: &str, number: i64) -> Result<(i64, i64)> {
    sqlx::query_as(
        "SELECT t.id, t.project_id FROM task t JOIN project p ON p.id = t.project_id
         WHERE p.key = ? AND t.number = ?",
    )
    .bind(key)
    .bind(number)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| Error::NotFound(format!("task {key}-{number}")))
}

async fn resolve_stage(
    conn: &mut SqliteConnection,
    project_id: i64,
    key: &str,
    name: &str,
) -> Result<StageRef> {
    let name = validate::line("stage", name, validate::NAME_MAX)?;
    let found: Option<(i64, String)> =
        sqlx::query_as("SELECT id, name FROM stage WHERE project_id = ? AND name = ?")
            .bind(project_id)
            .bind(&name)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some((id, name)) = found {
        return Ok(StageRef { id, name });
    }
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM stage WHERE project_id = ? ORDER BY position")
            .bind(project_id)
            .fetch_all(&mut *conn)
            .await?;
    Err(Error::Invalid(format!(
        "project {key} has no stage {}; stages are: {}",
        validate::shown(&name),
        names.join(", ")
    )))
}

async fn first_stage(conn: &mut SqliteConnection, project_id: i64) -> Result<StageRef> {
    let (id, name): (i64, String) =
        sqlx::query_as("SELECT id, name FROM stage WHERE project_id = ? ORDER BY position LIMIT 1")
            .bind(project_id)
            .fetch_optional(conn)
            .await?
            .ok_or_else(|| Error::Invalid("project has no stages".into()))?;
    Ok(StageRef { id, name })
}

async fn check_milestone(
    conn: &mut SqliteConnection,
    project_id: i64,
    key: &str,
    milestone_id: i64,
) -> Result<()> {
    let archived: Option<bool> =
        sqlx::query_scalar("SELECT archived FROM milestone WHERE id = ? AND project_id = ?")
            .bind(milestone_id)
            .bind(project_id)
            .fetch_optional(conn)
            .await?;
    match archived {
        None => Err(Error::Invalid(format!(
            "milestone {milestone_id} is not in project {key}"
        ))),
        Some(true) => Err(Error::Invalid(format!(
            "milestone {milestone_id} is archived"
        ))),
        Some(false) => Ok(()),
    }
}

/// Replaces a task's tags, creating project tags that do not exist yet. Only the link rows in
/// `task_tag` are removed; tags themselves are kept.
async fn set_tags(
    conn: &mut SqliteConnection,
    project_id: i64,
    task_id: i64,
    tags: &[String],
) -> Result<()> {
    sqlx::query("DELETE FROM task_tag WHERE task_id = ?")
        .bind(task_id)
        .execute(&mut *conn)
        .await?;
    for name in tags {
        let tag_id: i64 = sqlx::query_scalar(
            "INSERT INTO tag (project_id, name) VALUES (?, ?)
             ON CONFLICT (project_id, name) DO UPDATE SET name = tag.name
             RETURNING id",
        )
        .bind(project_id)
        .bind(name)
        .fetch_one(&mut *conn)
        .await?;
        sqlx::query("INSERT OR IGNORE INTO task_tag (task_id, tag_id) VALUES (?, ?)")
            .bind(task_id)
            .bind(tag_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}
