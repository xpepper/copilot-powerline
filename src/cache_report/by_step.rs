//! The Cache Cost Report's Step-by-Step breakdown of one Session: what each
//! Step sent and cost, and which Steps were Prefix Losses.

use super::by_model::Figures;
use super::by_session::describe;
use super::steps::{PricedStep, StepGap};
use super::thousands;
use crate::db::SessionRow;
use std::borrow::Cow;
use std::fmt::Write;

/// One Session's figures and the Steps the breakdown lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Breakdown<'a> {
    pub total: Figures,
    /// The Steps listed, each with its position in the Session, from 1.
    pub shown: Vec<(usize, &'a PricedStep)>,
}

/// The breakdown of one Session's `steps`, in the order they were recorded.
/// It lists them all with `all_steps`, else only the Steps worth a look.
pub fn breakdown(steps: &[PricedStep], all_steps: bool) -> Breakdown<'_> {
    let mut total = Figures::default();
    let mut shown = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        total.add(&Figures::from(step));
        if all_steps || index == 0 || worth_a_look(step) {
            shown.push((index + 1, step));
        }
    }
    Breakdown { total, shown }
}

/// A Step at least this long after the previous Step of its group is listed.
const LONG_STEP_GAP_MS: i64 = 5 * 60 * 1_000;

/// A Step that cost at least this many USD is listed.
const COSTLY_STEP_USD: f64 = 0.40;

/// Whether `step` is a Prefix Loss, came after a long Step Gap, or cost a
/// lot.
fn worth_a_look(step: &PricedStep) -> bool {
    step.prefix_loss_cost_usd.is_some()
        || matches!(step.step_gap, StepGap::Ms(ms) if ms >= LONG_STEP_GAP_MS)
        || step.actual_usd >= COSTLY_STEP_USD
}

/// The breakdown as text: the Session's id, repository and summary, its
/// totals, and a line per listed Step.
pub fn render(session_id: &str, row: Option<&SessionRow>, breakdown: &Breakdown) -> String {
    let total = &breakdown.total;
    let mut text = format!(
        "=== STEP-BY-STEP BREAKDOWN ===\n\nSession {}\n",
        describe(session_id, row)
    );
    let _ = writeln!(
        text,
        "Actual=${:.2} | NoCache=${:.2} | Saved=${:.2} | Losses={} | Loss=${:.2}",
        total.actual_usd,
        total.no_cache_usd,
        total.saved_usd(),
        total.prefix_losses,
        total.prefix_loss_cost_usd
    );
    for (position, step) in &breakdown.shown {
        let _ = writeln!(
            text,
            "  #{position:>3} {:<8}Z | gap {:>7} | {:<18} | prompt={:>7} rd={:>7} wr={:>7} in={:>6} out={:>5} | ${:.3}{}",
            step.created_at
                .as_deref()
                .and_then(|at| at.get(11..19))
                .unwrap_or(""),
            step_gap(step.step_gap),
            step.model,
            thousands(step.prompt_tokens),
            thousands(step.cache_read_tokens),
            thousands(step.cache_write_tokens + step.cache_write_1h_tokens),
            thousands(step.input_tokens),
            thousands(step.output_tokens),
            step.actual_usd,
            if step.prefix_loss_cost_usd.is_some() {
                " << LOSS"
            } else {
                ""
            }
        );
    }
    text
}

/// The Step Gap in minutes, `start` for the first Step of its group, or `?`
/// when it is unknown.
fn step_gap(step_gap: StepGap) -> Cow<'static, str> {
    match step_gap {
        StepGap::Start => Cow::Borrowed("start"),
        StepGap::Unknown => Cow::Borrowed("?"),
        // Seconds first, then minutes, as the reference script divides.
        StepGap::Ms(ms) => Cow::Owned(format!("{:.1}m", ms as f64 / 1_000.0 / 60.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lists_the_first_step() {
        let steps = [plain(), plain()];

        assert_eq!(shown(&steps), [1]);
    }

    #[test]
    fn test_lists_every_prefix_loss() {
        let steps = [plain(), plain(), lost(0.02), plain()];

        assert_eq!(shown(&steps), [1, 3]);
    }

    #[test]
    fn test_lists_a_step_after_a_step_gap_of_five_minutes_but_not_just_under() {
        let steps = [plain(), after(300_000), after(299_999), after(1_800_000)];

        assert_eq!(shown(&steps), [1, 2, 4]);
    }

    #[test]
    fn test_does_not_list_a_step_for_an_unknown_step_gap_or_for_starting_its_group() {
        let unknown = PricedStep {
            step_gap: StepGap::Unknown,
            ..plain()
        };
        let starts_a_sub_agent = PricedStep {
            step_gap: StepGap::Start,
            ..plain()
        };
        let steps = [plain(), unknown, starts_a_sub_agent];

        assert_eq!(shown(&steps), [1]);
    }

    #[test]
    fn test_lists_a_step_that_cost_forty_cents_but_not_just_under() {
        let steps = [plain(), costing(0.40), costing(0.399_999), costing(1.0)];

        assert_eq!(shown(&steps), [1, 2, 4]);
    }

    #[test]
    fn test_lists_every_step_when_asked_for_all() {
        let steps = [plain(), plain(), plain()];

        let breakdown = breakdown(&steps, true);

        assert_eq!(positions(&breakdown), [1, 2, 3]);
    }

    #[test]
    fn test_the_totals_cover_every_step_not_only_the_listed_ones() {
        let steps = [costing(0.10), costing(0.20), lost(0.05)];

        let total = breakdown(&steps, false).total;

        assert_eq!(total.steps, 3);
        assert_eq!(total.actual_usd, 0.10 + 0.20 + 0.01);
        assert_eq!(total.prefix_losses, 1);
        assert_eq!(total.prefix_loss_cost_usd, 0.05);
    }

    #[test]
    fn test_renders_the_session_its_totals_and_a_line_per_listed_step() {
        let steps = [
            PricedStep {
                created_at: Some("2026-11-01T10:00:00.000Z".to_string()),
                model: "claude-sonnet-4.6".to_string(),
                prompt_tokens: 12_000,
                input_tokens: 1_000,
                cache_write_tokens: 11_000,
                output_tokens: 300,
                actual_usd: 0.0514,
                no_cache_usd: 0.09,
                ..PricedStep::default()
            },
            PricedStep {
                created_at: Some("2026-11-01T10:12:30.000Z".to_string()),
                model: "claude-sonnet-4.6".to_string(),
                step_gap: StepGap::Ms(750_000),
                prompt_tokens: 1_234_567,
                cache_read_tokens: 1_000,
                cache_write_tokens: 200_000,
                cache_write_1h_tokens: 33_567,
                input_tokens: 1_000_000,
                output_tokens: 12_345,
                actual_usd: 0.4,
                no_cache_usd: 0.61,
                prefix_loss_cost_usd: Some(0.126),
                ..PricedStep::default()
            },
            PricedStep {
                model: "a-model-name-longer-than-eighteen".to_string(),
                step_gap: StepGap::Unknown,
                actual_usd: 0.5,
                ..PricedStep::default()
            },
        ];
        let row = SessionRow {
            id: "s1".to_string(),
            repository: Some("invented-org/invented-repo".to_string()),
            cwd: None,
            summary: Some(" Invented\nsummary ".to_string()),
        };

        let text = render("s1-full-id", Some(&row), &breakdown(&steps, false));

        assert_eq!(text, EXPECTED_RENDER);
    }

    #[test]
    fn test_a_session_without_a_sessions_row_is_unknown_with_an_empty_summary() {
        let steps = [plain()];

        let text = render("s1", None, &breakdown(&steps, false));

        assert!(text.contains("\nSession s1 (unknown): \n"), "{text}");
    }

    // Helpers.

    const EXPECTED_RENDER: &str = "\
=== STEP-BY-STEP BREAKDOWN ===

Session s1-full-id (invented-org/invented-repo): Invented summary
Actual=$0.95 | NoCache=$0.70 | Saved=$-0.25 | Losses=1 | Loss=$0.13
  #  1 10:00:00Z | gap   start | claude-sonnet-4.6  | prompt= 12,000 rd=      0 wr= 11,000 in= 1,000 out=  300 | $0.051
  #  2 10:12:30Z | gap   12.5m | claude-sonnet-4.6  | prompt=1,234,567 rd=  1,000 wr=233,567 in=1,000,000 out=12,345 | $0.400 << LOSS
  #  3         Z | gap       ? | a-model-name-longer-than-eighteen | prompt=      0 rd=      0 wr=      0 in=     0 out=    0 | $0.500
";

    /// A cheap Step a minute after the previous Step of its group.
    fn plain() -> PricedStep {
        PricedStep {
            step_gap: StepGap::Ms(60_000),
            actual_usd: 0.01,
            ..PricedStep::default()
        }
    }

    fn after(step_gap_ms: i64) -> PricedStep {
        PricedStep {
            step_gap: StepGap::Ms(step_gap_ms),
            ..plain()
        }
    }

    fn costing(actual_usd: f64) -> PricedStep {
        PricedStep {
            actual_usd,
            ..plain()
        }
    }

    fn lost(prefix_loss_cost_usd: f64) -> PricedStep {
        PricedStep {
            prefix_loss_cost_usd: Some(prefix_loss_cost_usd),
            ..plain()
        }
    }

    fn shown(steps: &[PricedStep]) -> Vec<usize> {
        positions(&breakdown(steps, false))
    }

    fn positions(breakdown: &Breakdown) -> Vec<usize> {
        breakdown
            .shown
            .iter()
            .map(|(position, _)| *position)
            .collect()
    }
}
