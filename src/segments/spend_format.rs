//! Spend helpers shared by the cost segments: the text an amount is shown as,
//! and the `alert_above_usd` check.

use crate::units::{DecimalPlaces, Usd};

/// `usd` as text: `currency_symbol`, then the amount with `decimal_places`
/// decimals, e.g. `$12.30`. An amount above zero that would show only zeros
/// reads as less than the smallest step shown, `<$0.01`, so money that was
/// spent never reads as `$0.00`.
pub fn usd_to_text(usd: Usd, currency_symbol: &str, decimal_places: DecimalPlaces) -> String {
    let decimal_places = decimal_places.get();
    let amount = format!("{usd:.decimal_places$}");
    // Judged on the text, which is what is shown: how Rust rounds an exact
    // tie, such as $0.50 with no decimals, differs from `f64::round`.
    if usd > Usd::new(0.0) && amount == format!("{:.*}", decimal_places, 0.0) {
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
pub fn exceeds(usd: Usd, decimal_places: DecimalPlaces, limit: Option<Usd>) -> bool {
    let shown_usd = usd.rounded(decimal_places);
    limit.is_some_and(|limit| shown_usd > limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{Aic, aic_to_usd};

    #[test]
    fn test_usd_to_text() {
        assert_eq!(usd_to_text(Usd::new(12.3), "$", places(2)), "$12.30");
        assert_eq!(usd_to_text(Usd::new(15649.0), "$", places(0)), "$15649");
        assert_eq!(usd_to_text(Usd::new(12.3), "€", places(2)), "€12.30");
    }

    #[test]
    fn test_spend_below_the_smallest_step_reads_as_less_than_it() {
        // $0.004 shows as $0.00.
        assert_eq!(usd_to_text(Usd::new(0.004), "$", places(2)), "<$0.01");
        assert_eq!(usd_to_text(Usd::new(0.0004), "$", places(3)), "<$0.001");
        // With no decimals, $0.40 shows as $0.
        assert_eq!(usd_to_text(Usd::new(0.4), "$", places(0)), "<$1");
        assert_eq!(usd_to_text(Usd::new(0.004), "€", places(2)), "<€0.01");
    }

    #[test]
    fn test_spend_at_least_the_smallest_step_is_shown() {
        // $0.0099 rounds up to a cent.
        assert_eq!(usd_to_text(Usd::new(0.0099), "$", places(2)), "$0.01");
        assert_eq!(usd_to_text(Usd::new(0.01), "$", places(2)), "$0.01");
        assert_eq!(usd_to_text(Usd::new(0.6), "$", places(0)), "$1");
    }

    #[test]
    fn test_nothing_spent_is_zero() {
        assert_eq!(usd_to_text(Usd::new(0.0), "$", places(2)), "$0.00");
        assert_eq!(usd_to_text(Usd::new(0.0), "$", places(0)), "$0");
    }

    #[test]
    fn test_what_would_be_shown_decides() {
        // An exact tie rounds to the even digit, so $0.50 shows as $0 and
        // reads as less than $1. $0.005 shows as $0.01, so it does not.
        assert_eq!(usd_to_text(Usd::new(0.5), "$", places(0)), "<$1");
        assert_eq!(usd_to_text(Usd::new(0.005), "$", places(2)), "$0.01");
    }

    #[test]
    fn test_no_limit_never_exceeds() {
        assert!(!exceeds(Usd::new(1_000_000.0), places(2), None));
    }

    #[test]
    fn test_strictly_above_limit_exceeds() {
        assert!(!exceeds(Usd::new(5.0), places(2), Some(Usd::new(5.0))));
        assert!(exceeds(Usd::new(5.01), places(2), Some(Usd::new(5.0))));
    }

    #[test]
    fn test_compares_at_shown_precision() {
        // 57 AIC computes to $0.5700000000000001.
        assert!(!exceeds(
            aic_to_usd(Aic::new(57.0)),
            places(2),
            Some(Usd::new(0.57))
        ));
        // $5.004 is shown as $5.00.
        assert!(!exceeds(Usd::new(5.004), places(2), Some(Usd::new(5.0))));
        // With no decimals, $5.40 is shown as $5.
        assert!(!exceeds(Usd::new(5.4), places(0), Some(Usd::new(5.0))));
    }

    // Helpers.

    fn places(count: usize) -> DecimalPlaces {
        DecimalPlaces::new(count)
    }
}
