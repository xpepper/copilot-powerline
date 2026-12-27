//! Spend spike detection: flags a refresh where the session's cost grew much
//! faster per token than its running average, a hint of expensive routing or
//! repeated uncached retries before the bill becomes a surprise.
//!
//! Each refresh is a fresh process, so the previous counters are kept in a
//! small per-session snapshot file.

use crate::units::{NanoAiu, Usd, nano_to_usd};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub nano_aiu: NanoAiu,
    pub total_tokens: u64,
    /// Verdict for the last step, kept while the counters don't move so
    /// timer-driven refreshes don't make the warning flicker.
    pub alert: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpikeRule {
    /// How many times the session's average cost per token a step must reach.
    pub ratio: f64,
    /// Ignore steps cheaper than this, however steep their rate.
    pub min_usd: Usd,
}

/// Decides whether the step from `prev` to the current counters is a spike,
/// returning the snapshot to persist.
pub fn assess(
    prev: Option<Snapshot>,
    nano_aiu: NanoAiu,
    total_tokens: u64,
    rule: SpikeRule,
) -> Snapshot {
    let baseline = |alert| Snapshot {
        nano_aiu,
        total_tokens,
        alert,
    };

    let Some(prev) = prev else {
        return baseline(false);
    };
    if nano_aiu == prev.nano_aiu && total_tokens == prev.total_tokens {
        return prev;
    }
    let (Some(step_nano), Some(step_tokens)) = (
        nano_aiu.checked_sub(prev.nano_aiu),
        total_tokens.checked_sub(prev.total_tokens),
    ) else {
        return baseline(false);
    };
    if prev.total_tokens == 0 {
        return baseline(false);
    }

    if nano_to_usd(step_nano) < rule.min_usd {
        return baseline(false);
    }

    // Compare rates as cross-products to avoid dividing by a zero token step.
    let session_rate = prev.nano_aiu.per_token(prev.total_tokens);
    baseline(step_nano.is_more_than(rule.ratio * session_rate, step_tokens))
}

pub fn snapshot_path(session_id: &str) -> PathBuf {
    crate::state::session_file("spend", session_id)
}

/// Reads the session snapshot at `path`, assesses the current counters and
/// persists the result. Returns whether the session cost should be flagged.
pub fn check_spike(path: &Path, nano_aiu: NanoAiu, total_tokens: u64, rule: SpikeRule) -> bool {
    crate::state::update_snapshot(path, |prev| assess(prev, nano_aiu, total_tokens, rule)).alert
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_first_observation_is_baseline_only() {
        let s = assess(None, cents(50), 100_000, RULE);
        assert_eq!(s, snap(cents(50), 100_000, false));
    }

    #[test]
    fn test_step_at_session_rate_is_not_a_spike() {
        // Baseline $0.50 per 100k tokens; step adds $0.25 per 50k tokens.
        let prev = snap(cents(50), 100_000, false);
        assert!(!assess(Some(prev), cents(75), 150_000, RULE).alert);
    }

    #[test]
    fn test_step_far_above_session_rate_is_a_spike() {
        // Step adds $0.30 for 10k tokens: 6x the baseline rate.
        let prev = snap(cents(50), 100_000, false);
        let s = assess(Some(prev), cents(80), 110_000, RULE);
        assert_eq!(s, snap(cents(80), 110_000, true));
    }

    #[test]
    fn test_cheap_steep_step_is_ignored() {
        // 6x the rate, but only $0.03 spent.
        let prev = snap(cents(50), 100_000, false);
        assert!(!assess(Some(prev), cents(53), 101_000, RULE).alert);
    }

    #[test]
    fn test_spend_without_new_tokens_is_a_spike() {
        let prev = snap(cents(50), 100_000, false);
        assert!(assess(Some(prev), cents(60), 100_000, RULE).alert);
    }

    #[test]
    fn test_unchanged_counters_keep_previous_verdict() {
        let prev = snap(cents(80), 110_000, true);
        assert_eq!(assess(Some(prev), cents(80), 110_000, RULE), prev);
    }

    #[test]
    fn test_counters_going_down_rebaseline() {
        // Either counter going down ends the old baseline.
        let prev = snap(cents(80), 100_000, true);
        for (label, nano_aiu, total_tokens) in [
            ("both drop", cents(5), 2_000),
            ("tokens drop", cents(90), 90_000),
            ("spend drops", cents(50), 110_000),
        ] {
            let s = assess(Some(prev), nano_aiu, total_tokens, RULE);
            assert_eq!(s, snap(nano_aiu, total_tokens, false), "{label}");
        }
    }

    #[test]
    fn test_step_up_to_the_ratio_is_not_a_spike() {
        // 1.5x the session's cost per token, then exactly 2x: the rule wants
        // more than `ratio` times the rate so far.
        let prev = snap(cents(40), 100_000, false);
        assert!(!assess(Some(prev), cents(100), 200_000, RULE).alert);
        assert!(!assess(Some(prev), cents(120), 200_000, RULE).alert);
    }

    #[test]
    fn test_step_costing_the_minimum_is_assessed() {
        // 10x the rate for exactly `min_usd`: only a cheaper step is ignored.
        let prev = snap(cents(50), 100_000, false);
        let s = assess(Some(prev), cents(55), 101_000, RULE);
        assert_eq!(s, snap(cents(55), 101_000, true));
    }

    #[test]
    fn test_no_baseline_without_prior_tokens() {
        let prev = snap(cents(0), 0, false);
        assert!(!assess(Some(prev), cents(90), 1_000, RULE).alert);
    }

    #[test]
    fn test_check_spike_persists_between_calls() {
        let path = std::env::temp_dir().join(format!(
            "copilot-powerline-spend-{}-{}.json",
            std::process::id(),
            crate::utc::now()
        ));

        assert!(!check_spike(&path, cents(50), 100_000, RULE));
        assert!(check_spike(&path, cents(80), 110_000, RULE));
        // Timer refresh, nothing new: the warning stays up.
        assert!(check_spike(&path, cents(80), 110_000, RULE));
        // A normal step clears it.
        assert!(!check_spike(&path, cents(90), 140_000, RULE));

        let _ = std::fs::remove_file(&path);
    }

    // Helpers.

    const RULE: SpikeRule = SpikeRule {
        ratio: 2.0,
        min_usd: Usd::new(0.05),
    };

    /// The nano AIU that `n` US cents buy.
    fn cents(n: u64) -> NanoAiu {
        NanoAiu::new(n * 1_000_000_000)
    }

    fn snap(nano_aiu: NanoAiu, total_tokens: u64, alert: bool) -> Snapshot {
        Snapshot {
            nano_aiu,
            total_tokens,
            alert,
        }
    }
}
