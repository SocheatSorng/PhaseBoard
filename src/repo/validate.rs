//! Input rules shared by every caller (web and MCP). Each check returns the cleaned value or a
//! message that says what is allowed.

use crate::error::{Error, Result};

pub const KEY_MIN: usize = 2;
pub const KEY_MAX: usize = 10;
pub const NAME_MAX: usize = 200;
pub const TITLE_MAX: usize = 300;
pub const DESCRIPTION_MAX: usize = 20_000;
pub const TAG_MAX: usize = 40;
pub const TAGS_MAX: usize = 20;

/// A project key: 2 to 10 letters or digits, starting with a letter. Returned upper-case.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn project_key(raw: &str) -> Result<String> {
    let key = raw.trim().to_ascii_uppercase();
    let ok = (KEY_MIN..=KEY_MAX).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_uppercase())
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if ok {
        Ok(key)
    } else {
        Err(Error::Invalid(format!(
            "project key must be {KEY_MIN} to {KEY_MAX} letters or digits, starting with a letter (got {raw:?})"
        )))
    }
}

/// A task key such as `PLUG-12`: project key and task number.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn task_key(raw: &str) -> Result<(String, i64)> {
    let bad = || {
        Error::Invalid(format!(
            "task key must look like PLUG-12 (project key, dash, number); got {raw:?}"
        ))
    };
    let (key, number) = raw.trim().rsplit_once('-').ok_or_else(bad)?;
    let key = project_key(key).map_err(|_| bad())?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return Err(bad());
    }
    let number: i64 = number.parse().map_err(|_| bad())?;
    if number < 1 {
        return Err(bad());
    }
    Ok((key, number))
}

/// A one-line text (name, title): trimmed, not empty, at most `max` characters, no control
/// characters.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn line(field: &str, raw: &str, max: usize) -> Result<String> {
    let v = raw.trim();
    if v.is_empty() {
        return Err(Error::Invalid(format!("{field} must not be empty")));
    }
    if v.chars().count() > max {
        return Err(Error::Invalid(format!(
            "{field} must be at most {max} characters"
        )));
    }
    if v.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "{field} must be one line without control characters"
        )));
    }
    Ok(v.to_string())
}

/// A multi-line text (Markdown description): may be empty; tabs and newlines allowed, other
/// control characters refused.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn text(field: &str, raw: &str, max: usize) -> Result<String> {
    if raw.chars().count() > max {
        return Err(Error::Invalid(format!(
            "{field} must be at most {max} characters"
        )));
    }
    if raw
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(Error::Invalid(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(raw.trim_end().to_string())
}

/// A calendar date `YYYY-MM-DD`.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn date(field: &str, raw: &str) -> Result<String> {
    let value = raw.trim();
    let bad = || {
        Error::Invalid(format!(
            "{field} must be a date like 2026-12-31 (got {raw:?})"
        ))
    };
    let bytes = value.as_bytes();
    if !value.is_ascii() || bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(bad());
    }
    let num = |part: &str| -> Option<u32> {
        if part.chars().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let (Some(year), Some(month), Some(day)) =
        (num(&value[..4]), num(&value[5..7]), num(&value[8..]))
    else {
        return Err(bad());
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(bad()),
    };
    if !(1900..=9999).contains(&year) || day == 0 || day > days {
        return Err(bad());
    }
    Ok(value.to_string())
}

/// Tag names: each a short line, at most [`TAGS_MAX`], duplicates (ignoring case) dropped.
///
/// # Errors
/// When the input breaks the rule; the message says what is allowed.
pub fn tags(raw: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for t in raw {
        let t = line("tag", t, TAG_MAX)?;
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
            out.push(t);
        }
    }
    if out.len() > TAGS_MAX {
        return Err(Error::Invalid(format!(
            "a task can have at most {TAGS_MAX} tags"
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_keys() {
        assert_eq!(project_key(" plug ").unwrap(), "PLUG");
        assert_eq!(project_key("A1").unwrap(), "A1");
        for bad in ["", "A", "1AB", "AB-C", "ABCDEFGHIJK", "ÄB", "A B"] {
            assert!(project_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn task_keys() {
        assert_eq!(task_key("plug-12").unwrap(), ("PLUG".into(), 12));
        for bad in [
            "PLUG",
            "PLUG-",
            "PLUG-0",
            "PLUG--1",
            "PLUG-1a",
            "-1",
            "PLUG-+1",
            "PLUG-99999999999999999999",
        ] {
            assert!(task_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn lines_and_texts() {
        assert_eq!(line("title", "  Hi  ", 10).unwrap(), "Hi");
        assert!(line("title", "   ", 10).is_err());
        assert!(line("title", "a\nb", 10).is_err());
        assert!(line("title", &"x".repeat(11), 10).is_err());
        assert_eq!(text("d", "a\n\tb\n", 10).unwrap(), "a\n\tb");
        assert!(text("d", "a\u{0}b", 10).is_err());
        assert!(text("d", "\u{1b}[31m", 10).is_err());
    }

    #[test]
    fn dates() {
        assert_eq!(date("due", "2026-12-31").unwrap(), "2026-12-31");
        assert!(date("due", "2028-02-29").is_ok());
        for bad in [
            "2027-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-1-01",
            "26-01-01",
            "2026/01/01",
            "2026-01-32",
            "+026-01-01",
            "2é6-01-01",
        ] {
            assert!(date("due", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn tag_lists() {
        let t = tags(&["ui".into(), "UI".into(), " db ".into()]).unwrap();
        assert_eq!(t, ["ui", "db"]);
        let many: Vec<String> = (0..=TAGS_MAX).map(|i| format!("t{i}")).collect();
        assert!(tags(&many).is_err());
    }
}
