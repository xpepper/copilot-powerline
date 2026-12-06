//! Prices each Step of the Cache Cost Report from the token details Copilot
//! recorded with it, and tells which Steps are Prefix Losses.

use crate::db::UsageRow;
use crate::spend::NANO_AIU_PER_USD;
use serde::Deserialize;
use std::collections::HashMap;

/// Both the previous prompt and the Step's own prompt must hold at least this
/// many tokens for the Step to count as a Prefix Loss.
pub const PREFIX_LOSS_MIN_TOKENS: i64 = 10_000;

/// A Step that reads less than this share of the previous prompt from the
/// Prompt Cache lost its prefix.
pub const PREFIX_LOSS_MAX_READ_SHARE: f64 = 0.5;

/// The initiator of a Step that compacts the Session, which starts a new
/// prompt on purpose and so is never a Prefix Loss.
const COMPACTION: &str = "compaction";

/// One Step's prices in USD and the tokens the report sums.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PricedStep {
    pub session_id: String,
    /// `created_at`, or empty when the row has none.
    pub created_at: String,
    pub model: String,
    /// `input`, `cache_read`, `cache_write` and `cache_write_1h` tokens.
    pub prompt_tokens: i64,
    pub cache_read_tokens: i64,
    pub input_usd: f64,
    pub cache_read_usd: f64,
    pub cache_write_usd: f64,
    pub cache_write_1h_usd: f64,
    pub output_usd: f64,
    /// What the Step was billed: `total_nano_aiu`, or the sum of its token
    /// prices when that is missing.
    pub actual_usd: f64,
    pub no_cache_usd: f64,
    /// The Prefix Loss Cost, when the Step is a Prefix Loss.
    pub prefix_loss_cost_usd: Option<f64>,
}

/// Prices `rows`, given in the order they were recorded. A Step is compared
/// with the previous Step of the same Session, agent and model.
pub fn price_steps(rows: &[UsageRow]) -> Result<Vec<PricedStep>, String> {
    let mut previous_prompts: HashMap<(&str, &str, &str), i64> = HashMap::new();
    let mut steps = Vec::with_capacity(rows.len());
    for row in rows {
        let details = TokenDetails::parse(row)?;
        let agent = row
            .agent_id
            .as_deref()
            .filter(|agent| !agent.is_empty())
            .unwrap_or("main");
        let previous_prompt = previous_prompts.insert(
            (&row.session_id, agent, &row.model),
            details.prompt_tokens(),
        );
        let prefix_loss_cost_usd = previous_prompt
            .filter(|_| row.initiator.as_deref() != Some(COMPACTION))
            .and_then(|previous| details.prefix_loss_cost_usd(previous));
        steps.push(details.priced(row, prefix_loss_cost_usd));
    }
    Ok(steps)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenDetail {
    token_type: String,
    token_count: i64,
    cost_per_batch: f64,
    batch_size: f64,
}

/// A token type the report prices. Copilot names it in `tokenType`.
#[derive(Debug, Clone, Copy)]
enum TokenType {
    Input,
    CacheRead,
    CacheWrite,
    CacheWrite1h,
    Output,
}

impl TokenType {
    /// The type Copilot calls `name`, or `None` for one the report does not
    /// use.
    fn parse(name: &str) -> Option<Self> {
        match name {
            "input" => Some(Self::Input),
            "cache_read" => Some(Self::CacheRead),
            "cache_write" => Some(Self::CacheWrite),
            "cache_write_1h" => Some(Self::CacheWrite1h),
            "output" => Some(Self::Output),
            _ => None,
        }
    }
}

/// One value for each [`TokenType`].
#[derive(Debug, Default)]
struct PerTokenType<T> {
    input: T,
    cache_read: T,
    cache_write: T,
    cache_write_1h: T,
    output: T,
}

impl<T> PerTokenType<T> {
    fn get(&self, token_type: TokenType) -> &T {
        match token_type {
            TokenType::Input => &self.input,
            TokenType::CacheRead => &self.cache_read,
            TokenType::CacheWrite => &self.cache_write,
            TokenType::CacheWrite1h => &self.cache_write_1h,
            TokenType::Output => &self.output,
        }
    }

    fn get_mut(&mut self, token_type: TokenType) -> &mut T {
        match token_type {
            TokenType::Input => &mut self.input,
            TokenType::CacheRead => &mut self.cache_read,
            TokenType::CacheWrite => &mut self.cache_write,
            TokenType::CacheWrite1h => &mut self.cache_write_1h,
            TokenType::Output => &mut self.output,
        }
    }
}

/// A Step's token counts by type, and the rate in nano AIU per token of each
/// type it lists.
#[derive(Debug, Default)]
struct TokenDetails {
    counts: PerTokenType<i64>,
    rates: PerTokenType<Option<f64>>,
}

impl TokenDetails {
    fn parse(row: &UsageRow) -> Result<Self, String> {
        let unreadable = |reason: String| {
            format!(
                "Unreadable token_details_json in session {}: {reason}",
                row.session_id
            )
        };
        let entries: Vec<TokenDetail> =
            serde_json::from_str(&row.token_details_json).map_err(|e| unreadable(e.to_string()))?;
        let mut details = Self::default();
        for entry in entries {
            if entry.batch_size <= 0.0 {
                return Err(unreadable(format!(
                    "batchSize {} for {}",
                    entry.batch_size, entry.token_type
                )));
            }
            let Some(token_type) = TokenType::parse(&entry.token_type) else {
                continue;
            };
            *details.counts.get_mut(token_type) += entry.token_count;
            *details.rates.get_mut(token_type) = Some(entry.cost_per_batch / entry.batch_size);
        }
        Ok(details)
    }

    fn prompt_tokens(&self) -> i64 {
        let counts = &self.counts;
        counts.input + counts.cache_read + counts.cache_write + counts.cache_write_1h
    }

    fn input_rate(&self) -> f64 {
        self.rates.input.unwrap_or(0.0)
    }

    fn usd(&self, token_type: TokenType) -> f64 {
        (*self.counts.get(token_type) as f64 * self.rates.get(token_type).unwrap_or(0.0))
            / NANO_AIU_PER_USD
    }

    /// The Prefix Loss Cost of this Step after a Step that sent
    /// `previous_prompt` tokens, or `None` when it kept its prefix.
    fn prefix_loss_cost_usd(&self, previous_prompt: i64) -> Option<f64> {
        let prompt = self.prompt_tokens();
        let cache_read = self.counts.cache_read;
        if previous_prompt < PREFIX_LOSS_MIN_TOKENS
            || prompt < PREFIX_LOSS_MIN_TOKENS
            || cache_read as f64 >= PREFIX_LOSS_MAX_READ_SHARE * previous_prompt as f64
        {
            return None;
        }
        let missed_prefix = (previous_prompt.min(prompt) - cache_read).max(0);
        // The lost prefix was paid at the rate of the tokens that can hold it
        // all, the 1-hour cache write first.
        let paid_rate = if self.counts.cache_write_1h >= missed_prefix {
            self.rates.cache_write_1h.unwrap_or(self.input_rate())
        } else if self.counts.cache_write >= missed_prefix {
            self.rates.cache_write.unwrap_or(self.input_rate())
        } else {
            self.input_rate()
        };
        let cache_read_rate = self.rates.cache_read.unwrap_or(0.0);
        Some(missed_prefix as f64 * (paid_rate - cache_read_rate).max(0.0) / NANO_AIU_PER_USD)
    }

    fn priced(&self, row: &UsageRow, prefix_loss_cost_usd: Option<f64>) -> PricedStep {
        let input_usd = self.usd(TokenType::Input);
        let cache_read_usd = self.usd(TokenType::CacheRead);
        let cache_write_usd = self.usd(TokenType::CacheWrite);
        let cache_write_1h_usd = self.usd(TokenType::CacheWrite1h);
        let output_usd = self.usd(TokenType::Output);
        let actual_usd = match row.total_nano_aiu {
            Some(nano) => nano as f64 / NANO_AIU_PER_USD,
            None => input_usd + cache_read_usd + cache_write_usd + cache_write_1h_usd + output_usd,
        };
        PricedStep {
            session_id: row.session_id.clone(),
            created_at: row.created_at.clone(),
            model: row.model.clone(),
            prompt_tokens: self.prompt_tokens(),
            cache_read_tokens: self.counts.cache_read,
            input_usd,
            cache_read_usd,
            cache_write_usd,
            cache_write_1h_usd,
            output_usd,
            actual_usd,
            no_cache_usd: (self.prompt_tokens() as f64 * self.input_rate()) / NANO_AIU_PER_USD
                + output_usd,
            prefix_loss_cost_usd,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prices_each_token_type_at_its_own_rate() {
        let step = only_step(
            step()
                .tokens(&[
                    ("input", 1_000),
                    ("cache_read", 2_000),
                    ("cache_write", 3_000),
                    ("cache_write_1h", 4_000),
                    ("output", 500),
                ])
                .billed(9_999_999),
        );

        assert_eq!(step.prompt_tokens, 10_000);
        assert_eq!(step.cache_read_tokens, 2_000);
        assert_eq!(step.input_usd, usd(1_000 * INPUT_RATE));
        assert_eq!(step.cache_read_usd, usd(2_000 * CACHE_READ_RATE));
        assert_eq!(step.cache_write_usd, usd(3_000 * CACHE_WRITE_RATE));
        assert_eq!(step.cache_write_1h_usd, usd(4_000 * CACHE_WRITE_1H_RATE));
        assert_eq!(step.output_usd, usd(500 * OUTPUT_RATE));
        assert_eq!(step.actual_usd, usd(9_999_999));
    }

    #[test]
    fn test_no_cache_price_pays_every_prompt_token_at_the_input_rate() {
        let step = only_step(step().tokens(&[
            ("input", 1_000),
            ("cache_read", 2_000),
            ("cache_write", 3_000),
            ("cache_write_1h", 4_000),
            ("output", 500),
        ]));

        assert_eq!(
            step.no_cache_usd,
            usd(10_000 * INPUT_RATE) + usd(500 * OUTPUT_RATE)
        );
    }

    #[test]
    fn test_actual_price_sums_the_token_prices_without_a_billed_total() {
        let step = only_step(step().tokens(&[("input", 1_000), ("cache_read", 2_000)]));

        assert_eq!(
            step.actual_usd,
            usd(1_000 * INPUT_RATE) + usd(2_000 * CACHE_READ_RATE)
        );
    }

    #[test]
    fn test_counts_of_a_repeated_token_type_add_up() {
        let step = only_step(step().tokens(&[("input", 1_000), ("input", 500), ("reasoning", 7)]));

        assert_eq!(step.prompt_tokens, 1_500);
        assert_eq!(step.input_usd, usd(1_500 * INPUT_RATE));
    }

    #[test]
    fn test_a_negative_token_count_is_summed_like_any_other() {
        let step = only_step(step().tokens(&[("input", 1_000), ("input", -200)]));

        assert_eq!(step.prompt_tokens, 800);
        assert_eq!(step.input_usd, usd(800 * INPUT_RATE));
    }

    #[test]
    fn test_a_step_reading_just_under_half_the_previous_prompt_is_a_prefix_loss() {
        let steps = after_prompt(
            10_000,
            step().tokens(&[("input", 5_001), ("cache_read", 4_999)]),
        );

        assert!(steps[1].prefix_loss_cost_usd.is_some());
    }

    #[test]
    fn test_a_step_reading_half_the_previous_prompt_keeps_its_prefix() {
        let steps = after_prompt(
            10_000,
            step().tokens(&[("input", 5_000), ("cache_read", 5_000)]),
        );

        assert_eq!(steps[1].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_a_step_reading_just_over_half_the_previous_prompt_keeps_its_prefix() {
        let steps = after_prompt(
            10_000,
            step().tokens(&[("input", 4_999), ("cache_read", 5_001)]),
        );

        assert_eq!(steps[1].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_prompts_just_over_the_minimum_can_be_a_prefix_loss() {
        let steps = after_prompt(10_001, step().tokens(&[("input", 10_001)]));

        assert!(steps[1].prefix_loss_cost_usd.is_some());
    }

    #[test]
    fn test_a_previous_prompt_under_the_minimum_is_never_lost() {
        let steps = after_prompt(9_999, step().tokens(&[("input", 20_000)]));

        assert_eq!(steps[1].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_a_prompt_under_the_minimum_is_never_a_prefix_loss() {
        let steps = after_prompt(20_000, step().tokens(&[("input", 9_999)]));

        assert_eq!(steps[1].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_prompts_at_the_minimum_can_be_a_prefix_loss() {
        let steps = after_prompt(10_000, step().tokens(&[("input", 10_000)]));

        assert!(steps[1].prefix_loss_cost_usd.is_some());
    }

    #[test]
    fn test_the_first_step_of_a_group_is_never_a_prefix_loss() {
        let steps = price(&[step().tokens(&[("input", 50_000)]).row]);

        assert_eq!(steps[0].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_a_compaction_step_is_never_a_prefix_loss() {
        let steps = after_prompt(
            50_000,
            step().initiator("compaction").tokens(&[("input", 20_000)]),
        );

        assert_eq!(steps[1].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_a_compaction_step_is_the_previous_prompt_of_the_next_step() {
        let steps = price(&[
            step().tokens(&[("input", 50_000)]).row,
            step()
                .initiator("compaction")
                .tokens(&[("input", 5_000)])
                .row,
            step().tokens(&[("input", 20_000)]).row,
        ]);

        assert_eq!(steps[2].prefix_loss_cost_usd, None);
    }

    #[test]
    fn test_sub_agents_models_and_sessions_form_separate_groups() {
        let big = || step().tokens(&[("input", 50_000)]);
        let steps = price(&[
            big().row,
            big().agent("explore").row,
            big().model("gpt-5").row,
            big().session("other").row,
            big().agent("explore").row,
        ]);

        let losses: Vec<bool> = steps
            .iter()
            .map(|s| s.prefix_loss_cost_usd.is_some())
            .collect();
        assert_eq!(losses, [false, false, false, false, true]);
    }

    #[test]
    fn test_an_empty_or_missing_agent_id_is_the_main_agent() {
        let big = || step().tokens(&[("input", 50_000)]);
        let steps = price(&[big().row, big().agent("").row]);

        assert!(steps[1].prefix_loss_cost_usd.is_some());
    }

    #[test]
    fn test_a_lost_prefix_held_by_1h_cache_writes_is_paid_at_their_rate() {
        // Missed prefix: min(30_000, 40_000) - 1_000 = 29_000.
        let steps = after_prompt(
            30_000,
            step().tokens(&[
                ("cache_read", 1_000),
                ("cache_write", 29_000),
                ("cache_write_1h", 29_000),
                ("input", 10),
            ]),
        );

        assert_eq!(
            steps[1].prefix_loss_cost_usd,
            Some(lost(29_000, CACHE_WRITE_1H_RATE))
        );
    }

    #[test]
    fn test_a_lost_prefix_held_by_cache_writes_is_paid_at_their_rate() {
        let steps = after_prompt(
            30_000,
            step().tokens(&[
                ("cache_read", 1_000),
                ("cache_write", 29_000),
                ("cache_write_1h", 28_999),
            ]),
        );

        assert_eq!(
            steps[1].prefix_loss_cost_usd,
            Some(lost(29_000, CACHE_WRITE_RATE))
        );
    }

    #[test]
    fn test_a_lost_prefix_not_held_by_cache_writes_is_paid_at_the_input_rate() {
        let steps = after_prompt(
            30_000,
            step().tokens(&[
                ("cache_read", 1_000),
                ("cache_write", 28_999),
                ("input", 10_000),
            ]),
        );

        assert_eq!(
            steps[1].prefix_loss_cost_usd,
            Some(lost(29_000, INPUT_RATE))
        );
    }

    #[test]
    fn test_the_missed_prefix_is_at_most_the_smaller_prompt() {
        // Missed prefix: min(30_000, 12_000) - 0 = 12_000.
        let steps = after_prompt(
            30_000,
            step().tokens(&[("input", 12_000), ("cache_read", 0)]),
        );

        assert_eq!(
            steps[1].prefix_loss_cost_usd,
            Some(lost(12_000, INPUT_RATE))
        );
    }

    #[test]
    fn test_unreadable_token_details_are_an_error() {
        let mut row = step().row;
        row.token_details_json = "not json".to_string();

        let error = price_steps(&[row]).unwrap_err();

        assert!(error.contains("token_details_json"), "{error}");
    }

    #[test]
    fn test_a_zero_batch_size_is_an_error() {
        let mut row = step().row;
        row.token_details_json =
            r#"[{"tokenType":"input","tokenCount":1,"costPerBatch":1,"batchSize":0}]"#.to_string();

        assert!(price_steps(&[row]).is_err());
    }

    // Helpers.

    /// Rates in nano AIU per token. Each is a whole number, so prices in the
    /// tests compute exactly as in the code.
    const INPUT_RATE: i64 = 100;
    const CACHE_READ_RATE: i64 = 10;
    const CACHE_WRITE_RATE: i64 = 125;
    const CACHE_WRITE_1H_RATE: i64 = 200;
    const OUTPUT_RATE: i64 = 500;

    struct StepBuilder {
        row: UsageRow,
    }

    fn step() -> StepBuilder {
        StepBuilder {
            row: UsageRow {
                session_id: "session".to_string(),
                agent_id: None,
                model: "claude-sonnet-4.6".to_string(),
                initiator: Some("user".to_string()),
                total_nano_aiu: None,
                token_details_json: "[]".to_string(),
                created_at: String::new(),
            },
        }
    }

    impl StepBuilder {
        fn tokens(mut self, counts: &[(&str, i64)]) -> Self {
            let entries: Vec<String> = counts
                .iter()
                .map(|&(token_type, count)| detail(token_type, count, rate_of(token_type)))
                .collect();
            self.row.token_details_json = format!("[{}]", entries.join(","));
            self
        }

        fn billed(mut self, nano_aiu: i64) -> Self {
            self.row.total_nano_aiu = Some(nano_aiu);
            self
        }

        fn agent(mut self, agent_id: &str) -> Self {
            self.row.agent_id = Some(agent_id.to_string());
            self
        }

        fn model(mut self, model: &str) -> Self {
            self.row.model = model.to_string();
            self
        }

        fn session(mut self, session_id: &str) -> Self {
            self.row.session_id = session_id.to_string();
            self
        }

        fn initiator(mut self, initiator: &str) -> Self {
            self.row.initiator = Some(initiator.to_string());
            self
        }
    }

    fn rate_of(token_type: &str) -> i64 {
        match token_type {
            "input" => INPUT_RATE,
            "cache_read" => CACHE_READ_RATE,
            "cache_write" => CACHE_WRITE_RATE,
            "cache_write_1h" => CACHE_WRITE_1H_RATE,
            "output" => OUTPUT_RATE,
            _ => 1,
        }
    }

    /// A token details entry priced per batch of 1,000 tokens, as Copilot
    /// records them.
    fn detail(token_type: &str, count: i64, rate: i64) -> String {
        format!(
            r#"{{"tokenType":"{token_type}","tokenCount":{count},"costPerBatch":{},"batchSize":1000}}"#,
            rate * 1_000
        )
    }

    fn price(rows: &[UsageRow]) -> Vec<PricedStep> {
        price_steps(rows).unwrap()
    }

    fn only_step(builder: StepBuilder) -> PricedStep {
        price(&[builder.row]).remove(0)
    }

    /// Prices `builder`'s Step after a Step of the same group whose prompt
    /// was `previous_prompt` uncached input tokens.
    fn after_prompt(previous_prompt: i64, builder: StepBuilder) -> Vec<PricedStep> {
        price(&[
            step().tokens(&[("input", previous_prompt)]).row,
            builder.row,
        ])
    }

    fn usd(nano_aiu: i64) -> f64 {
        nano_aiu as f64 / NANO_AIU_PER_USD
    }

    /// The Prefix Loss Cost of `missed_prefix` tokens paid at `paid_rate`.
    fn lost(missed_prefix: i64, paid_rate: i64) -> f64 {
        missed_prefix as f64 * (paid_rate - CACHE_READ_RATE) as f64 / NANO_AIU_PER_USD
    }
}
