//! The Cache Cost Report's Sessions with 1-hour cache writes: which Steps
//! wrote them, with which models, and what they cost.

use super::by_session::{cut, repo, summary};
use super::steps::PricedStep;
use super::thousands;
use crate::db::SessionRow;
use std::collections::HashMap;
use std::fmt::Write;

/// What one Session's Steps wrote to the 1-hour cache.
#[derive(Debug, Clone, PartialEq)]
pub struct OneHourWrites {
    pub session_id: String,
    /// The models that wrote 1-hour entries, in name order.
    pub models: Vec<String>,
    /// How many Steps wrote 1-hour entries.
    pub steps: u64,
    pub tokens: i64,
    pub cost_usd: f64,
}

/// The 1-hour cache writes of each Session that has any.
pub fn breakdown(steps: &[PricedStep]) -> Vec<OneHourWrites> {
    let mut sessions: Vec<OneHourWrites> = Vec::new();
    let mut indexes: HashMap<&str, usize> = HashMap::new();
    for step in steps.iter().filter(|step| step.cache_write_1h_tokens > 0) {
        let index = match indexes.get(step.session_id.as_str()) {
            Some(&index) => index,
            None => {
                indexes.insert(&step.session_id, sessions.len());
                sessions.push(OneHourWrites {
                    session_id: step.session_id.clone(),
                    models: Vec::new(),
                    steps: 0,
                    tokens: 0,
                    cost_usd: 0.0,
                });
                sessions.len() - 1
            }
        };
        let session = &mut sessions[index];
        if let Err(at) = session.models.binary_search(&step.model) {
            session.models.insert(at, step.model.clone());
        }
        session.steps += 1;
        session.tokens += step.cache_write_1h_tokens;
        session.cost_usd += step.cache_write_1h_usd;
    }
    // A stable sort keeps Sessions of equal cost in the order they first
    // appear.
    sessions.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    sessions
}

/// The section's text, or `None` when no Session wrote 1-hour entries.
/// `rows` holds the `sessions` rows, which name each Session's repository
/// and summary.
pub fn render(sessions: &[OneHourWrites], rows: &[SessionRow]) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }
    let mut section = "=== 4. SESSIONS WITH cache_write_1h ===\n".to_string();
    let by_id: HashMap<&str, &SessionRow> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    for session in sessions {
        let row = by_id.get(session.session_id.as_str()).copied();
        // Writing to a String cannot fail.
        let _ = writeln!(
            section,
            "{:<8} | {:<24} | models={} | steps={} | tokens={} | cost=${:.2} | {}",
            cut(&session.session_id, 8),
            cut(repo(row), 24),
            session.models.join(","),
            session.steps,
            thousands(session.tokens),
            session.cost_usd,
            summary(row)
        );
    }
    Some(section)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sums_only_the_steps_that_wrote_one_hour_entries() {
        let sessions = breakdown(&[
            wrote("s1", "claude-sonnet-4.6", 1_000, 0.25),
            step("s1", "claude-sonnet-4.6"),
            wrote("s1", "claude-sonnet-4.6", 2_500, 0.5),
        ]);

        assert_eq!(
            sessions,
            [OneHourWrites {
                session_id: "s1".to_string(),
                models: vec!["claude-sonnet-4.6".to_string()],
                steps: 2,
                tokens: 3_500,
                cost_usd: 0.75,
            }]
        );
    }

    #[test]
    fn test_lists_sessions_by_one_hour_write_cost_highest_first() {
        let sessions = breakdown(&[
            wrote("cheap", "m", 1, 0.1),
            wrote("tie-first", "m", 1, 0.2),
            wrote("dear", "m", 1, 0.9),
            wrote("tie-second", "m", 1, 0.2),
        ]);

        assert_eq!(ids(&sessions), ["dear", "tie-first", "tie-second", "cheap"]);
    }

    #[test]
    fn test_names_each_model_that_wrote_one_hour_entries_once_in_name_order() {
        let sessions = breakdown(&[
            wrote("s1", "claude-sonnet-4.6", 1, 0.1),
            step("s1", "gpt-5"),
            wrote("s1", "claude-opus-4.6", 1, 0.1),
            wrote("s1", "claude-sonnet-4.6", 1, 0.1),
        ]);

        assert_eq!(sessions[0].models, ["claude-opus-4.6", "claude-sonnet-4.6"]);
    }

    #[test]
    fn test_a_window_without_one_hour_writes_has_no_sessions() {
        assert_eq!(breakdown(&[step("s1", "claude-sonnet-4.6")]), []);
    }

    #[test]
    fn test_renders_a_line_per_session_with_its_repo_and_summary() {
        let sessions = breakdown(&[
            wrote(
                "c3d4e5f6-0000-4000-8000-000000000003",
                "claude-sonnet-4.6",
                1_234_567,
                0.004,
            ),
            wrote("s2", "claude-opus-4.6", 2_000, 1.5),
        ]);
        let rows = [SessionRow {
            id: "c3d4e5f6-0000-4000-8000-000000000003".to_string(),
            repository: Some("invented-org/invented-report".to_string()),
            cwd: None,
            summary: Some(" Invented\nsummary ".to_string()),
        }];

        assert_eq!(
            render(&sessions, &rows).unwrap(),
            "\
=== 4. SESSIONS WITH cache_write_1h ===
s2       | unknown                  | models=claude-opus-4.6 | steps=1 | tokens=2,000 | cost=$1.50 |\x20
c3d4e5f6 | invented-org/invented-re | models=claude-sonnet-4.6 | steps=1 | tokens=1,234,567 | cost=$0.00 | Invented summary
"
        );
    }

    #[test]
    fn test_renders_nothing_without_sessions() {
        assert_eq!(render(&[], &[]), None);
    }

    // Helpers.

    fn ids(sessions: &[OneHourWrites]) -> Vec<&str> {
        sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect()
    }

    /// A Step of `model` in the Session `session` with no 1-hour writes.
    fn step(session: &str, model: &str) -> PricedStep {
        PricedStep {
            session_id: session.to_string(),
            model: model.to_string(),
            actual_usd: 1.0,
            ..PricedStep::default()
        }
    }

    /// A Step that wrote `tokens` 1-hour tokens for `usd`.
    fn wrote(session: &str, model: &str, tokens: i64, usd: f64) -> PricedStep {
        PricedStep {
            cache_write_1h_tokens: tokens,
            cache_write_1h_usd: usd,
            ..step(session, model)
        }
    }
}
