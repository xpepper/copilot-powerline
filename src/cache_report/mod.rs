//! The Cache Cost Report that `copilot-powerline report` prints: a look back
//! over past Sessions in Copilot's database, by how they used the Prompt
//! Cache.

mod by_model;
mod by_session;
mod by_step;
mod by_step_gap;
mod columns;
mod figures;
mod one_hour_writes;
mod steps;

use crate::db;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

/// Why the report was not printed, and the code to exit with.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    pub exit_code: i32,
}

impl From<String> for Failure {
    /// An error, which exits with 1.
    fn from(message: String) -> Self {
        Self {
            message,
            exit_code: 1,
        }
    }
}

/// A session prefix that matches more than one Session exits with 2, as a
/// usage error does.
const AMBIGUOUS_SESSION_EXIT_CODE: i32 = 2;

/// The report on the Steps of the last `days` days before `now_secs` (Unix
/// seconds), or of all history when `days` is 0, read from the database at
/// `db_path`. It lists the `top` most expensive Sessions. Returns the text to
/// print, or the error to report.
pub fn run(db_path: &Path, days: u32, top: usize, now_secs: u64) -> Result<String, Failure> {
    check_exists(db_path)?;
    let window = Window::new(days, now_secs);
    let rows = db::read_usage_rows(db_path, window.since.as_deref())?;
    if rows.is_empty() {
        return Ok(format!("No usage rows found for {}.\n", window.label));
    }
    let steps = steps::price_steps(&rows)?;
    let sessions = db::read_sessions(db_path)?;
    // Each table ends with a newline, so one more separates the sections by
    // a blank line.
    let mut report = format!(
        "Report window: {} | {}\n\n{}\n{}\n{}",
        window.label,
        step_count(rows.len()),
        by_model::render(&by_model::breakdown(&steps)),
        by_session::render(&by_session::breakdown(&steps), top, &sessions),
        by_step_gap::render(&by_step_gap::breakdown(&steps))
    );
    if let Some(section) = one_hour_writes::render(&one_hour_writes::breakdown(&steps), &sessions) {
        report.push('\n');
        report.push_str(&section);
    }
    Ok(report)
}

/// The report on the one Session whose id starts with `prefix`, from the
/// database at `db_path`: its breakdown by model, then its Steps, all of them
/// with `all_steps`, else only those worth a look. Returns the text to print,
/// or why it was not printed.
pub fn run_session(db_path: &Path, prefix: &str, all_steps: bool) -> Result<String, Failure> {
    check_exists(db_path)?;
    let label = format!("session prefix '{prefix}'");
    let rows = db::read_session_usage_rows(db_path, prefix)?;
    let Some(first) = rows.first() else {
        return Ok(format!("No usage rows found for {label}.\n"));
    };
    let session_id = first.session_id.as_str();
    let sessions = db::read_sessions(db_path)?;
    let matches: BTreeSet<&str> = rows.iter().map(|row| row.session_id.as_str()).collect();
    if matches.len() > 1 {
        return Err(ambiguous_prefix(prefix, &matches, &sessions));
    }
    let steps = steps::price_steps(&rows)?;
    let row = sessions.iter().find(|row| row.id == session_id);
    Ok(format!(
        "Report window: {label} | {}\n\n{}\n{}",
        step_count(rows.len()),
        by_model::render(&by_model::breakdown(&steps)),
        by_step::render(session_id, row, &by_step::breakdown(&steps, all_steps))
    ))
}

fn check_exists(db_path: &Path) -> Result<(), Failure> {
    if db_path.exists() {
        return Ok(());
    }
    Err(format!("Database not found: {}", db_path.display()).into())
}

/// The failure of a `prefix` that matches each Session of `matches`: it
/// lists them, with their repository and summary.
fn ambiguous_prefix(
    prefix: &str,
    matches: &BTreeSet<&str>,
    sessions: &[db::SessionRow],
) -> Failure {
    let mut message = format!(
        "Session prefix '{prefix}' matches {} Sessions; give a longer prefix:",
        matches.len()
    );
    for session_id in matches {
        let row = sessions.iter().find(|row| row.id == *session_id);
        // Writing to a String cannot fail.
        let _ = write!(message, "\n  {}", columns::describe(session_id, row));
    }
    Failure {
        message,
        exit_code: AMBIGUOUS_SESSION_EXIT_CODE,
    }
}

/// Which Steps the report covers.
struct Window {
    /// The earliest `created_at` included, or `None` for all history.
    since: Option<String>,
    label: String,
}

impl Window {
    fn new(days: u32, now_secs: u64) -> Self {
        if days == 0 {
            return Self {
                since: None,
                label: "all history".to_string(),
            };
        }
        let since = crate::utc::format_timestamp(now_secs.saturating_sub(u64::from(days) * 86_400));
        Self {
            label: format!("last {days} days (since {since})"),
            since: Some(since),
        }
    }
}

/// One item per Session, in the order each Session first appears, which
/// sections keep for Sessions that sort as equal.
struct SessionGroups<'a, T> {
    items: Vec<T>,
    indexes: HashMap<&'a str, usize>,
}

impl<'a, T> SessionGroups<'a, T> {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            indexes: HashMap::new(),
        }
    }

    /// The item of the Session `session_id`, made with `new` the first time
    /// the Session appears.
    fn entry(&mut self, session_id: &'a str, new: impl FnOnce() -> T) -> &mut T {
        let index = *self.indexes.entry(session_id).or_insert_with(|| {
            self.items.push(new());
            self.items.len() - 1
        });
        &mut self.items[index]
    }

    /// The items, in the order their Sessions first appeared.
    fn into_vec(self) -> Vec<T> {
        self.items
    }
}

/// `count` followed by the word Step, in the plural unless `count` is 1:
/// "1 step", "1,284 steps".
fn step_count(count: usize) -> String {
    let noun = if count == 1 { "step" } else { "steps" };
    format!("{} {noun}", thousands(count))
}

/// The whole number `count` with a comma between each group of three
/// digits, and its sign before them.
fn thousands(count: impl std::fmt::Display) -> String {
    let text = count.to_string();
    let (sign, digits) = text.split_at(usize::from(text.starts_with('-')));
    let mut grouped = String::with_capacity(text.len() + digits.len() / 3);
    grouped.push_str(sign);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_of_some_days_starts_that_many_days_before_now() {
        let window = Window::new(30, 2_592_000 + 90_123);

        assert_eq!(window.since.as_deref(), Some("1970-01-02T01:02:03Z"));
        assert_eq!(window.label, "last 30 days (since 1970-01-02T01:02:03Z)");
    }

    #[test]
    fn test_window_of_zero_days_is_all_history() {
        let window = Window::new(0, 2_592_000);

        assert_eq!(window.since, None);
        assert_eq!(window.label, "all history");
    }

    #[test]
    fn test_thousands_groups_digits_by_three() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(12_345), "12,345");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn test_thousands_keeps_the_sign_of_a_negative_number_before_its_digits() {
        assert_eq!(thousands(-1), "-1");
        assert_eq!(thousands(-123), "-123");
        assert_eq!(thousands(-1_234), "-1,234");
        assert_eq!(thousands(-123_456), "-123,456");
    }

    #[test]
    fn test_step_count_says_step_for_one_and_steps_for_any_other_count() {
        assert_eq!(step_count(0), "0 steps");
        assert_eq!(step_count(1), "1 step");
        assert_eq!(step_count(2), "2 steps");
        assert_eq!(step_count(1_284), "1,284 steps");
    }

    #[test]
    fn test_a_missing_database_is_an_error() {
        let failure = run(Path::new("/no/such/session-store.db"), 30, 15, 0).unwrap_err();

        assert_eq!(
            failure.message,
            "Database not found: /no/such/session-store.db"
        );
        assert_eq!(failure.exit_code, 1);
    }
}
