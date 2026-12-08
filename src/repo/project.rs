//! Projects and their stages.

use serde_json::json;
use sqlx::{SqliteConnection, SqliteExecutor};

use super::{Changes, DEFAULT_STAGES, Repo, Target, now_sql, validate};
use crate::error::{Error, Result};
use crate::repo::model::{NewProject, Project, ProjectPatch, ProjectSummary, Stage};

macro_rules! project_select {
    () => {
        "SELECT key, name, description, archived, version, created_at, updated_at FROM project"
    };
}

impl Repo {
    /// Creates a project with the default stages.
    ///
    /// # Errors
    /// Invalid key or name, or the key is already used.
    pub async fn create_project(&self, input: NewProject) -> Result<Project> {
        let key = validate::project_key(&input.key)?;
        let name = validate::line("name", &input.name, validate::NAME_MAX)?;
        let description = validate::text(
            "description",
            input.description.as_deref().unwrap_or(""),
            validate::DESCRIPTION_MAX,
        )?;

        let mut tx = self.write_tx().await?;
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM project WHERE key = ?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?;
        if taken.is_some() {
            return Err(Error::Conflict(format!(
                "project key {key} is already used"
            )));
        }
        let project_id: i64 = sqlx::query_scalar(
            "INSERT INTO project (key, name, description) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(&key)
        .bind(&name)
        .bind(&description)
        .fetch_one(&mut *tx)
        .await?;
        for (position, (stage, is_done)) in (1_i64..).zip(DEFAULT_STAGES) {
            sqlx::query(
                "INSERT INTO stage (project_id, name, position, is_done) VALUES (?, ?, ?, ?)",
            )
            .bind(project_id)
            .bind(stage)
            .bind(position)
            .bind(is_done)
            .execute(&mut *tx)
            .await?;
        }
        let target = Target {
            project: project_id,
            ..Target::default()
        };
        self.log(
            &mut tx,
            target,
            "project.created",
            &json!({ "key": key, "name": name }),
        )
        .await?;
        let project = fetch_project(&mut tx, &key).await?;
        tx.commit().await?;
        Ok(project)
    }

    /// All projects, by key; archived ones only when asked.
    ///
    /// # Errors
    /// Database errors only.
    pub async fn list_projects(&self, include_archived: bool) -> Result<Vec<Project>> {
        Ok(sqlx::query_as(concat!(
            project_select!(),
            " WHERE archived = 0 OR ? ORDER BY key"
        ))
        .bind(include_archived)
        .fetch_all(&self.pool)
        .await?)
    }

    /// All projects, by key, with their open and done task counts (archived tasks are not
    /// counted); archived projects only when asked.
    ///
    /// # Errors
    /// Database errors only.
    pub async fn project_summaries(&self, include_archived: bool) -> Result<Vec<ProjectSummary>> {
        Ok(sqlx::query_as(
            "SELECT p.key, p.name, p.description, p.archived,
                    COALESCE(SUM(CASE WHEN s.is_done = 0 THEN 1 ELSE 0 END), 0) AS open_tasks,
                    COALESCE(SUM(CASE WHEN s.is_done = 1 THEN 1 ELSE 0 END), 0) AS done_tasks
             FROM project p
             LEFT JOIN task t ON t.project_id = p.id AND t.archived = 0
             LEFT JOIN stage s ON s.id = t.stage_id
             WHERE p.archived = 0 OR ?
             GROUP BY p.id
             ORDER BY p.key",
        )
        .bind(include_archived)
        .fetch_all(&self.pool)
        .await?)
    }

    /// # Errors
    /// When the project does not exist.
    pub async fn get_project(&self, key: &str) -> Result<Project> {
        let key = validate::project_key(key)?;
        let mut conn = self.pool.acquire().await?;
        fetch_project(&mut conn, &key).await
    }

    /// Changes a project's name, description or archived flag.
    ///
    /// # Errors
    /// Unknown project, invalid values, or nothing to change.
    pub async fn update_project(&self, key: &str, patch: ProjectPatch) -> Result<Project> {
        if patch.name.is_none() && patch.description.is_none() && patch.archived.is_none() {
            return Err(Error::Invalid("give at least one field to change".into()));
        }
        let name = patch
            .name
            .map(|n| validate::line("name", &n, validate::NAME_MAX))
            .transpose()?;
        let description = patch
            .description
            .map(|d| validate::text("description", &d, validate::DESCRIPTION_MAX))
            .transpose()?;

        let mut tx = self.write_tx().await?;
        let (project_id, key) = self.project_id(&mut *tx, key).await?;
        let old = fetch_project(&mut tx, &key).await?;
        super::check_version(patch.expected_version, old.version, || {
            format!("project {key}")
        })?;
        let name = name.unwrap_or_else(|| old.name.clone());
        let description = description.unwrap_or_else(|| old.description.clone());
        let archived = patch.archived.unwrap_or(old.archived);

        let mut changes = Changes::default();
        changes.note("name", &old.name, &name);
        changes.note_text("description", &old.description, &description);
        changes.note("archived", &old.archived, &archived);
        if changes.is_empty() {
            return Ok(old);
        }
        // Read-only while archived: the only change allowed is unarchiving (in the same save
        // as other changes, or alone).
        if old.archived && archived {
            return Err(Error::Invalid(format!(
                "project {key} is archived; unarchive it first"
            )));
        }
        sqlx::query(concat!(
            "UPDATE project SET name = ?, description = ?, archived = ?, version = version + 1, updated_at = ",
            now_sql!(),
            " WHERE id = ?"
        ))
        .bind(&name)
        .bind(&description)
        .bind(archived)
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
        let target = Target {
            project: project_id,
            ..Target::default()
        };
        self.log(&mut tx, target, "project.updated", &changes.into_value())
            .await?;
        let project = fetch_project(&mut tx, &key).await?;
        tx.commit().await?;
        Ok(project)
    }

    /// A project's stages, in board order.
    ///
    /// # Errors
    /// When the project does not exist.
    pub async fn list_stages(&self, project_key: &str) -> Result<Vec<Stage>> {
        let (project_id, _) = self.project_id(&self.pool, project_key).await?;
        Ok(sqlx::query_as(
            "SELECT name, position, is_done FROM stage WHERE project_id = ? ORDER BY position",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Looks up a project's row id by key. Returns the id and the normalised key.
    pub(super) async fn project_id<'e>(
        &self,
        exec: impl SqliteExecutor<'e>,
        key: &str,
    ) -> Result<(i64, String)> {
        let key = validate::project_key(key)?;
        let id: Option<i64> = sqlx::query_scalar("SELECT id FROM project WHERE key = ?")
            .bind(&key)
            .fetch_optional(exec)
            .await?;
        id.map(|id| (id, key.clone()))
            .ok_or_else(|| Error::NotFound(format!("project {key}")))
    }
}

async fn fetch_project(conn: &mut SqliteConnection, key: &str) -> Result<Project> {
    sqlx::query_as(concat!(project_select!(), " WHERE key = ?"))
        .bind(key)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("project {key}")))
}
