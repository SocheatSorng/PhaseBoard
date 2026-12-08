//! Search: a plain `LIKE` over task key, title, description and tag names, across all
//! projects. The query is a bound value with `%`, `_` and `\` escaped, so it always matches
//! literally; the SQL itself never changes.

use super::Repo;
use crate::error::{Error, Result};
use crate::repo::model::SearchHit;

/// The longest query accepted, in characters.
pub const SEARCH_MAX: usize = 200;

/// The most results returned.
pub const SEARCH_LIMIT: i64 = 50;

impl Repo {
    /// Tasks whose key, title, description or a tag contains `query` (ignoring case for
    /// ASCII letters), most recently changed first (by activity, which never ties), at most
    /// [`SEARCH_LIMIT`]. Archived tasks and
    /// tasks of archived projects only when `include_archived`. An empty query finds nothing.
    ///
    /// # Errors
    /// A query longer than [`SEARCH_MAX`] characters.
    pub async fn search_tasks(
        &self,
        query: &str,
        include_archived: bool,
    ) -> Result<Vec<SearchHit>> {
        let query = query.trim();
        if query.chars().count() > SEARCH_MAX {
            return Err(Error::Invalid(format!(
                "search must be at most {SEARCH_MAX} characters"
            )));
        }
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", like_escape(query));
        Ok(sqlx::query_as(
            r"SELECT p.key || '-' || t.number AS key, t.title, p.key AS project_key,
                    p.name AS project_name, s.name AS stage, s.is_done AS done,
                    (t.archived OR p.archived) AS archived, t.description
             FROM task t
             JOIN project p ON p.id = t.project_id
             JOIN stage s ON s.id = t.stage_id
             WHERE (?2 OR (t.archived = 0 AND p.archived = 0))
               AND (p.key || '-' || t.number LIKE ?1 ESCAPE '\'
                    OR t.title LIKE ?1 ESCAPE '\'
                    OR t.description LIKE ?1 ESCAPE '\'
                    OR EXISTS (SELECT 1 FROM task_tag tt JOIN tag g ON g.id = tt.tag_id
                               WHERE tt.task_id = t.id AND g.name LIKE ?1 ESCAPE '\'))
             ORDER BY (SELECT MAX(a.id) FROM activity a WHERE a.task_id = t.id) DESC,
                      t.id DESC
             LIMIT ?3",
        )
        .bind(&pattern)
        .bind(include_archived)
        .bind(SEARCH_LIMIT)
        .fetch_all(&self.pool)
        .await?)
    }
}

/// Escapes `LIKE`'s wildcards (and the escape character itself) so they match literally.
#[must_use]
pub fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A short plain-text piece of `text` around the first match of `query` (ASCII case
/// ignored), whitespace collapsed, about `width` characters, with `…` where it was cut.
/// Empty when the text does not contain the query.
#[must_use]
pub fn excerpt(text: &str, query: &str, width: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    let needle: Vec<char> = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if needle.is_empty() {
        return String::new();
    }
    // `windows` yields nothing when the needle is longer than the text.
    let Some(at) = chars.windows(needle.len()).position(|w| {
        w.iter()
            .zip(&needle)
            .all(|(a, b)| a.to_ascii_lowercase() == *b)
    }) else {
        return String::new();
    };
    let start = at.saturating_sub(width / 3);
    let end = (start + width).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('\u{2026}');
    }
    out.extend(chars.get(start..end).unwrap_or_default());
    if end < chars.len() {
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_are_escaped() {
        assert_eq!(like_escape(r"50%_off\"), r"50\%\_off\\");
        assert_eq!(like_escape("plain"), "plain");
    }

    #[test]
    fn excerpts_centre_on_the_match() {
        assert_eq!(excerpt("one two three", "TWO", 100), "one two three");
        assert_eq!(excerpt("no match here", "zzz", 100), "");
        assert_eq!(excerpt("", "a", 100), "");
        let long = format!("{} needle {}", "a ".repeat(100), "b ".repeat(100));
        let e = excerpt(&long, "needle", 60);
        assert!(e.starts_with('\u{2026}') && e.ends_with('\u{2026}'), "{e}");
        assert!(e.contains("needle"));
        assert_eq!(e.chars().count(), 62);
        // Line breaks and runs of spaces collapse; non-ASCII text is cut on characters.
        assert_eq!(excerpt("é\n\n  é needle", "needle", 100), "é é needle");
    }

    #[test]
    fn excerpt_edges_never_panic() {
        // A query longer than the text, an exact match, a match at the very end, a blank query.
        assert_eq!(excerpt("ab", "abc", 100), "");
        assert_eq!(excerpt("abc", "ABC", 100), "abc");
        assert_eq!(excerpt("xx abc", "abc", 100), "xx abc");
        assert_eq!(excerpt("abc", "   ", 100), "");
    }
}
