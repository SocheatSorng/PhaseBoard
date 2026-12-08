//! Activity rows as sentences: "moved from To Do to Done", "renamed from A to B",
//! "tags: +ui −old". Plain text only (the templates escape it); an unknown kind or an
//! unexpected detail falls back to the kind and the detail as JSON, so nothing is hidden.

use std::collections::HashMap;

use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::AppState;
use super::pages::{PageError, PageResult, render};
use crate::repo::{Activity, Project};

/// How many changes the project activity page shows.
pub const PROJECT_ACTIVITY_LIMIT: i64 = 200;

/// Milestone names by id, to name a milestone in a sentence.
pub(super) type MilestoneNames = HashMap<i64, String>;

/// One activity row, ready for a template.
pub(super) struct ActivityRow {
    /// The stored time, for `<time datetime>` (`app.js` shows it in local time).
    pub at_iso: String,
    /// `2026-12-08 14:03 UTC`, shown until the script replaces it.
    pub at: String,
    pub actor: String,
    pub sentence: String,
    /// Where the row is about, for the project page: (href, label). Empty href: no link.
    pub about: Option<(String, String)>,
}

impl ActivityRow {
    pub(super) fn new(a: Activity, names: &MilestoneNames) -> Self {
        let about = match (&a.task_key, a.milestone_id) {
            (Some(key), _) => Some((format!("/t/{key}"), key.clone())),
            (None, Some(id)) => Some((
                format!("/m/{id}/edit"),
                names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| format!("milestone {id}")),
            )),
            (None, None) => None,
        };
        Self {
            at: short_time(&a.at),
            at_iso: a.at,
            actor: if a.actor == "mcp" { "mcp" } else { "web" }.to_string(),
            sentence: describe(&a.kind, &a.detail, names),
            about,
        }
    }
}

/// `2026-12-07T15:04:05.123Z` as `2026-12-07 15:04 UTC`.
pub(super) fn short_time(at: &str) -> String {
    match at.get(..16) {
        Some(head) if at.ends_with('Z') => format!("{} UTC", head.replacen('T', " ", 1)),
        _ => at.to_string(),
    }
}

/// The sentence for one activity row.
#[must_use]
pub(super) fn describe(kind: &str, detail: &Value, names: &MilestoneNames) -> String {
    let d = detail.as_object();
    let sentence = match (kind, d) {
        ("project.created", Some(d)) => Some(format!("created the project {}", quoted(d, "name"))),
        ("milestone.created", Some(d)) => Some(format!(
            "created milestone {}{}",
            quoted(d, "name"),
            match d.get("due_date") {
                Some(Value::String(due)) => format!(", due {due}"),
                _ => String::new(),
            }
        )),
        ("task.created", Some(d)) => Some(format!(
            "created {} in {}",
            quoted(d, "title"),
            text(d.get("stage"))
        )),
        ("task.moved", Some(d)) => Some(format!(
            "moved from {} to {}",
            text(d.get("from")),
            text(d.get("to"))
        )),
        ("task.reordered", Some(d)) => Some(format!("reordered in {}", text(d.get("stage")))),
        ("task.purged", Some(d)) => Some(format!(
            "purged task {} {}",
            text(d.get("key")),
            quoted(d, "title")
        )),
        ("milestone.purged", Some(d)) => Some(format!(
            "purged milestone {}; {} task{} kept without a milestone",
            quoted(d, "name"),
            text(d.get("tasks_detached")),
            if d.get("tasks_detached").and_then(Value::as_i64) == Some(1) {
                ""
            } else {
                "s"
            }
        )),
        ("project.updated" | "milestone.updated" | "task.updated", Some(d)) => changes(d, names),
        _ => None,
    };
    sentence.unwrap_or_else(|| fallback(kind, detail))
}

/// The unknown-kind form: the kind, then the detail as JSON.
fn fallback(kind: &str, detail: &Value) -> String {
    match detail {
        Value::Null => kind.to_string(),
        Value::Object(o) if o.is_empty() => kind.to_string(),
        other => format!("{kind} {other}"),
    }
}

/// `{field: {from, to}}` as "renamed from A to B; priority from low to high". `None` when a
/// field is unknown or not in the expected shape (the row then falls back to JSON).
fn changes(d: &Map<String, Value>, names: &MilestoneNames) -> Option<String> {
    if d.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for (field, change) in d {
        let c = change.as_object()?;
        let (from, to) = (c.get("from"), c.get("to"));
        parts.push(match field.as_str() {
            "name" | "title" => format!("renamed from {} to {}", text(from), text(to)),
            "description" if c.get("changed").is_some() => "description changed".to_string(),
            "archived" => match to {
                Some(Value::Bool(true)) => "archived".to_string(),
                Some(Value::Bool(false)) => "unarchived".to_string(),
                _ => return None,
            },
            "due_date" => match (from, to) {
                (_, Some(Value::Null) | None) => "due date cleared".to_string(),
                (Some(Value::Null) | None, Some(t)) => format!("due date set to {}", text(Some(t))),
                (f, t) => format!("due date from {} to {}", text(f), text(t)),
            },
            "priority" => format!("priority from {} to {}", text(from), text(to)),
            "milestone_id" => match (from, to) {
                (_, Some(Value::Null) | None) => "milestone removed".to_string(),
                (_, Some(t)) => format!("milestone set to {}", milestone(t, names)),
            },
            "tags" => tags(from?, to?)?,
            _ => return None,
        });
    }
    Some(parts.join("; "))
}

/// "tags: +ui −old", case-insensitive like the tags themselves.
fn tags(from: &Value, to: &Value) -> Option<String> {
    let list = |v: &Value| -> Option<Vec<String>> {
        v.as_array()?
            .iter()
            .map(|t| t.as_str().map(str::to_string))
            .collect()
    };
    let (old, new) = (list(from)?, list(to)?);
    let has = |v: &[String], t: &str| v.iter().any(|x| x.eq_ignore_ascii_case(t));
    let added = new
        .iter()
        .filter(|t| !has(&old, t))
        .map(|t| format!("+{t}"));
    let removed = old
        .iter()
        .filter(|t| !has(&new, t))
        .map(|t| format!("\u{2212}{t}"));
    let all: Vec<String> = added.chain(removed).collect();
    Some(if all.is_empty() {
        "tags changed".to_string()
    } else {
        format!("tags: {}", all.join(" "))
    })
}

fn milestone(id: &Value, names: &MilestoneNames) -> String {
    id.as_i64().and_then(|i| names.get(&i)).map_or_else(
        || format!("milestone {}", text(Some(id))),
        |n| format!("\u{201c}{n}\u{201d}"),
    )
}

/// A detail value as text: strings as they are, nothing as "none".
fn text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "none".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn quoted(d: &Map<String, Value>, field: &str) -> String {
    format!("\u{201c}{}\u{201d}", text(d.get(field)))
}

// ---------------------------------------------------------------------------------------------
// Project activity page

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct ActivityQuery {
    actor: String,
}

#[derive(Template)]
#[template(path = "activity.html")]
struct ActivityPage {
    project: Project,
    /// "", "web" or "mcp".
    actor: &'static str,
    rows: Vec<ActivityRow>,
    limit: i64,
}

pub(super) async fn project_activity(
    State(app): State<AppState>,
    Path(key): Path<String>,
    Query(q): Query<ActivityQuery>,
) -> PageResult {
    let actor = match q.actor.as_str() {
        "" => "",
        "web" => "web",
        "mcp" => "mcp",
        _ => {
            return Err(PageError::new(
                StatusCode::BAD_REQUEST,
                "actor must be web or mcp",
            ));
        }
    };
    let project = app.repo.get_project(&key).await?;
    let names = milestone_names(&app, &project.key).await?;
    let rows = app
        .repo
        .recent_project_activity(
            &project.key,
            (!actor.is_empty()).then_some(actor),
            PROJECT_ACTIVITY_LIMIT,
        )
        .await?
        .into_iter()
        .map(|a| ActivityRow::new(a, &names))
        .collect();
    render(&ActivityPage {
        project,
        actor,
        rows,
        limit: PROJECT_ACTIVITY_LIMIT,
    })
}

/// Every milestone of a project (archived too) by id.
pub(super) async fn milestone_names(
    app: &AppState,
    project_key: &str,
) -> Result<MilestoneNames, PageError> {
    Ok(app
        .repo
        .list_milestones(project_key, true)
        .await?
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[allow(clippy::needless_pass_by_value)] // reads better at the call sites
    fn say(kind: &str, detail: Value) -> String {
        let names = MilestoneNames::from([(7, "Phase 1".to_string())]);
        describe(kind, &detail, &names)
    }

    #[test]
    fn every_kind_reads_as_a_sentence() {
        assert_eq!(
            say(
                "project.created",
                json!({"key": "PLUG", "name": "PlugPass"})
            ),
            "created the project \u{201c}PlugPass\u{201d}"
        );
        assert_eq!(
            say(
                "milestone.created",
                json!({"name": "Phase 1", "due_date": "2026-12-31"})
            ),
            "created milestone \u{201c}Phase 1\u{201d}, due 2026-12-31"
        );
        assert_eq!(
            say(
                "milestone.created",
                json!({"name": "Phase 1", "due_date": null})
            ),
            "created milestone \u{201c}Phase 1\u{201d}"
        );
        assert_eq!(
            say(
                "task.created",
                json!({"title": "Board", "stage": "To Do", "tags": []})
            ),
            "created \u{201c}Board\u{201d} in To Do"
        );
        assert_eq!(
            say("task.moved", json!({"from": "To Do", "to": "Done"})),
            "moved from To Do to Done"
        );
        assert_eq!(
            say(
                "task.moved",
                json!({"from": "To Do", "to": "Done", "before": "PLUG-2"})
            ),
            "moved from To Do to Done"
        );
        assert_eq!(
            say("task.reordered", json!({"stage": "Review", "before": null})),
            "reordered in Review"
        );
        assert_eq!(
            say("task.purged", json!({"key": "PLUG-3", "title": "Old"})),
            "purged task PLUG-3 \u{201c}Old\u{201d}"
        );
        assert_eq!(
            say(
                "milestone.purged",
                json!({"name": "Phase 1", "tasks_detached": 1})
            ),
            "purged milestone \u{201c}Phase 1\u{201d}; 1 task kept without a milestone"
        );
    }

    #[test]
    fn updates_list_each_change() {
        assert_eq!(
            say(
                "task.updated",
                json!({
                    "title": {"from": "A", "to": "B"},
                    "description": {"changed": true, "from_len": 1, "to_len": 2},
                })
            ),
            "description changed; renamed from A to B"
        );
        assert_eq!(
            say(
                "task.updated",
                json!({"tags": {"from": ["db", "old"], "to": ["DB", "ui"]}})
            ),
            "tags: +ui \u{2212}old"
        );
        assert_eq!(
            say(
                "task.updated",
                json!({"priority": {"from": "low", "to": "high"}})
            ),
            "priority from low to high"
        );
        assert_eq!(
            say(
                "task.updated",
                json!({"milestone_id": {"from": null, "to": 7}})
            ),
            "milestone set to \u{201c}Phase 1\u{201d}"
        );
        assert_eq!(
            say(
                "task.updated",
                json!({"milestone_id": {"from": 7, "to": 9}})
            ),
            "milestone set to milestone 9"
        );
        assert_eq!(
            say(
                "task.updated",
                json!({"milestone_id": {"from": 7, "to": null}})
            ),
            "milestone removed"
        );
        assert_eq!(
            say(
                "milestone.updated",
                json!({"due_date": {"from": null, "to": "2026-01-02"}})
            ),
            "due date set to 2026-01-02"
        );
        assert_eq!(
            say(
                "milestone.updated",
                json!({"due_date": {"from": "2026-01-01", "to": "2026-01-02"}})
            ),
            "due date from 2026-01-01 to 2026-01-02"
        );
        assert_eq!(
            say(
                "milestone.updated",
                json!({"due_date": {"from": "2026-01-01", "to": null}})
            ),
            "due date cleared"
        );
        assert_eq!(
            say(
                "project.updated",
                json!({"archived": {"from": false, "to": true}})
            ),
            "archived"
        );
        assert_eq!(
            say(
                "project.updated",
                json!({"name": {"from": "A", "to": "B"}, "archived": {"from": true, "to": false}})
            ),
            "unarchived; renamed from A to B"
        );
    }

    #[test]
    fn unknown_kinds_and_shapes_fall_back_to_json() {
        assert_eq!(
            say("task.exploded", json!({"x": 1})),
            "task.exploded {\"x\":1}"
        );
        assert_eq!(say("task.exploded", json!({})), "task.exploded");
        assert_eq!(
            say("task.updated", json!({"colour": {"from": "a", "to": "b"}})),
            "task.updated {\"colour\":{\"from\":\"a\",\"to\":\"b\"}}"
        );
        assert_eq!(say("task.updated", json!({})), "task.updated");
        assert_eq!(say("task.moved", json!("odd")), "task.moved \"odd\"");
    }

    #[test]
    fn times_are_shortened_to_minutes() {
        assert_eq!(
            short_time("2026-12-07T15:04:05.123Z"),
            "2026-12-07 15:04 UTC"
        );
        assert_eq!(short_time("odd"), "odd");
    }
}
