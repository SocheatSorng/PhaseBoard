//! The one error type of the data layer. Messages are written for the person (or Claude)
//! who made the request: they say what was wrong and what is allowed. They are shown as
//! sentences ("Project NOPE not found", "Title must not be empty"), the same on the web and
//! over MCP; the variants hold them starting in lower case so they can be built from parts.

/// Result alias for the data layer.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The input broke a rule (bad key, empty title, unknown stage, ...).
    #[error("{}", sentence(.0))]
    Invalid(String),
    /// The named thing does not exist (or is archived where that matters).
    #[error("{} not found", sentence(.0))]
    NotFound(String),
    /// The input clashes with existing data (duplicate key, ...).
    #[error("{}", sentence(.0))]
    Conflict(String),
    /// The thing was changed by someone else (Claude over MCP, another tab) since the form or
    /// board was loaded; nothing was saved. Names what changed, e.g. "task PLUG-3".
    #[error("{} changed since you opened it", sentence(.0))]
    Changed(String),
    /// The database path could not be worked out or created.
    #[error("{}", sentence(.0))]
    Path(String),
    #[error("Database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("Database migration failed: {0}")]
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

/// `text` with its first letter in upper case.
#[must_use]
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_sentences() {
        assert_eq!(
            Error::NotFound("project NOPE".into()).to_string(),
            "Project NOPE not found"
        );
        assert_eq!(
            Error::Invalid("title must not be empty".into()).to_string(),
            "Title must not be empty"
        );
        assert_eq!(
            Error::Changed("task PLUG-3".into()).to_string(),
            "Task PLUG-3 changed since you opened it"
        );
        assert_eq!(sentence("élan"), "Élan");
        assert_eq!(sentence(""), "");
        assert_eq!(sentence("PLUG-3"), "PLUG-3");
    }
}
