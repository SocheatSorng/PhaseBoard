//! The one error type of the data layer. Messages are written for the person (or Claude)
//! who made the request: they say what was wrong and what is allowed.

/// Result alias for the data layer.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The input broke a rule (bad key, empty title, unknown stage, ...).
    #[error("{0}")]
    Invalid(String),
    /// The named thing does not exist (or is archived where that matters).
    #[error("{0} not found")]
    NotFound(String),
    /// The input clashes with existing data (duplicate key, ...).
    #[error("{0}")]
    Conflict(String),
    /// The thing was changed by someone else (Claude over MCP, another tab) since the form or
    /// board was loaded; nothing was saved. Names what changed, e.g. "task PLUG-3".
    #[error("{0} changed since you opened it")]
    Changed(String),
    /// The database path could not be worked out or created.
    #[error("{0}")]
    Path(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("database migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

impl Error {
    /// True for errors caused by the request rather than by the system.
    #[must_use]
    pub fn is_user_error(&self) -> bool {
        matches!(
            self,
            Self::Invalid(_) | Self::NotFound(_) | Self::Conflict(_) | Self::Changed(_)
        )
    }
}
