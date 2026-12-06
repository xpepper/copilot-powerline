//! The Cache Cost Report's Prefix Loss rate by Step Gap: how often a Step
//! lost its prefix, by the time since the previous Step of its agent.

use super::steps::{PREFIX_LOSS_MIN_TOKENS, PricedStep};
use std::fmt::Write;

/// A Model Family, as the table groups models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFamily {
    Claude5m,
    Claude1h,
    OpenAi,
    Gemini,
}

impl ModelFamily {
    /// The families in the order the table lists them, which is the order of
    /// their discriminants.
    const ALL: [Self; 4] = [Self::Claude5m, Self::Claude1h, Self::OpenAi, Self::Gemini];

    /// The family of the model that ran `step`, or `None` for another model.
    /// A Claude Step is in the 1-hour family when it wrote 1-hour cache
    /// tokens.
    fn of(step: &PricedStep) -> Option<Self> {
        let model = &step.model;
        if model.contains("claude") {
            Some(if step.cache_write_1h_tokens > 0 {
                Self::Claude1h
            } else {
                Self::Claude5m
            })
        } else if model.contains("gpt") {
            Some(Self::OpenAi)
        } else if model.contains("gemini") {
            Some(Self::Gemini)
        } else {
            None
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Claude5m => "Claude 5m",
            Self::Claude1h => "Claude 1h",
            Self::OpenAi => "OpenAI",
            Self::Gemini => "Gemini",
        }
    }
}

/// How many Steps the rate counts in a cell, and how many of them were
/// Prefix Losses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub losses: u64,
    pub counted: u64,
}

impl Cell {
    /// The share of the counted Steps that were Prefix Losses, in percent.
    fn rate_percent(self) -> f64 {
        self.losses as f64 / self.counted as f64 * 100.0
    }

    /// `<rate>% (<losses>/<counted>)`, or `-` when nothing was counted.
    fn text(self) -> String {
        if self.counted == 0 {
            return "-".to_string();
        }
        format!(
            "{:5.1}% ({}/{})",
            self.rate_percent(),
            self.losses,
            self.counted
        )
    }
}

/// Where each Step Gap bucket ends and the next begins, in seconds.
const BUCKET_BOUNDS_SECS: [i64; 3] = [300, 1_800, 3_600];
const BUCKETS: usize = BUCKET_BOUNDS_SECS.len() + 1;
const BUCKET_LABELS: [&str; BUCKETS] = ["0-5m", "5-30m", "30-60m", ">60m"];

/// The bucket of a Step Gap of `step_gap_ms`: how many bounds it has reached. A
/// negative Step Gap, of Steps recorded out of order, is in the first one.
fn bucket(step_gap_ms: i64) -> usize {
    BUCKET_BOUNDS_SECS
        .iter()
        .filter(|&&bound| step_gap_ms >= bound * 1_000)
        .count()
}

/// The cells of each family, in the order the table lists the families, by
/// bucket, shortest Step Gap first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakdown {
    pub cells: [[Cell; BUCKETS]; ModelFamily::ALL.len()],
}

/// Counts the Steps that have a Step Gap, by the family of their model and
/// the bucket of that Step Gap.
pub fn breakdown(steps: &[PricedStep]) -> Breakdown {
    let mut cells = [[Cell::default(); BUCKETS]; ModelFamily::ALL.len()];
    for step in steps {
        let (Some(family), Some(step_gap_ms)) = (ModelFamily::of(step), step.counted_step_gap_ms)
        else {
            continue;
        };
        let cell = &mut cells[family as usize][bucket(step_gap_ms)];
        cell.counted += 1;
        cell.losses += u64::from(step.prefix_loss_cost_usd.is_some());
    }
    Breakdown { cells }
}

/// The width of a cell, the length of the longest header,
/// `30-60m (losses/steps)`.
const CELL_WIDTH: usize = 21;

/// The breakdown as a text table, one row per family.
pub fn render(breakdown: &Breakdown) -> String {
    let header = table_row(
        "Family",
        BUCKET_LABELS.map(|label| format!("{label} (losses/steps)")),
    );
    let rule = "-".repeat(header.len());
    let mut table = format!(
        "=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >={}K TOKENS) ===\n{header}\n{rule}\n",
        PREFIX_LOSS_MIN_TOKENS / 1_000
    );
    for (family, cells) in ModelFamily::ALL.iter().zip(&breakdown.cells) {
        let _ = writeln!(
            table,
            "{}",
            table_row(family.label(), cells.map(Cell::text))
        );
    }
    table
}

/// A row of the table. The last cell is not padded.
fn table_row(label: &str, cells: [String; BUCKETS]) -> String {
    let mut row = format!("{label:<10}");
    for cell in cells {
        let _ = write!(row, " | {cell:<CELL_WIDTH$}");
    }
    row.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_each_step_gap_bucket_starts_at_its_lower_bound() {
        // Each Step Gap in milliseconds, and the bucket it falls in.
        for (step_gap_ms, bucket) in [
            (0, 0),
            (299_000, 0),
            (299_999, 0),
            (300_000, 1),
            (1_799_000, 1),
            (1_800_000, 2),
            (3_599_000, 2),
            (3_600_000, 3),
            (86_400_000, 3),
        ] {
            let result = breakdown(&[counted_step("claude-large", step_gap_ms, false)]);

            assert_eq!(
                cell(&result, ModelFamily::Claude5m, bucket).counted,
                1,
                "{step_gap_ms} ms"
            );
            assert_eq!(counted_in_all(&result), 1, "{step_gap_ms} ms");
        }
    }

    #[test]
    fn test_the_families_are_listed_in_the_order_of_their_discriminants() {
        for (index, family) in ModelFamily::ALL.into_iter().enumerate() {
            assert_eq!(family as usize, index, "{}", family.label());
        }
    }

    #[test]
    fn test_a_negative_step_gap_is_in_the_first_bucket() {
        let result = breakdown(&[counted_step("claude-large", -60_000, false)]);

        assert_eq!(cell(&result, ModelFamily::Claude5m, 0).counted, 1);
    }

    #[test]
    fn test_a_claude_step_is_in_the_1h_family_when_it_wrote_1h_cache_tokens() {
        let with_1h = PricedStep {
            cache_write_1h_tokens: 1,
            ..counted_step("claude-large", 0, false)
        };
        let without = counted_step("claude-large", 0, false);

        let result = breakdown(&[with_1h, without]);

        assert_eq!(cell(&result, ModelFamily::Claude1h, 0).counted, 1);
        assert_eq!(cell(&result, ModelFamily::Claude5m, 0).counted, 1);
        assert_eq!(counted_in_all(&result), 2);
    }

    #[test]
    fn test_gpt_and_gemini_models_are_their_own_families() {
        let result = breakdown(&[
            counted_step("invented-gpt-medium", 0, false),
            counted_step("invented-gemini-small", 0, false),
        ]);

        assert_eq!(cell(&result, ModelFamily::OpenAi, 0).counted, 1);
        assert_eq!(cell(&result, ModelFamily::Gemini, 0).counted, 1);
        assert_eq!(counted_in_all(&result), 2);
    }

    #[test]
    fn test_steps_of_other_models_are_left_out() {
        let result = breakdown(&[counted_step("invented-large-v2", 0, true)]);

        assert_eq!(counted_in_all(&result), 0);
    }

    #[test]
    fn test_steps_without_a_step_gap_are_left_out() {
        let step = PricedStep {
            counted_step_gap_ms: None,
            prefix_loss_cost_usd: Some(0.5),
            ..counted_step("claude-large", 0, true)
        };

        assert_eq!(counted_in_all(&breakdown(&[step])), 0);
    }

    #[test]
    fn test_counts_each_cells_steps_and_the_prefix_losses_among_them() {
        let mut steps = counted_steps("gemini-small", 600_000, 5, 2);
        steps.extend(counted_steps("gemini-small", 3_700_000, 1, 1));

        let result = breakdown(&steps);

        assert_eq!(
            cell(&result, ModelFamily::Gemini, 1),
            Cell {
                losses: 2,
                counted: 5
            }
        );
        assert_eq!(
            cell(&result, ModelFamily::Gemini, 3),
            Cell {
                losses: 1,
                counted: 1
            }
        );
        assert_eq!(counted_in_all(&result), 6);
    }

    #[test]
    fn test_renders_a_row_per_family_and_a_dash_for_a_cell_without_steps() {
        let mut steps = counted_steps("claude-large", 60_000, 16, 1);
        steps.extend(counted_steps("claude-large", 600_000, 16, 3));
        steps.extend(counted_steps("claude-large", 4_000_000, 1, 0));
        steps.extend(counted_steps("gpt-medium", 2_000_000, 3, 2));
        steps.extend(counted_steps("gemini-small", 4_000_000, 4, 4));

        assert_eq!(
            render(&breakdown(&steps)),
            "\
=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
--------------------------------------------------------------------------------------------------------
Claude 5m  |   6.2% (1/16)         |  18.8% (3/16)         | -                     |   0.0% (0/1)
Claude 1h  | -                     | -                     | -                     | -
OpenAI     | -                     | -                     |  66.7% (2/3)          | -
Gemini     | -                     | -                     | -                     | 100.0% (4/4)
"
        );
    }

    // Helpers.

    /// A Step of `model` that the rate counts after a Step Gap of `step_gap_ms`,
    /// and that is a Prefix Loss when `lost`.
    fn counted_step(model: &str, step_gap_ms: i64, lost: bool) -> PricedStep {
        PricedStep {
            model: model.to_string(),
            counted_step_gap_ms: Some(step_gap_ms),
            prefix_loss_cost_usd: lost.then_some(0.5),
            ..PricedStep::default()
        }
    }

    /// `count` Steps like `counted` Steps, the first `losses` of them Prefix
    /// Losses.
    fn counted_steps(
        model: &str,
        step_gap_ms: i64,
        count: usize,
        losses: usize,
    ) -> Vec<PricedStep> {
        (0..count)
            .map(|index| counted_step(model, step_gap_ms, index < losses))
            .collect()
    }

    fn cell(result: &Breakdown, family: ModelFamily, bucket: usize) -> Cell {
        result.cells[family as usize][bucket]
    }

    fn counted_in_all(result: &Breakdown) -> u64 {
        result.cells.iter().flatten().map(|cell| cell.counted).sum()
    }
}
