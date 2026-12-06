//! The Cache Cost Report's most expensive Sessions: what each of them was
//! billed, where it ran and what it was about.

use super::by_model::Figures;
use super::steps::PricedStep;
use crate::db::SessionRow;
use std::collections::HashMap;
use std::fmt::Write;

/// One Session's figures over the window, and what only its own Steps show.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionFigures {
    pub id: String,
    /// When the Session's first Step in the window was recorded, or `None`
    /// when that Step has no time.
    pub first_created_at: Option<String>,
    /// Each model the Session used and how many Steps it took, in the order
    /// the models first appear.
    pub models: Vec<(String, u64)>,
    pub totals: Figures,
}

/// Each Session's figures, highest actual price first. Of Sessions with the
/// same price, the one whose first Step was read first comes first.
pub fn breakdown(steps: &[PricedStep]) -> Vec<SessionFigures> {
    let mut sessions: Vec<SessionFigures> = Vec::new();
    let mut indexes: HashMap<&str, usize> = HashMap::new();
    for step in steps {
        let index = match indexes.get(step.session_id.as_str()) {
            Some(&index) => index,
            None => {
                indexes.insert(&step.session_id, sessions.len());
                sessions.push(SessionFigures {
                    id: step.session_id.clone(),
                    first_created_at: step.created_at.clone(),
                    models: Vec::new(),
                    totals: Figures::default(),
                });
                sessions.len() - 1
            }
        };
        let session = &mut sessions[index];
        match session
            .models
            .iter_mut()
            .find(|(model, _)| *model == step.model)
        {
            Some((_, steps)) => *steps += 1,
            None => session.models.push((step.model.clone(), 1)),
        }
        session.totals.add(&Figures::from(step));
    }
    // A stable sort keeps Sessions of equal price in the order they first
    // appear.
    sessions.sort_by(|a, b| b.totals.actual_usd.total_cmp(&a.totals.actual_usd));
    sessions
}

/// The `top` most expensive Sessions as a text table, one row each. `rows`
/// holds the `sessions` rows, which name each Session's repository and
/// summary.
pub fn render(sessions: &[SessionFigures], top: usize, rows: &[SessionRow]) -> String {
    let header = format!(
        "{:<8} | {:<10} | {:<22} | {:<18} | {:>5} | {:>5} | {:>7} | {:>6} | {:>6} | {:>7} | {:>8} | {:>6} | {:>6} | {}",
        "Session",
        "Date",
        "Repo",
        "Model",
        "Steps",
        "Hit%",
        "In+Wr$",
        "Read$",
        "Out$",
        "Actual$",
        "NoCache$",
        "Losses",
        "Loss$",
        "Summary"
    );
    let rule = "-".repeat(header.len());
    let mut table = format!("=== 2. TOP {top} MOST EXPENSIVE SESSIONS ===\n{header}\n{rule}\n");
    let by_id: HashMap<&str, &SessionRow> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    for session in sessions.iter().take(top) {
        let row = by_id.get(session.id.as_str()).copied();
        let totals = &session.totals;
        let _ = writeln!(
            table,
            "{:<8} | {:<10} | {:<22} | {:<18} | {:>5} | {:>4.1}% | {:>7.2} | {:>6.2} | {:>6.2} | {:>7.2} | {:>8.2} | {:>6} | {:>6.2} | {}",
            cut(&session.id, 8),
            cut(session.first_created_at.as_deref().unwrap_or(""), 10),
            cut(repo(row), 22),
            cut(&model_label(&session.models), 18),
            totals.steps,
            totals.cache_hit_percent(),
            totals.input_and_writes_usd(),
            totals.cache_read_usd,
            totals.output_usd,
            totals.actual_usd,
            totals.no_cache_usd,
            totals.prefix_losses,
            totals.prefix_loss_cost_usd,
            summary(row)
        );
    }
    table
}

/// The Session `session_id`, followed by its repository in parentheses and
/// its summary, from its `sessions` row `row`.
pub(super) fn describe(session_id: &str, row: Option<&SessionRow>) -> String {
    format!("{session_id} ({}): {}", repo(row), summary(row))
}

/// The model with the most Steps, of models with as many the first to
/// appear, followed by `+K` when the Session used K other models.
fn model_label(models: &[(String, u64)]) -> String {
    let Some((primary, _)) = models
        .iter()
        .reduce(|most, model| if model.1 > most.1 { model } else { most })
    else {
        return String::new();
    };
    if models.len() > 1 {
        return format!("{}+{}", cut(primary, 15), models.len() - 1);
    }
    primary.clone()
}

/// The `Repo` column: the Session's `repository`, else the last part of its
/// `cwd`, else `unknown`.
pub(super) fn repo(row: Option<&SessionRow>) -> &str {
    row.and_then(|row| {
        row.repository
            .as_deref()
            .filter(|repository| !repository.is_empty())
            .or_else(|| {
                row.cwd
                    .as_deref()
                    .filter(|cwd| !cwd.is_empty())
                    .map(last_part)
            })
    })
    .unwrap_or("unknown")
}

/// The last part of `path`, without its trailing slashes.
fn last_part(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map_or(trimmed, |(_, last)| last)
}

/// The `Summary` column: the Session's summary on one line, without the
/// whitespace at either end, cut to 50 characters.
pub(super) fn summary(row: Option<&SessionRow>) -> String {
    row.and_then(|row| row.summary.as_deref())
        .unwrap_or("")
        .replace('\n', " ")
        .trim()
        .chars()
        .take(50)
        .collect()
}

/// `text` cut to its first `width` characters.
pub(super) fn cut(text: &str, width: usize) -> &str {
    match text.char_indices().nth(width) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sums_the_steps_of_each_session() {
        let sessions = breakdown(&[
            step("s1", "a", 1.0),
            at(step("s2", "a", 2.0), Some("2026-11-01T11:00:00.000Z")),
            at(step("s1", "b", 3.0), Some("2026-11-01T12:00:00.000Z")),
            at(step("s1", "a", 4.0), Some("2026-11-01T13:00:00.000Z")),
        ]);

        assert_eq!(ids(&sessions), ["s1", "s2"]);
        assert_eq!(
            sessions[0].first_created_at.as_deref(),
            Some("2026-11-01T10:00:00.000Z")
        );
        assert_eq!(
            sessions[0].models,
            [("a".to_string(), 2), ("b".to_string(), 1)]
        );
        assert_eq!(
            sessions[0].totals,
            Figures {
                steps: 3,
                actual_usd: 8.0,
                ..Figures::default()
            }
        );
        assert_eq!(sessions[1].models, [("a".to_string(), 1)]);
        assert_eq!(
            sessions[1].totals,
            Figures {
                steps: 1,
                actual_usd: 2.0,
                ..Figures::default()
            }
        );
    }

    #[test]
    fn test_lists_sessions_by_actual_price_highest_first() {
        let sessions = three_sessions_out_of_price_order();

        assert_eq!(ids(&sessions), ["dear", "middle", "cheap"]);
    }

    #[test]
    fn test_sessions_of_equal_price_keep_the_order_they_first_appear() {
        let sessions = breakdown(&[
            step("first", "m", 1.0),
            step("second", "m", 1.0),
            step("dear", "m", 2.0),
        ]);

        assert_eq!(ids(&sessions), ["dear", "first", "second"]);
    }

    #[test]
    fn test_lists_at_most_the_top_sessions_asked_for() {
        let sessions = three_sessions_out_of_price_order();

        let two = render(&sessions, 2, &[]);

        assert!(two.starts_with("=== 2. TOP 2 MOST EXPENSIVE SESSIONS ===\n"));
        assert_eq!(listed(&two), ["dear", "middle"]);
        assert_eq!(listed(&render(&sessions, 0, &[])), [] as [&str; 0]);
    }

    #[test]
    fn test_the_session_column_shows_the_first_eight_characters_of_the_id() {
        let long = breakdown(&[step("c3d4e5f6-0000-4000-8000-000000000003", "m", 1.0)]);
        let short = breakdown(&[step("s1", "m", 1.0)]);

        assert_eq!(column(&render(&long, 15, &[]), SESSION), "c3d4e5f6");
        assert_eq!(column(&render(&short, 15, &[]), SESSION), "s1");
    }

    #[test]
    fn test_the_date_is_the_day_of_the_sessions_first_step() {
        let sessions = breakdown(&[
            at(step("s1", "a", 2.0), Some("2026-11-02T23:59:00.000Z")),
            at(step("s1", "a", 1.0), Some("2026-11-03T00:01:00.000Z")),
            at(step("s2", "a", 1.0), None),
        ]);

        let table = render(&sessions, 15, &[]);

        assert_eq!(cell(table.lines().nth(3).unwrap(), DATE), "2026-11-02");
        assert_eq!(cell(table.lines().nth(4).unwrap(), DATE), "");
    }

    #[test]
    fn test_the_model_column_names_the_model_with_the_most_steps_and_the_others() {
        assert_eq!(model_column(&[("a", 2), ("b", 1), ("c", 1)]), "a+2");
    }

    #[test]
    fn test_of_models_with_as_many_steps_the_model_column_names_the_first_to_appear() {
        assert_eq!(model_column(&[("b", 2), ("a", 2)]), "b+1");
    }

    #[test]
    fn test_the_model_column_cuts_a_long_name_shorter_when_it_counts_the_others() {
        assert_eq!(
            model_column(&[("invented-large-v2", 2), ("tiny", 1)]),
            "invented-large-+1"
        );
    }

    #[test]
    fn test_the_model_column_cuts_the_model_name_to_eighteen_characters() {
        assert_eq!(
            model_column(&[("invented-large-v2-2026", 1)]),
            "invented-large-v2-"
        );
    }

    #[test]
    fn test_the_repo_is_the_sessions_repository() {
        let rows = [row("s1", Some("octo/widgets"), Some("/work/demo"), None)];

        assert_eq!(column(&rendered(&rows), REPO), "octo/widgets");
    }

    #[test]
    fn test_an_empty_repository_falls_back_to_the_working_directory() {
        let rows = [row("s1", Some(""), Some("/work/demo"), None)];

        assert_eq!(column(&rendered(&rows), REPO), "demo");
    }

    #[test]
    fn test_without_a_repository_the_repo_is_the_last_part_of_the_working_directory() {
        // A root directory has no last part, so the Repo is left empty.
        for (cwd, expected) in [
            ("/work/demo", "demo"),
            ("/work/demo/", "demo"),
            ("demo", "demo"),
            ("/", ""),
        ] {
            let rows = [row("s1", None, Some(cwd), None)];

            assert_eq!(column(&rendered(&rows), REPO), expected, "{cwd:?}");
        }
    }

    #[test]
    fn test_the_repo_is_cut_to_22_characters() {
        let rows = [row(
            "s1",
            Some("invented-org/invented-report"),
            Some("/work/demo"),
            None,
        )];

        assert_eq!(column(&rendered(&rows), REPO), "invented-org/invented-");
    }

    #[test]
    fn test_the_repo_is_unknown_without_a_repository_or_a_working_directory() {
        let neither = [row("s1", None, None, None)];
        let no_cwd = [row("s1", Some(""), None, None)];
        let empty_cwd = [row("s1", None, Some(""), None)];

        assert_eq!(column(&rendered(&neither), REPO), "unknown");
        assert_eq!(column(&rendered(&no_cwd), REPO), "unknown");
        assert_eq!(column(&rendered(&empty_cwd), REPO), "unknown");
    }

    #[test]
    fn test_the_repo_is_unknown_and_the_summary_empty_without_a_sessions_row() {
        assert_eq!(column(&rendered(&[]), REPO), "unknown");
        assert_eq!(column(&rendered(&[]), SUMMARY), "");
    }

    #[test]
    fn test_the_summary_is_one_line_without_the_whitespace_at_its_ends_cut_to_fifty_characters() {
        let rows = [row(
            "s1",
            None,
            None,
            Some(
                "  Invented summary of the first Session, long enough\nto be cut off at fifty characters\n",
            ),
        )];

        assert_eq!(
            column(&rendered(&rows), SUMMARY),
            "Invented summary of the first Session, long enough"
        );
    }

    #[test]
    fn test_renders_a_row_per_session() {
        let lost = PricedStep {
            prompt_tokens: 400,
            cache_read_tokens: 100,
            input_usd: 0.01,
            cache_read_usd: 0.02,
            cache_write_usd: 0.03,
            cache_write_1h_usd: 0.04,
            output_usd: 0.05,
            no_cache_usd: 10.0,
            prefix_loss_cost_usd: Some(0.12),
            ..step("s1", "claude-sonnet-4.6", 2.0)
        };

        let table = render(&breakdown(&[lost, step("s2", "gpt-5", 1.0)]), 15, &[]);

        assert_eq!(
            table,
            "\
=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
----------------------------------------------------------------------------------------------------------------------------------------------------------------
s1       | 2026-11-01 | unknown                | claude-sonnet-4.6  |     1 | 25.0% |    0.08 |   0.02 |   0.05 |    2.00 |    10.00 |      1 |   0.12 |\x20
s2       | 2026-11-01 | unknown                | gpt-5              |     1 |  0.0% |    0.00 |   0.00 |   0.00 |    1.00 |     0.00 |      0 |   0.00 |\x20
"
        );
    }

    // Helpers.

    const AT: &str = "2026-11-01T10:00:00.000Z";

    // Columns of a row, as split on their separator.
    const SESSION: usize = 0;
    const DATE: usize = 1;
    const REPO: usize = 2;
    const MODEL: usize = 3;
    const SUMMARY: usize = 13;

    /// A Step of `model` in the Session `session`, recorded at `AT` and
    /// billed `actual_usd`, with no other figures.
    fn step(session: &str, model: &str, actual_usd: f64) -> PricedStep {
        PricedStep {
            session_id: session.to_string(),
            created_at: Some(AT.to_string()),
            model: model.to_string(),
            actual_usd,
            ..PricedStep::default()
        }
    }

    /// The Step `step` recorded at `created_at` instead, or at no time.
    fn at(mut step: PricedStep, created_at: Option<&str>) -> PricedStep {
        step.created_at = created_at.map(str::to_string);
        step
    }

    /// The Sessions `cheap`, `dear` and `middle`, billed $1, $9 and $4 and
    /// read in that order, so they are not yet in price order.
    fn three_sessions_out_of_price_order() -> Vec<SessionFigures> {
        breakdown(&[
            step("cheap", "m", 1.0),
            step("dear", "m", 9.0),
            step("middle", "m", 4.0),
        ])
    }

    /// A `sessions` row.
    fn row(
        id: &str,
        repository: Option<&str>,
        cwd: Option<&str>,
        summary: Option<&str>,
    ) -> SessionRow {
        SessionRow {
            id: id.to_string(),
            repository: repository.map(str::to_string),
            cwd: cwd.map(str::to_string),
            summary: summary.map(str::to_string),
        }
    }

    fn ids(sessions: &[SessionFigures]) -> Vec<&str> {
        sessions.iter().map(|session| session.id.as_str()).collect()
    }

    /// The Model column of the Session whose Steps ran each of `models` as
    /// many times as listed, in that order.
    fn model_column(models: &[(&str, u64)]) -> String {
        let steps: Vec<PricedStep> = models
            .iter()
            .flat_map(|&(model, count)| (0..count).map(move |_| step("s1", model, 1.0)))
            .collect();
        column(&render(&breakdown(&steps), 15, &[]), MODEL).to_string()
    }

    /// The table of the Session `s1`, billed $1, given the `sessions` rows.
    fn rendered(rows: &[SessionRow]) -> String {
        render(&breakdown(&[step("s1", "m", 1.0)]), 15, rows)
    }

    /// Cell `index` of the table's last row, without its padding.
    fn column(table: &str, index: usize) -> &str {
        cell(table.lines().last().unwrap(), index)
    }

    /// The Session ids the table lists, one per row.
    fn listed(table: &str) -> Vec<&str> {
        table
            .lines()
            .skip(3)
            .map(|line| cell(line, SESSION))
            .collect()
    }

    fn cell(line: &str, index: usize) -> &str {
        line.split(" | ").nth(index).unwrap().trim_end()
    }
}
