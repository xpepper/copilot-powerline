//! UTC calendar dates as Copilot and GitHub write them, without a date crate.

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Midnight UTC of a `YYYY-MM-DD` date, in Unix seconds.
pub fn midnight(date: &str) -> Option<u64> {
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let (year, month, day): (i64, i64, i64) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }

    // Days since 1970-01-01, from Howard Hinnant's `days_from_civil`.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;

    u64::try_from(days * 86_400).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_midnight_rejects_days_the_month_does_not_have() {
        assert_eq!(midnight("2026-02-31"), None);
        assert_eq!(midnight("2026-02-29"), None);
        assert_eq!(midnight("2026-04-31"), None);
        assert_eq!(midnight("2026-00-10"), None);
        assert_eq!(midnight("2026-01-00"), None);
        assert!(midnight("2028-02-29").is_some());
        assert!(midnight("2026-12-31").is_some());
    }

    #[test]
    fn test_midnight_knows_century_leap_years() {
        assert!(midnight("2000-02-29").is_some());
        assert_eq!(midnight("2100-02-29"), None);
    }

    #[test]
    fn test_midnight_rejects_malformed_dates() {
        assert_eq!(midnight("2026-11-01-05"), None);
        assert_eq!(midnight("02026-11-01"), None);
        assert_eq!(midnight("2026-1-01"), None);
    }

    #[test]
    fn test_midnight_of_a_date() {
        assert_eq!(midnight("1970-01-01"), Some(0));
        assert_eq!(midnight("2000-03-01"), Some(951_868_800));
        assert_eq!(midnight("2028-02-29"), Some(1_835_395_200));
        assert_eq!(midnight("2026-13-01"), None);
        assert_eq!(midnight("2026-11-1"), None);
        assert_eq!(midnight("1969-12-31"), None);
    }
}
