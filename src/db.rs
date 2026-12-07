//! Opening the shared `SQLite` file. The web server and the MCP process each open their own
//! pool on the same file, so every connection is set up for safe concurrent use: WAL journal
//! (readers never block the writer), a busy timeout (writers queue instead of failing), and
//! foreign keys on.

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

use crate::error::{Error, Result};

/// Environment variable that points `PhaseBoard` at another database file (used by tests).
pub const DB_ENV: &str = "PHASEBOARD_DB";

/// How long a connection waits for another process's write lock before giving up.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The database path: `$PHASEBOARD_DB` when set, else `%LOCALAPPDATA%\PhaseBoard\phaseboard.db`.
///
/// # Errors
/// When neither variable is set (or one is empty).
pub fn resolve_path() -> Result<PathBuf> {
    path_from(std::env::var_os(DB_ENV), std::env::var_os("LOCALAPPDATA"))
}

/// Pure form of [`resolve_path`], for tests.
///
/// # Errors
/// When neither value is usable.
pub fn path_from(db_env: Option<OsString>, local_app_data: Option<OsString>) -> Result<PathBuf> {
    if let Some(p) = db_env.filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        // A relative path would depend on the launching program's working folder, which can
        // be inside a repository.
        if !p.is_absolute() {
            return Err(Error::Path(format!("{DB_ENV} must be an absolute path")));
        }
        return Ok(p);
    }
    local_app_data
        .filter(|p| !p.is_empty())
        .map(|base| PathBuf::from(base).join("PhaseBoard").join("phaseboard.db"))
        .ok_or_else(|| {
            Error::Path(format!(
                "cannot find the data folder: set LOCALAPPDATA or {DB_ENV}"
            ))
        })
}

/// Opens (creating if needed) the database at `path` and brings its schema up to date.
///
/// # Errors
/// When the folder cannot be created, the file cannot be opened, or a migration fails.
pub async fn open(path: &Path) -> Result<SqlitePool> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)
            .map_err(|e| Error::Path(format!("cannot create {}: {e}", dir.display())))?;
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT);
    // Two processes opening a new file at once would race on the switch to WAL (which needs an
    // exclusive lock SQLite does not wait for) and on creating the tables (sqlx's SQLite
    // migrator takes no lock). A cross-process lock file serialises the whole first open.
    // Once the file is in WAL mode (it stays so), later connections never need that lock.
    let lock = lock_file(path, BUSY_TIMEOUT).await?;
    let opened = async {
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok::<_, Error>(pool)
    }
    .await;
    drop(lock);
    opened
}

/// Takes an exclusive lock on `<db>.open-lock`, waiting up to `wait` for another process that
/// holds it, so a stuck process makes this one fail with a message instead of hanging.
async fn lock_file(db: &Path, wait: Duration) -> Result<File> {
    let mut lock_path = db.as_os_str().to_owned();
    lock_path.push(".open-lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(PathBuf::from(lock_path))
        .map_err(|e| Error::Path(format!("cannot create the database lock file: {e}")))?;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(Error::Path(
                    "the database is being opened by another PhaseBoard process that did not \
                     finish; close it and try again"
                        .into(),
                ));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(Error::Path(format!(
                    "cannot lock the database for opening: {e}"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        let db = std::env::temp_dir().join("x.db");
        let p = path_from(Some(db.clone().into()), Some("C:\\L".into())).unwrap();
        assert_eq!(p, db);
    }

    #[test]
    fn relative_env_override_is_refused() {
        for rel in ["x.db", "data\\x.db", ".\\x.db"] {
            assert!(
                path_from(Some(rel.into()), Some("C:\\L".into())).is_err(),
                "{rel}"
            );
        }
    }

    #[tokio::test]
    async fn open_lock_gives_up_instead_of_hanging() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        let held = lock_file(&db, Duration::from_secs(1)).await.unwrap();
        let start = std::time::Instant::now();
        let second = lock_file(&db, Duration::from_millis(200)).await;
        assert!(matches!(second, Err(Error::Path(_))), "{second:?}");
        assert!(start.elapsed() < Duration::from_secs(2));
        drop(held);
        lock_file(&db, Duration::from_millis(200)).await.unwrap();
    }

    #[test]
    fn default_is_under_local_app_data() {
        let p = path_from(None, Some("C:\\L".into())).unwrap();
        assert!(
            p.ends_with("PhaseBoard\\phaseboard.db") || p.ends_with("PhaseBoard/phaseboard.db")
        );
        assert!(p.starts_with("C:\\L"));
        let p = path_from(Some(OsString::new()), Some("C:\\L".into())).unwrap();
        assert!(p.starts_with("C:\\L"), "an empty override is ignored");
    }

    #[test]
    fn no_location_is_an_error() {
        assert!(path_from(None, None).is_err());
        assert!(path_from(Some(OsString::new()), Some(OsString::new())).is_err());
    }

    #[tokio::test]
    async fn open_creates_schema_with_safe_pragmas() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("t.db");
        let pool = open(&path).await.unwrap();

        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(fk, 1);
        let busy: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(busy >= 5000, "busy_timeout is {busy}");

        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite%' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            tables,
            [
                "activity",
                "milestone",
                "project",
                "stage",
                "tag",
                "task",
                "task_tag"
            ]
        );
        pool.close().await;
    }

    #[tokio::test]
    async fn reopening_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        open(&path).await.unwrap().close().await;
        open(&path).await.unwrap().close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn concurrent_first_open_does_not_race_migrations() {
        // Several fresh databases, each opened by 8 pools at once on 8 threads.
        for round in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(format!("t{round}.db"));
            let gate = std::sync::Arc::new(tokio::sync::Barrier::new(8));
            let opens: Vec<_> = (0..8)
                .map(|_| {
                    let (path, gate) = (path.clone(), gate.clone());
                    tokio::spawn(async move {
                        gate.wait().await;
                        open(&path).await.map(drop)
                    })
                })
                .collect();
            for h in opens {
                h.await.unwrap().unwrap();
            }
        }
    }
}
