//! The figures that the Cache Cost Report sums over a set of Steps: what
//! its sections print for a model, a Session or the whole window.

use super::steps::PricedStep;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
