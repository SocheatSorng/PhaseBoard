//! The repository layer: the only code that writes to the database.
//!
//! Rules every write follows:
//! - it runs in a transaction started with `BEGIN IMMEDIATE`, so concurrent writers from other
//!   processes queue on the busy timeout instead of failing on a read-to-write upgrade;
//! - it records an `activity` row (with the [`Actor`]) in that same transaction;
//! - nothing is hard-deleted except by a purge (`purge.rs`): projects, milestones and tasks
//!   are archived, and only an archived one can be purged, from the web UI, after a backup.

mod milestone;
pub mod model;
mod project;
mod purge;
pub mod search;
mod task;
pub mod validate;

use serde_json::Value;
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

use crate::error::{Error, Result};

pub use model::*;

/// Who is making a change; stored on every activity row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Web,
    Mcp,
}

impl Actor {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Mcp => "mcp",
        }
    }
}

/// Stages every new project starts with: (name, `is_done`).
pub const DEFAULT_STAGES: &[(&str, bool)] = &[
    ("Backlog", false),
    ("To Do", false),
    ("In Progress", false),
    ("Review", false),
    ("Done", true),
];

/// SQL for "now", in the same format as the column defaults. A macro (not a const) so every
/// query stays a `&'static str` built with `concat!`: no SQL is ever assembled at runtime.
macro_rules! now_sql {
    () => {
        "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')"
    };
}
pub(crate) use now_sql;

macro_rules! activity_select {
    () => {
        "SELECT a.id, p.key AS project_key, a.milestone_id,
                CASE WHEN t.id IS NULL THEN NULL ELSE p.key || '-' || t.number END AS task_key,
                a.actor, a.kind, a.detail, a.at
         FROM activity a
         JOIN project p ON p.id = a.project_id
         LEFT JOIN task t ON t.id = a.task_id"
    };
}

#[derive(Debug, Clone)]
pub struct Repo {
    pool: SqlitePool,
    actor: Actor,
}

impl Repo {
    #[must_use]
    pub fn new(pool: SqlitePool, actor: Actor) -> Self {
        Self { pool, actor }
    }

    #[must_use]
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Starts a write transaction holding the database write lock from the start.
    async fn write_tx(&self) -> Result<Transaction<'static, Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Records one activity row inside the caller's transaction.
    async fn log(
        &self,
        conn: &mut SqliteConnection,
        target: Target,
        kind: &str,
        detail: &Value,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO activity (project_id, milestone_id, task_id, actor, kind, detail)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(target.project)
        .bind(target.milestone)
        .bind(target.task)
        .bind(self.actor.as_str())
        .bind(kind)
        .bind(detail.to_string())
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Activity for one task, oldest first.
    ///
    /// # Errors
    /// When the task does not exist.
    pub async fn task_activity(&self, task_key: &str) -> Result<Vec<Activity>> {
        let (pkey, number) = validate::task_key(task_key)?;
        let task_id: Option<i64> = sqlx::query_scalar(
            "SELECT t.id FROM task t JOIN project p ON p.id = t.project_id
             WHERE p.key = ? AND t.number = ?",
        )
        .bind(&pkey)
        .bind(number)
        .fetch_optional(&self.pool)
        .await?;
        let task_id = task_id.ok_or_else(|| Error::NotFound(format!("task {pkey}-{number}")))?;
        self.activity_query(
            concat!(activity_select!(), " WHERE a.task_id = ? ORDER BY a.id"),
            task_id,
        )
        .await
    }

    /// Activity for a whole project (its own, its milestones' and its tasks'), oldest first.
    ///
    /// # Errors
    /// When the project does not exist.
    pub async fn project_activity(&self, project_key: &str) -> Result<Vec<Activity>> {
        let project_id = self.project_id(&self.pool, project_key).await?.0;
        self.activity_query(
            concat!(activity_select!(), " WHERE a.project_id = ? ORDER BY a.id"),
            project_id,
        )
        .await
    }

    /// A project's latest `limit` changes, newest first; only one actor's (`web` or `mcp`)
    /// when `actor` is given.
    ///
    /// # Errors
    /// When the project does not exist.
    pub async fn recent_project_activity(
        &self,
        project_key: &str,
        actor: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Activity>> {
        let project_id = self.project_id(&self.pool, project_key).await?.0;
        let rows = sqlx::query_as(concat!(
            activity_select!(),
            " WHERE a.project_id = ?1 AND (?2 IS NULL OR a.actor = ?2)
              ORDER BY a.id DESC LIMIT ?3"
        ))
        .bind(project_id)
        .bind(actor)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(ActivityRow::into_activity).collect())
    }

    async fn activity_query(&self, sql: &'static str, id: i64) -> Result<Vec<Activity>> {
        let rows: Vec<ActivityRow> = sqlx::query_as(sql).bind(id).fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(ActivityRow::into_activity).collect())
    }
}

/// An activity row as stored (detail as JSON text).
#[derive(sqlx::FromRow)]
struct ActivityRow {
    id: i64,
    project_key: String,
    milestone_id: Option<i64>,
    task_key: Option<String>,
    actor: String,
    kind: String,
    detail: String,
    at: String,
}

impl ActivityRow {
    fn into_activity(self) -> Activity {
        Activity {
            id: self.id,
            project_key: self.project_key,
            milestone_id: self.milestone_id,
            task_key: self.task_key,
            actor: self.actor,
            kind: self.kind,
            detail: serde_json::from_str(&self.detail).unwrap_or(Value::Null),
            at: self.at,
        }
    }
}

/// Refuses a write based on an old version: `expected` is the `version` the caller saw (an
/// edit form's hidden field), `current` the one in the database now.
fn check_version(expected: Option<i64>, current: i64, what: impl FnOnce() -> String) -> Result<()> {
    match expected {
        Some(e) if e != current => Err(Error::Changed(what())),
        _ => Ok(()),
    }
}

/// What an activity row is about.
#[derive(Debug, Clone, Copy, Default)]
struct Target {
    project: i64,
    milestone: Option<i64>,
    task: Option<i64>,
}

/// Collects `{field: {from, to}}` for an update's activity detail.
#[derive(Default)]
struct Changes(serde_json::Map<String, Value>);

impl Changes {
    fn note<T: serde::Serialize + PartialEq>(&mut self, field: &str, from: &T, to: &T) {
        if from != to {
            self.0.insert(
                field.to_string(),
                serde_json::json!({ "from": from, "to": to }),
            );
        }
    }

    /// For long texts (descriptions): records that it changed and the lengths, not the text,
    /// so the activity log stays small however often a description is edited.
    fn note_text(&mut self, field: &str, from: &str, to: &str) {
        if from != to {
            self.0.insert(
                field.to_string(),
                serde_json::json!({
                    "changed": true,
                    "from_len": from.chars().count(),
                    "to_len": to.chars().count(),
                }),
            );
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn into_value(self) -> Value {
        Value::Object(self.0)
    }
}
