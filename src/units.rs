//! The units spend comes in (nano AIU, AI Credits and USD), the conversions
//! between them, and the Decimal Places an amount is shown with. A value gets
//! its type where it is read: from the stdin payload, the config, Copilot's
//! database and Event Log, and GitHub. The Cache Cost Report is the
//! exception: it works in bare numbers.
//!
//! Each type keeps its number private, so a value changes unit only through
//! these conversions. In a cache or config file it is the bare number.

use serde::{Deserialize, Deserializer, Serialize};

/// 1 AI Credit = 1e9 nano AIU.
const NANO_AIU_PER_AIC: f64 = 1e9;
/// List price of one AI Credit, in USD.
const USD_PER_AIC: f64 = 0.01;
/// 1 USD = 100 AI Credits = 1e11 nano AIU.
pub const NANO_AIU_PER_USD: f64 = NANO_AIU_PER_AIC / USD_PER_AIC;

/// A count of nano AIU, the unit Copilot reports usage in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NanoAiu(u64);

impl NanoAiu {
    /// Wraps a raw count of nano AIU.
    pub const fn new(count: u64) -> Self {
        Self(count)
    }

    /// What was spent since the count stood at `earlier`, or `None` when it
    /// has gone down.
    pub fn checked_sub(self, earlier: Self) -> Option<Self> {
        self.0.checked_sub(earlier.0).map(Self)
    }

    /// The nano AIU per token, when this much was spent on `tokens` tokens.
    pub fn per_token(self, tokens: u64) -> f64 {
        self.0 as f64 / tokens as f64
    }

    /// Whether this is more than `tokens` tokens cost at `per_token` nano AIU
    /// each.
    pub fn is_more_than(self, per_token: f64, tokens: u64) -> bool {
        self.0 as f64 > per_token * tokens as f64
    }
}

impl std::ops::Add for NanoAiu {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0)
    }
}

impl std::fmt::Display for NanoAiu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

/// An amount of AI Credits.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Aic(f64);

impl Aic {
    /// Wraps a number that is already in AI Credits.
    pub const fn new(credits: f64) -> Self {
        Self(credits)
    }
}

impl std::fmt::Display for Aic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

/// An amount of US dollars at list price.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Usd(f64);

impl Usd {
    /// Wraps a number that is already in US dollars.
    pub const fn new(dollars: f64) -> Self {
        Self(dollars)
    }

    /// This amount rounded to `decimal_places` decimals.
    pub fn rounded(self, decimal_places: DecimalPlaces) -> Self {
        let scale = 10f64.powi(decimal_places.get() as i32);
        Self((self.0 * scale).round() / scale)
    }
}

impl std::fmt::Display for Usd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

/// How many decimals a spend amount is shown with, at most
/// [`DecimalPlaces::MAX`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct DecimalPlaces(usize);

impl DecimalPlaces {
    /// One nano AIU, the unit Copilot reports usage in, is $0.00000000001.
    /// More decimals than this are noise in any spend amount.
    pub const MAX: usize = 11;

    /// `places` decimals, or [`DecimalPlaces::MAX`] when that is fewer.
    pub fn new(places: usize) -> Self {
        Self(places.min(Self::MAX))
    }

    /// The number of decimals.
    pub fn get(self) -> usize {
        self.0
    }
}

impl<'de> Deserialize<'de> for DecimalPlaces {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        usize::deserialize(deserializer).map(Self::new)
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

/// USD list price of a count of nano AIU, by a single division. Going through
/// AI credits rounds some amounts differently.
pub fn nano_to_usd(NanoAiu(nano_aiu): NanoAiu) -> Usd {
    Usd(nano_aiu as f64 / NANO_AIU_PER_USD)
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
    fn test_conversion_keeps_float_operation_order() {
        // `spend_format::exceeds` relies on this: 57 AI Credits compute to
        // $0.5700000000000001.
        let usd = aic_to_usd(nano_to_aic(NanoAiu(57_000_000_000)));
        assert_eq!(usd, Usd(0.5700000000000001));
        assert_eq!(nano_to_usd(NanoAiu(57_000_000_000)), Usd(0.57));
    }

    #[test]
    fn test_decimal_places_stop_at_the_limit() {
        for (asked, kept) in [(0, 0), (2, 2), (11, 11), (12, 11), (usize::MAX, 11)] {
            assert_eq!(DecimalPlaces::new(asked).get(), kept, "{asked} asked");
        }
    }

    #[test]
    fn test_decimal_places_are_read_and_written_as_a_bare_number() {
        let read = |text| serde_json::from_str::<DecimalPlaces>(text).unwrap();

        assert_eq!(read("3").get(), 3);
        assert_eq!(read("65536").get(), 11);
        assert_eq!(serde_json::to_string(&DecimalPlaces::new(3)).unwrap(), "3");
    }

    #[test]
    fn test_each_unit_is_stored_as_its_bare_number() {
        // Cache and config files hold the bare number, with no wrapper.
        assert_eq!(serde_json::to_string(&NanoAiu(42)).unwrap(), "42");
        assert_eq!(serde_json::to_string(&Aic(1.5)).unwrap(), "1.5");
        assert_eq!(serde_json::to_string(&Usd(0.05)).unwrap(), "0.05");
        assert_eq!(serde_json::from_str::<NanoAiu>("42").unwrap(), NanoAiu(42));
        assert_eq!(serde_json::from_str::<Aic>("1.5").unwrap(), Aic(1.5));
        assert_eq!(serde_json::from_str::<Usd>("5").unwrap(), Usd(5.0));
    }
}
