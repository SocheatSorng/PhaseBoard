//! Milestones (one per phase, typically).

use serde_json::json;
use sqlx::SqliteConnection;

use super::{Changes, Repo, Target, now_sql, validate};
use crate::error::{Error, Result};
use crate::repo::model::{Milestone, MilestonePatch, NewMilestone};

macro_rules! milestone_select {
    () => {
        "SELECT m.id, p.key AS project_key, m.name, m.description,
                m.due_date, m.position, m.archived, m.version, m.created_at, m.updated_at
         FROM milestone m JOIN project p ON p.id = m.project_id"
    };
}

impl Repo {
    /// Adds a milestone at the end of the project's list.
    ///
    /// # Errors
    /// Unknown or archived project, invalid values.
    pub async fn create_milestone(
        &self,
        project_key: &str,
        input: NewMilestone,
    ) -> Result<Milestone> {
        let name = validate::line("name", &input.name, validate::NAME_MAX)?;
        let description = validate::text(
            "description",
            input.description.as_deref().unwrap_or(""),
            validate::DESCRIPTION_MAX,
        )?;
        let due_date = input
            .due_date
            .map(|d| validate::date("due_date", &d))
            .transpose()?;

        let mut tx = self.write_tx().await?;
        let (project_id, key) = self.project_id(&mut *tx, project_key).await?;
        self.ensure_active_project(&mut tx, project_id, &key)
            .await?;
        let milestone_id: i64 = sqlx::query_scalar(
            "INSERT INTO milestone (project_id, name, description, due_date, position)
             VALUES (?, ?, ?, ?,
                     (SELECT COALESCE(MAX(position), 0) + 1 FROM milestone WHERE project_id = ?))
             RETURNING id",
        )
        .bind(project_id)
        .bind(&name)
        .bind(&description)
        .bind(&due_date)
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
        let target = Target {
            project: project_id,
            milestone: Some(milestone_id),
            task: None,
        };
        self.log(
            &mut tx,
            target,
            "milestone.created",
            &json!({ "name": name, "due_date": due_date }),
        )
        .await?;
        let milestone = fetch_milestone(&mut tx, milestone_id).await?;
        tx.commit().await?;
        Ok(milestone)
    }

    /// A project's milestones in order; archived ones only when asked.
    ///
    /// # Errors
    /// Unknown project.
    pub async fn list_milestones(
        &self,
        project_key: &str,
        include_archived: bool,
    ) -> Result<Vec<Milestone>> {
        let (project_id, _) = self.project_id(&self.pool, project_key).await?;
        Ok(sqlx::query_as(concat!(
            milestone_select!(),
            " WHERE m.project_id = ? AND (m.archived = 0 OR ?) ORDER BY m.position"
        ))
        .bind(project_id)
        .bind(include_archived)
        .fetch_all(&self.pool)
        .await?)
    }

    /// # Errors
    /// Unknown milestone.
    pub async fn get_milestone(&self, id: i64) -> Result<Milestone> {
        let mut conn = self.pool.acquire().await?;
        fetch_milestone(&mut conn, id).await
    }

    /// Changes a milestone's name, description, due date or archived flag.
    ///
    /// # Errors
    /// Unknown milestone, invalid values, or nothing to change.
    pub async fn update_milestone(&self, id: i64, patch: MilestonePatch) -> Result<Milestone> {
        if patch.name.is_none()
            && patch.description.is_none()
            && patch.due_date.is_none()
            && patch.archived.is_none()
        {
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
        let due_date = patch
            .due_date
            .map(|d| d.map(|d| validate::date("due_date", &d)).transpose())
            .transpose()?;

        let mut tx = self.write_tx().await?;
        let old = fetch_milestone(&mut tx, id).await?;
        super::check_version(patch.expected_version, old.version, || {
            format!("milestone {id}")
        })?;
        let project_id: i64 = sqlx::query_scalar("SELECT project_id FROM milestone WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        self.ensure_active_project(&mut tx, project_id, &old.project_key)
            .await?;
        let name = name.unwrap_or_else(|| old.name.clone());
        let description = description.unwrap_or_else(|| old.description.clone());
        let due_date = due_date.unwrap_or_else(|| old.due_date.clone());
        let archived = patch.archived.unwrap_or(old.archived);

        let mut changes = Changes::default();
        changes.note("name", &old.name, &name);
        changes.note_text("description", &old.description, &description);
        changes.note("due_date", &old.due_date, &due_date);
        changes.note("archived", &old.archived, &archived);
        if changes.is_empty() {
            return Ok(old);
        }
        sqlx::query(concat!(
            "UPDATE milestone SET name = ?, description = ?, due_date = ?, archived = ?,
                 version = version + 1, updated_at = ",
            now_sql!(),
            " WHERE id = ?"
        ))
        .bind(&name)
        .bind(&description)
        .bind(&due_date)
        .bind(archived)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let target = Target {
            project: project_id,
            milestone: Some(id),
            task: None,
        };
        self.log(&mut tx, target, "milestone.updated", &changes.into_value())
            .await?;
        let milestone = fetch_milestone(&mut tx, id).await?;
        tx.commit().await?;
        Ok(milestone)
    }

    /// Refuses changes inside an archived project (only `update_project` can unarchive it).
    pub(super) async fn ensure_active_project(
        &self,
        conn: &mut SqliteConnection,
        project_id: i64,
        key: &str,
    ) -> Result<()> {
        let archived: bool = sqlx::query_scalar("SELECT archived FROM project WHERE id = ?")
            .bind(project_id)
            .fetch_one(conn)
            .await?;
        if archived {
            return Err(Error::Invalid(format!(
                "project {key} is archived; unarchive it first"
            )));
        }
        Ok(())
    }
}

pub(super) async fn fetch_milestone(conn: &mut SqliteConnection, id: i64) -> Result<Milestone> {
    sqlx::query_as(concat!(milestone_select!(), " WHERE m.id = ?"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("milestone {id}")))
}
