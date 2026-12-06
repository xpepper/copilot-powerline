//! The Cache Cost Report's breakdown by model: what each model's Steps cost,
//! what the Prompt Cache saved, and what their Prefix Losses cost.

use super::steps::PricedStep;
use std::fmt::Write;

/// The summed figures of a set of Steps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Figures {
    pub steps: u64,
    pub prompt_tokens: i64,
    pub cache_read_tokens: i64,
    pub input_usd: f64,
    pub cache_read_usd: f64,
    pub cache_write_usd: f64,
    pub cache_write_1h_usd: f64,
    pub output_usd: f64,
    pub actual_usd: f64,
    pub no_cache_usd: f64,
    pub prefix_losses: u64,
    pub prefix_loss_cost_usd: f64,
}

impl Figures {
    /// The Cache Hit Rate, in percent: prompt tokens read from the Prompt
    /// Cache.
    pub fn cache_hit_percent(&self) -> f64 {
        if self.prompt_tokens == 0 {
            return 0.0;
        }
        self.cache_read_tokens as f64 / self.prompt_tokens as f64 * 100.0
    }

    /// Both kinds of cache write, the 5-minute and the 1-hour one.
    pub fn cache_writes_usd(&self) -> f64 {
        self.cache_write_usd + self.cache_write_1h_usd
    }

    /// What the Prompt Cache saved: the No-Cache Price minus the actual price.
    pub fn saved_usd(&self) -> f64 {
        self.no_cache_usd - self.actual_usd
    }

    /// Input plus both kinds of cache write, added in that order. The order
    /// matters: a sum that falls exactly on half a cent prints a different
    /// cent when the two cache writes are added together first.
    pub fn input_and_writes_usd(&self) -> f64 {
        self.input_usd + self.cache_write_usd + self.cache_write_1h_usd
    }

    /// Adds `other`'s figures to these.
    pub fn add(&mut self, other: &Self) {
        self.steps += other.steps;
        self.prompt_tokens += other.prompt_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.input_usd += other.input_usd;
        self.cache_read_usd += other.cache_read_usd;
        self.cache_write_usd += other.cache_write_usd;
        self.cache_write_1h_usd += other.cache_write_1h_usd;
        self.output_usd += other.output_usd;
        self.actual_usd += other.actual_usd;
        self.no_cache_usd += other.no_cache_usd;
        self.prefix_losses += other.prefix_losses;
        self.prefix_loss_cost_usd += other.prefix_loss_cost_usd;
    }
}

impl From<&PricedStep> for Figures {
    /// The figures of one Step: a Prefix Loss counts as one loss.
    fn from(step: &PricedStep) -> Self {
        Self {
            steps: 1,
            prompt_tokens: step.prompt_tokens,
            cache_read_tokens: step.cache_read_tokens,
            input_usd: step.input_usd,
            cache_read_usd: step.cache_read_usd,
            cache_write_usd: step.cache_write_usd,
            cache_write_1h_usd: step.cache_write_1h_usd,
            output_usd: step.output_usd,
            actual_usd: step.actual_usd,
            no_cache_usd: step.no_cache_usd,
            prefix_losses: u64::from(step.prefix_loss_cost_usd.is_some()),
            prefix_loss_cost_usd: step.prefix_loss_cost_usd.unwrap_or(0.0),
        }
    }
}

/// Each model's figures, highest actual price first, and their total.
#[derive(Debug, Clone, PartialEq)]
pub struct Breakdown {
    pub models: Vec<(String, Figures)>,
    pub total: Figures,
}

pub fn breakdown(steps: &[PricedStep]) -> Breakdown {
    let mut models: Vec<(String, Figures)> = Vec::new();
    for step in steps {
        let index = match models.iter().position(|(model, _)| *model == step.model) {
            Some(index) => index,
            None => {
                models.push((step.model.clone(), Figures::default()));
                models.len() - 1
            }
        };
        models[index].1.add(&Figures::from(step));
    }
    // A stable sort keeps models of equal price in the order they first
    // appear.
    models.sort_by(|(_, a), (_, b)| b.actual_usd.total_cmp(&a.actual_usd));
    let mut total = Figures::default();
    for (_, figures) in &models {
        total.add(figures);
    }
    Breakdown { models, total }
}

/// The breakdown as a text table, one row per model and a TOTAL row.
pub fn render(breakdown: &Breakdown) -> String {
    let header = format!(
        "{:<20} | {:>5} | {:>5} | {:>7} | {:>7} | {:>7} | {:>7} | {:>8} | {:>9} | {:>8} | {:>6} | {:>7}",
        "Model",
        "Steps",
        "Hit%",
        "Input$",
        "Write$",
        "Read$",
        "Out$",
        "Actual$",
        "NoCache$",
        "Saved$",
        "Losses",
        "Loss$"
    );
    let rule = "-".repeat(header.len());
    let mut table = format!("=== 1. BREAKDOWN BY MODEL ===\n{header}\n{rule}\n");
    for (model, figures) in &breakdown.models {
        table_row(&mut table, model, figures);
    }
    table.push_str(&rule);
    table.push('\n');
    table_row(&mut table, "TOTAL", &breakdown.total);
    table
}

fn table_row(table: &mut String, label: &str, figures: &Figures) {
    let _ = writeln!(
        table,
        "{label:<20} | {:>5} | {:>4.1}% | {:>7.2} | {:>7.2} | {:>7.2} | {:>7.2} | {:>8.2} | {:>9.2} | {:>8.2} | {:>6} | {:>7.2}",
        figures.steps,
        figures.cache_hit_percent(),
        figures.input_usd,
        figures.cache_writes_usd(),
        figures.cache_read_usd,
        figures.output_usd,
        figures.actual_usd,
        figures.no_cache_usd,
        figures.saved_usd(),
        figures.prefix_losses,
        figures.prefix_loss_cost_usd,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sums_each_models_steps() {
        let result = breakdown(&[
            priced("a", 1.0, Some(0.25)),
            priced("b", 5.0, None),
            priced("a", 2.0, None),
        ]);

        let (model, a) = &result.models[1];
        assert_eq!(model, "a");
        assert_eq!(a.steps, 2);
        assert_eq!(a.prompt_tokens, 2 * PROMPT);
        assert_eq!(a.cache_read_tokens, 2 * CACHE_READ);
        assert_eq!(a.input_usd, 2.0 * 0.01);
        assert_eq!(a.cache_read_usd, 2.0 * 0.02);
        assert_eq!(a.cache_write_usd, 2.0 * 0.03);
        assert_eq!(a.cache_write_1h_usd, 2.0 * 0.04);
        assert_eq!(a.output_usd, 2.0 * 0.05);
        assert_eq!(a.actual_usd, 3.0);
        assert_eq!(a.no_cache_usd, 2.0 * 10.0);
        assert_eq!(a.prefix_losses, 1);
        assert_eq!(a.prefix_loss_cost_usd, 0.25);
    }

    #[test]
    fn test_lists_models_by_actual_price_highest_first() {
        let result = breakdown(&[
            priced("cheap", 1.0, None),
            priced("dear", 9.0, None),
            priced("middle", 4.0, None),
        ]);

        assert_eq!(names(&result), ["dear", "middle", "cheap"]);
    }

    #[test]
    fn test_models_of_equal_price_keep_the_order_they_first_appear() {
        let result = breakdown(&[
            priced("first", 1.0, None),
            priced("second", 1.0, None),
            priced("dear", 2.0, None),
        ]);

        assert_eq!(names(&result), ["dear", "first", "second"]);
    }

    #[test]
    fn test_total_adds_up_every_model() {
        let result = breakdown(&[
            priced("a", 1.0, Some(0.5)),
            priced("b", 2.0, Some(0.25)),
            priced("b", 2.0, None),
        ]);

        let mut expected = result.models[0].1.clone();
        expected.add(&result.models[1].1);
        assert_eq!(result.total, expected);
        assert_eq!(result.total.steps, 3);
        assert_eq!(result.total.prefix_losses, 2);
        assert_eq!(result.total.prefix_loss_cost_usd, 0.75);
        assert_eq!(result.total.actual_usd, 5.0);
    }

    #[test]
    fn test_cache_hit_percent_is_the_share_of_prompt_tokens_read() {
        let figures = Figures {
            prompt_tokens: 400,
            cache_read_tokens: 100,
            ..Figures::default()
        };

        assert_eq!(figures.cache_hit_percent(), 25.0);
        assert_eq!(Figures::default().cache_hit_percent(), 0.0);
    }

    #[test]
    fn test_saved_is_the_no_cache_price_minus_the_actual_price() {
        let figures = Figures {
            no_cache_usd: 10.0,
            actual_usd: 4.0,
            cache_write_usd: 1.0,
            cache_write_1h_usd: 0.5,
            ..Figures::default()
        };

        assert_eq!(figures.saved_usd(), 6.0);
        assert_eq!(figures.cache_writes_usd(), 1.5);
    }

    #[test]
    fn test_input_and_writes_round_as_the_reference_script_rounds_a_sum_on_half_a_cent() {
        // Their exact sum is 1.785. Adding both cache writes first gives the
        // double just below it, which prints 1.78.
        let figures = Figures {
            input_usd: 0.637955,
            cache_write_usd: 0.262425,
            cache_write_1h_usd: 0.88462,
            ..Figures::default()
        };

        assert_eq!(format!("{:.2}", figures.input_and_writes_usd()), "1.79");
    }

    #[test]
    fn test_renders_a_row_per_model_and_a_total() {
        let table = render(&breakdown(&[
            priced("claude-sonnet-4.6", 2.0, Some(0.125)),
            priced("gpt-5", 1.0, None),
        ]));

        assert_eq!(
            table,
            "\
=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-sonnet-4.6    |     1 | 25.0% |    0.01 |    0.07 |    0.02 |    0.05 |     2.00 |     10.00 |     8.00 |      1 |    0.12
gpt-5                |     1 | 25.0% |    0.01 |    0.07 |    0.02 |    0.05 |     1.00 |     10.00 |     9.00 |      0 |    0.00
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |     2 | 25.0% |    0.02 |    0.14 |    0.04 |    0.10 |     3.00 |     20.00 |    17.00 |      1 |    0.12
"
        );
    }

    // Helpers.

    const PROMPT: i64 = 400;
    const CACHE_READ: i64 = 100;

    /// A Step of `model` with fixed token prices, the given actual price and
    /// Prefix Loss Cost, and a No-Cache Price of $10.
    fn priced(model: &str, actual_usd: f64, prefix_loss_cost_usd: Option<f64>) -> PricedStep {
        PricedStep {
            model: model.to_string(),
            prompt_tokens: PROMPT,
            cache_read_tokens: CACHE_READ,
            input_usd: 0.01,
            cache_read_usd: 0.02,
            cache_write_usd: 0.03,
            cache_write_1h_usd: 0.04,
            output_usd: 0.05,
            actual_usd,
            no_cache_usd: 10.0,
            prefix_loss_cost_usd,
            ..PricedStep::default()
        }
    }

    fn names(result: &Breakdown) -> Vec<&str> {
        result
            .models
            .iter()
            .map(|(model, _)| model.as_str())
            .collect()
    }
}
