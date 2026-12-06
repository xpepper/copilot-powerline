//! The Cache Cost Report that `copilot-powerline report` prints: a look back
//! over past Sessions in Copilot's database, by how they used the Prompt
//! Cache.

mod by_model;
mod by_session;
mod by_step_gap;
mod steps;

use crate::db;
use std::path::Path;

/// The report on the Steps of the last `days` days before `now_secs` (Unix
/// seconds), or of all history when `days` is 0, read from the database at
/// `db_path`. It lists the `top` most expensive Sessions. Returns the text to
/// print, or the error to report.
pub fn run(db_path: &Path, days: u32, top: usize, now_secs: u64) -> Result<String, String> {
    if !db_path.exists() {
        return Err(format!("Database not found: {}", db_path.display()));
    }
    let window = Window::new(days, now_secs);
    let rows = db::read_usage_rows(db_path, window.since.as_deref())?;
    if rows.is_empty() {
        return Ok(format!("No usage rows found for {}.\n", window.label));
    }
    let steps = steps::price_steps(&rows)?;
    let sessions = db::read_sessions(db_path)?;
    // Each table ends with a newline, so one more separates the sections by
    // a blank line.
    Ok(format!(
        "Report window: {} | {} steps\n\n{}\n{}\n{}",
        window.label,
        thousands(rows.len()),
        by_model::render(&by_model::breakdown(&steps)),
        by_session::render(&by_session::breakdown(&steps), top, &sessions),
        by_step_gap::render(&by_step_gap::breakdown(&steps))
    ))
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

/// `count` with a comma between each group of three digits.
fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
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
    fn test_a_missing_database_is_an_error() {
        let error = run(Path::new("/no/such/session-store.db"), 30, 15, 0).unwrap_err();

        assert_eq!(error, "Database not found: /no/such/session-store.db");
    }
}
