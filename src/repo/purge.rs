//! Purging archived items: the only hard delete in `PhaseBoard`, and only from the web UI (no
//! MCP tool calls these).
//!
//! Every purge:
//! - refuses an item that is not archived, and a task or milestone inside an archived project
//!   (that project is read-only: purge the whole project instead);
//! - needs the confirmation text typed back (the key, or the milestone's name);
//! - copies the whole database to `backups\` next to it first (`VACUUM INTO`); `PhaseBoard`
//!   never deletes those copies;
//! - runs in one `BEGIN IMMEDIATE` transaction, deleting child rows before their parents;
//! - leaves one `task.purged` / `milestone.purged` row in the project's activity (a project
//!   purge leaves nothing: its activity goes with it).

use std::path::{Path, PathBuf};

use serde_json::json;
use sqlx::SqliteConnection;

use super::{Repo, Target, now_sql, validate};
use crate::error::{Error, Result};
use crate::repo::model::{PurgePreview, Purged};

/// Row ids a purge works on, found (and checked) by the preview.
struct Ids {
    project: i64,
    item: i64,
}

impl Repo {
    /// What purging an archived task would remove.
    ///
    /// # Errors
    /// Unknown task, task not archived, or its project archived.
    pub async fn purge_preview_task(&self, task_key: &str) -> Result<PurgePreview> {
        let mut conn = self.pool.acquire().await?;
        Ok(task_preview(&mut conn, task_key).await?.0)
    }

    /// What purging an archived milestone would remove.
    ///
    /// # Errors
    /// Unknown milestone, milestone not archived, or its project archived.
    pub async fn purge_preview_milestone(&self, id: i64) -> Result<PurgePreview> {
        let mut conn = self.pool.acquire().await?;
        Ok(milestone_preview(&mut conn, id).await?.0)
    }

    /// What purging an archived project would remove.
    ///
    /// # Errors
    /// Unknown project, or project not archived.
    pub async fn purge_preview_project(&self, project_key: &str) -> Result<PurgePreview> {
        let mut conn = self.pool.acquire().await?;
        Ok(project_preview(&mut conn, project_key).await?.0)
    }

    /// Deletes an archived task, its tag links and its activity, after a backup. The task's
    /// number is never reused.
    ///
    /// # Errors
    /// As [`Repo::purge_preview_task`], a wrong `typed` confirmation, or a failed backup.
    pub async fn purge_task(&self, task_key: &str, typed: &str) -> Result<Purged> {
        let preview = self.purge_preview_task(task_key).await?;
        confirm(&preview, typed)?;
        let backup = self.backup(&preview.confirm).await?;

        let mut tx = self.write_tx().await?;
        let (preview, ids) = task_preview(&mut tx, task_key).await?;
        // Again inside the transaction: the item could have changed since the check above.
        confirm(&preview, typed)?;
        sqlx::query("DELETE FROM task_tag WHERE task_id = ?")
            .bind(ids.item)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM activity WHERE task_id = ?")
            .bind(ids.item)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM task WHERE id = ?")
            .bind(ids.item)
            .execute(&mut *tx)
            .await?;
        let target = Target {
            project: ids.project,
            ..Target::default()
        };
        self.log(
            &mut tx,
            target,
            "task.purged",
            &json!({ "key": preview.confirm, "title": preview.name }),
        )
        .await?;
        tx.commit().await?;
        Ok(Purged { preview, backup })
    }

    /// Deletes an archived milestone and its own activity, after a backup. Its tasks stay,
    /// without a milestone; their history stays too.
    ///
    /// # Errors
    /// As [`Repo::purge_preview_milestone`], a wrong `typed` confirmation, or a failed backup.
    pub async fn purge_milestone(&self, id: i64, typed: &str) -> Result<Purged> {
        let preview = self.purge_preview_milestone(id).await?;
        confirm(&preview, typed)?;
        let backup = self.backup(&format!("milestone-{id}")).await?;

        let mut tx = self.write_tx().await?;
        let (preview, ids) = milestone_preview(&mut tx, id).await?;
        // Again inside the transaction: the item could have changed since the check above.
        confirm(&preview, typed)?;
        // The version goes up so an edit form opened before cannot put the milestone back.
        sqlx::query(concat!(
            "UPDATE task SET milestone_id = NULL, version = version + 1, updated_at = ",
            now_sql!(),
            " WHERE milestone_id = ?"
        ))
        .bind(ids.item)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE activity SET milestone_id = NULL
             WHERE milestone_id = ? AND task_id IS NOT NULL",
        )
        .bind(ids.item)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM activity WHERE milestone_id = ?")
            .bind(ids.item)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM milestone WHERE id = ?")
            .bind(ids.item)
            .execute(&mut *tx)
            .await?;
        let target = Target {
            project: ids.project,
            ..Target::default()
        };
        self.log(
            &mut tx,
            target,
            "milestone.purged",
            &json!({ "name": preview.name, "tasks_detached": preview.tasks }),
        )
        .await?;
        tx.commit().await?;
        Ok(Purged { preview, backup })
    }

    /// Deletes an archived project with everything in it, after a backup. Its key can then
    /// be used again.
    ///
    /// # Errors
    /// As [`Repo::purge_preview_project`], a wrong `typed` confirmation, or a failed backup.
    pub async fn purge_project(&self, project_key: &str, typed: &str) -> Result<Purged> {
        let preview = self.purge_preview_project(project_key).await?;
        confirm(&preview, typed)?;
        let backup = self.backup(&preview.confirm).await?;

        let mut tx = self.write_tx().await?;
        let (preview, ids) = project_preview(&mut tx, project_key).await?;
        // Again inside the transaction: the item could have changed since the check above.
        confirm(&preview, typed)?;
        // Children before parents, so no foreign key is ever left dangling.
        for sql in [
            "DELETE FROM task_tag WHERE task_id IN (SELECT id FROM task WHERE project_id = ?)",
            "DELETE FROM activity WHERE project_id = ?",
            "DELETE FROM task WHERE project_id = ?",
            "DELETE FROM milestone WHERE project_id = ?",
            "DELETE FROM tag WHERE project_id = ?",
            "DELETE FROM stage WHERE project_id = ?",
            "DELETE FROM project WHERE id = ?",
        ] {
            sqlx::query(sql).bind(ids.item).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(Purged { preview, backup })
    }

    /// Copies the whole database to `backups\phaseboard-<time>-<label>.db` next to it and
    /// returns the copy's path.
    async fn backup(&self, label: &str) -> Result<PathBuf> {
        let file: Option<String> =
            sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
                .fetch_optional(&self.pool)
                .await?;
        let file = file
            .filter(|f| !f.is_empty())
            .ok_or_else(|| Error::Path("the database has no file to back up".into()))?;
        let dir = Path::new(&file)
            .parent()
            .ok_or_else(|| Error::Path("cannot find the database folder".into()))?
            .join("backups");
        std::fs::create_dir_all(&dir)
            .map_err(|e| Error::Path(format!("cannot create the backups folder: {e}")))?;
        let stamp: String = sqlx::query_scalar("SELECT strftime('%Y%m%d-%H%M%f', 'now')")
            .fetch_one(&self.pool)
            .await?;
        let stamp = stamp.replace('.', "");
        let mut path = dir.join(format!("phaseboard-{stamp}-{label}.db"));
        for n in 2.. {
            if !path.exists() {
                break;
            }
            path = dir.join(format!("phaseboard-{stamp}-{n}-{label}.db"));
        }
        let target = path
            .to_str()
            .ok_or_else(|| Error::Path("the backups folder path is not valid text".into()))?;
        sqlx::query("VACUUM INTO ?")
            .bind(target)
            .execute(&self.pool)
            .await?;
        Ok(path)
    }
}

/// Checks the typed confirmation: keys in any case, a milestone's name exactly; spaces
/// around are ignored.
fn confirm(preview: &PurgePreview, typed: &str) -> Result<()> {
    let typed = typed.trim();
    let ok = if preview.what.starts_with("milestone") {
        typed == preview.confirm
    } else {
        typed.eq_ignore_ascii_case(&preview.confirm)
    };
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "type {} exactly to confirm; nothing was purged",
            preview.confirm
        )))
    }
}

async fn ensure_project_active(conn: &mut SqliteConnection, project: i64) -> Result<()> {
    let (key, archived): (String, bool) =
        sqlx::query_as("SELECT key, archived FROM project WHERE id = ?")
            .bind(project)
            .fetch_one(conn)
            .await?;
    if archived {
        return Err(Error::Invalid(format!(
            "project {key} is archived; purge the whole project, or unarchive it first"
        )));
    }
    Ok(())
}

async fn task_preview(conn: &mut SqliteConnection, task_key: &str) -> Result<(PurgePreview, Ids)> {
    let (pkey, number) = validate::task_key(task_key)?;
    let key = format!("{pkey}-{number}");
    let row: Option<(i64, i64, String, bool)> = sqlx::query_as(
        "SELECT t.id, t.project_id, t.title, t.archived
         FROM task t JOIN project p ON p.id = t.project_id
         WHERE p.key = ? AND t.number = ?",
    )
    .bind(&pkey)
    .bind(number)
    .fetch_optional(&mut *conn)
    .await?;
    let (id, project, title, archived) =
        row.ok_or_else(|| Error::NotFound(format!("task {key}")))?;
    ensure_project_active(conn, project).await?;
    if !archived {
        return Err(Error::Invalid(format!(
            "task {key} is not archived; archive it before purging"
        )));
    }
    let activity: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM activity WHERE task_id = ?")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    let preview = PurgePreview {
        what: format!("task {key}"),
        name: title,
        confirm: key,
        milestones: 0,
        tasks: 1,
        activity,
    };
    Ok((preview, Ids { project, item: id }))
}

async fn milestone_preview(conn: &mut SqliteConnection, id: i64) -> Result<(PurgePreview, Ids)> {
    let row: Option<(i64, String, bool)> =
        sqlx::query_as("SELECT project_id, name, archived FROM milestone WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (project, name, archived) =
        row.ok_or_else(|| Error::NotFound(format!("milestone {id}")))?;
    ensure_project_active(conn, project).await?;
    if !archived {
        return Err(Error::Invalid(format!(
            "milestone {name} is not archived; archive it before purging"
        )));
    }
    let tasks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM task WHERE milestone_id = ?")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    let activity: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM activity WHERE milestone_id = ? AND task_id IS NULL",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let preview = PurgePreview {
        what: format!("milestone {name}"),
        name: name.clone(),
        confirm: name,
        milestones: 1,
        tasks,
        activity,
    };
    Ok((preview, Ids { project, item: id }))
}

async fn project_preview(
    conn: &mut SqliteConnection,
    project_key: &str,
) -> Result<(PurgePreview, Ids)> {
    let key = validate::project_key(project_key)?;
    let row: Option<(i64, String, bool)> =
        sqlx::query_as("SELECT id, name, archived FROM project WHERE key = ?")
            .bind(&key)
            .fetch_optional(&mut *conn)
            .await?;
    let (id, name, archived) = row.ok_or_else(|| Error::NotFound(format!("project {key}")))?;
    if !archived {
        return Err(Error::Invalid(format!(
            "project {key} is not archived; archive it before purging"
        )));
    }
    let (milestones, tasks, activity): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM milestone WHERE project_id = ?1),
                (SELECT COUNT(*) FROM task WHERE project_id = ?1),
                (SELECT COUNT(*) FROM activity WHERE project_id = ?1)",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let preview = PurgePreview {
        what: format!("project {key}"),
        name,
        confirm: key,
        milestones,
        tasks,
        activity,
    };
    Ok((
        preview,
        Ids {
            project: id,
            item: id,
        },
    ))
}
