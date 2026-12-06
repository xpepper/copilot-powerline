//! The Cache Cost Report's breakdown by model: what each model's Steps cost,
//! what the Prompt Cache saved, and what their Prefix Losses cost.

use super::figures::Figures;
use super::steps::PricedStep;
use std::fmt::Write;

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
