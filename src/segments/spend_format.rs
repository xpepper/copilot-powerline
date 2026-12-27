//! Spend helpers shared by the cost segments: a type for each unit (nano AIU,
//! AI Credits and USD), the conversions between them, the text an amount is
//! shown as, and the `alert_above_usd` check.
//!
//! Each type keeps its number private, so a value changes unit only through
//! these conversions.

/// 1 AIC (AI credit) = 1e9 nano AIU.
const NANO_AIU_PER_AIC: f64 = 1e9;
/// List price of one AIC, in USD.
const USD_PER_AIC: f64 = 0.01;

/// A count of nano AIU, the unit Copilot reports usage in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NanoAiu(u64);

impl NanoAiu {
    /// Wraps a raw count of nano AIU.
    pub fn new(count: u64) -> Self {
        Self(count)
    }
}

/// An amount of AI Credits.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Aic(f64);

impl Aic {
    /// Wraps a number that is already in AI Credits.
    pub fn new(credits: f64) -> Self {
        Self(credits)
    }
}

impl std::fmt::Display for Aic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

/// An amount of US dollars at list price.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usd(f64);

impl Usd {
    /// Wraps a number that is already in US dollars.
    pub fn new(dollars: f64) -> Self {
        Self(dollars)
    }
}

/// AI credits for a count of nano AIU.
pub fn nano_to_aic(NanoAiu(nano_aiu): NanoAiu) -> Aic {
    Aic(nano_aiu as f64 / NANO_AIU_PER_AIC)
}

/// USD list price of `aic` AI credits.
pub fn aic_to_usd(Aic(aic): Aic) -> Usd {
    Usd(aic * USD_PER_AIC)
}

/// `usd` as text: `currency_symbol`, then the amount with `decimal_places`
/// decimals, e.g. `$12.30`. An amount above zero that would show only zeros
/// reads as less than the smallest step shown, `<$0.01`, so money that was
/// spent never reads as `$0.00`.
pub fn usd_to_text(Usd(usd): Usd, currency_symbol: &str, decimal_places: usize) -> String {
    let amount = format!("{usd:.decimal_places$}");
    // Judged on the text, which is what is shown: how Rust rounds an exact
    // tie, such as $0.50 with no decimals, differs from `f64::round`.
    if usd > 0.0 && amount == format!("{:.*}", decimal_places, 0.0) {
        let smallest_step = 10f64.powi(-(decimal_places as i32));
        format!("<{currency_symbol}{smallest_step:.decimal_places$}")
    } else {
        format!("{currency_symbol}{amount}")
    }
}

/// Whether `usd` is strictly above `limit`, compared at the precision it is
/// shown with, so the alert never contradicts the number on screen and float
/// noise (0.57 computing to 0.5700000000000001) cannot trip it. No limit set
/// means never.
pub fn exceeds(Usd(usd): Usd, decimal_places: usize, limit: Option<Usd>) -> bool {
    let scale = 10f64.powi(decimal_places as i32);
    let shown_usd = (usd * scale).round() / scale;
    limit.is_some_and(|Usd(limit)| shown_usd > limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nano_to_aic() {
        assert_eq!(nano_to_aic(NanoAiu(0)), Aic(0.0));
        assert_eq!(nano_to_aic(NanoAiu(1_000_000_000)), Aic(1.0));
        assert_eq!(nano_to_aic(NanoAiu(57_000_000_000)), Aic(57.0));
    }

    #[test]
    fn test_aic_to_usd() {
        assert_eq!(aic_to_usd(Aic(0.0)), Usd(0.0));
        assert_eq!(aic_to_usd(Aic(100.0)), Usd(1.0));
    }

    #[test]
    fn test_rate_matches_the_spike_check_rate() {
        // `spend` keeps its own constant; compared as constants because the
        // computed values differ for some amounts.
        assert_eq!(
            NANO_AIU_PER_AIC / USD_PER_AIC,
            crate::spend::NANO_AIU_PER_USD
        );
    }

    #[test]
    fn test_conversion_keeps_float_operation_order() {
        // `exceeds` relies on this: 57 AIC computes to $0.5700000000000001.
        let usd = aic_to_usd(nano_to_aic(NanoAiu(57_000_000_000)));
        assert_eq!(usd, Usd(0.5700000000000001));
    }

    #[test]
    fn test_usd_to_text() {
        assert_eq!(usd_to_text(Usd(12.3), "$", 2), "$12.30");
        assert_eq!(usd_to_text(Usd(15649.0), "$", 0), "$15649");
        assert_eq!(usd_to_text(Usd(12.3), "€", 2), "€12.30");
    }

    #[test]
    fn test_spend_below_the_smallest_step_reads_as_less_than_it() {
        // $0.004 shows as $0.00.
        assert_eq!(usd_to_text(Usd(0.004), "$", 2), "<$0.01");
        assert_eq!(usd_to_text(Usd(0.0004), "$", 3), "<$0.001");
        // With no decimals, $0.40 shows as $0.
        assert_eq!(usd_to_text(Usd(0.4), "$", 0), "<$1");
        assert_eq!(usd_to_text(Usd(0.004), "€", 2), "<€0.01");
    }

    #[test]
    fn test_spend_at_least_the_smallest_step_is_shown() {
        // $0.0099 rounds up to a cent.
        assert_eq!(usd_to_text(Usd(0.0099), "$", 2), "$0.01");
        assert_eq!(usd_to_text(Usd(0.01), "$", 2), "$0.01");
        assert_eq!(usd_to_text(Usd(0.6), "$", 0), "$1");
    }

    #[test]
    fn test_nothing_spent_is_zero() {
        assert_eq!(usd_to_text(Usd(0.0), "$", 2), "$0.00");
        assert_eq!(usd_to_text(Usd(0.0), "$", 0), "$0");
    }

    #[test]
    fn test_what_would_be_shown_decides() {
        // An exact tie rounds to the even digit, so $0.50 shows as $0 and
        // reads as less than $1. $0.005 shows as $0.01, so it does not.
        assert_eq!(usd_to_text(Usd(0.5), "$", 0), "<$1");
        assert_eq!(usd_to_text(Usd(0.005), "$", 2), "$0.01");
    }

    #[test]
    fn test_no_limit_never_exceeds() {
        assert!(!exceeds(Usd(1_000_000.0), 2, None));
    }

    #[test]
    fn test_strictly_above_limit_exceeds() {
        assert!(!exceeds(Usd(5.0), 2, Some(Usd(5.0))));
        assert!(exceeds(Usd(5.01), 2, Some(Usd(5.0))));
    }

    #[test]
    fn test_compares_at_shown_precision() {
        // 57 AIC computes to $0.5700000000000001.
        assert!(!exceeds(aic_to_usd(Aic(57.0)), 2, Some(Usd(0.57))));
        // $5.004 is shown as $5.00.
        assert!(!exceeds(Usd(5.004), 2, Some(Usd(5.0))));
        // With no decimals, $5.40 is shown as $5.
        assert!(!exceeds(Usd(5.4), 0, Some(Usd(5.0))));
    }
}
