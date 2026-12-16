//! UTC clock and calendar dates as Copilot and GitHub write them, without a date crate.

use std::time::{SystemTime, UNIX_EPOCH};

/// Current UTC time, in Unix seconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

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

/// A `YYYY-MM-DDTHH:MM:SS[.fraction]Z` timestamp, in Unix milliseconds.
pub fn timestamp_ms(timestamp: &str) -> Option<u64> {
    let (date, time) = timestamp.strip_suffix('Z')?.split_once('T')?;
    let (clock, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let mut parts = clock.split(':');
    let hours = two_digits(parts.next()?, 23)?;
    let minutes = two_digits(parts.next()?, 59)?;
    let seconds = two_digits(parts.next()?, 59)?;
    if parts.next().is_some() || fraction.is_empty() || !is_digits(fraction) {
        return None;
    }
    // The first three digits of the fraction, padded: `.5` is 500 ms.
    let millis: u64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    Some((midnight(date)? + hours * 3_600 + minutes * 60 + seconds) * 1_000 + millis)
}

/// Unix seconds as a `YYYY-MM-DDTHH:MM:SSZ` timestamp.
pub fn format_timestamp(unix_secs: u64) -> String {
    // Lossless: u64::MAX / 86_400 is far below i64::MAX.
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;

    // Howard Hinnant's `civil_from_days`, the inverse of `midnight`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3_600,
        secs_of_day / 60 % 60,
        secs_of_day % 60
    )
}

/// A two-digit number from 0 to `max`.
fn two_digits(part: &str, max: u64) -> Option<u64> {
    (part.len() == 2 && is_digits(part))
        .then(|| part.parse().ok())
        .flatten()
        .filter(|&value| value <= max)
}

fn is_digits(part: &str) -> bool {
    part.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_now_returns_current_unix_seconds() {
        assert!(now() >= midnight("2026-01-01").unwrap());
    }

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

    #[test]
    fn test_timestamp_in_milliseconds() {
        assert_eq!(timestamp_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(timestamp_ms("1970-01-02T01:02:03.004Z"), Some(90_123_004));
        assert_eq!(timestamp_ms("1970-01-01T23:59:59.5Z"), Some(86_399_500));
        assert_eq!(timestamp_ms("1970-01-01T00:00:00.123456Z"), Some(123));
    }

    #[test]
    fn test_format_timestamp() {
        assert_eq!(format_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_timestamp(90_123), "1970-01-02T01:02:03Z");
        assert_eq!(format_timestamp(951_868_799), "2000-02-29T23:59:59Z");
        assert_eq!(format_timestamp(1_835_395_200), "2028-02-29T00:00:00Z");
        assert_eq!(format_timestamp(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(format_timestamp(1_791_618_639), "2026-10-10T07:50:39Z");
        assert_eq!(format_timestamp(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn test_format_timestamp_past_the_first_century_of_an_era() {
        assert_eq!(format_timestamp(4_107_587_696), "2100-03-01T12:34:56Z");
        assert_eq!(format_timestamp(4_134_026_096), "2101-01-01T12:34:56Z");
        assert_eq!(format_timestamp(7_289_613_296), "2200-12-31T12:34:56Z");
        assert_eq!(format_timestamp(13_574_608_496), "2400-02-29T12:34:56Z");
    }

    #[test]
    fn test_format_timestamp_round_trips_through_timestamp_ms() {
        for secs in [
            0,
            59,
            3_599,
            86_399,
            951_868_800,
            4_102_444_800,
            1_798_761_600,
        ] {
            let text = format_timestamp(secs);
            assert_eq!(timestamp_ms(&text), Some(secs * 1_000), "{text}");
        }
    }

    #[test]
    fn test_timestamp_rejects_other_shapes() {
        for bad in [
            "1970-01-01",
            "1970-01-01T00:00:00",
            "1970-01-01T00:00:00+02:00",
            "1970-01-01T24:00:00Z",
            "1970-01-01T00:60:00Z",
            "1970-01-01T00:00:60Z",
            "1970-01-01T0:00:00Z",
            "1970-01-01T+1:00:00Z",
            "1970-01-01T00:00Z",
            "1970-01-01T00:00:00:00Z",
            "1970-01-01T00:00:00.Z",
            "1970-01-01T00:00:00.1x3Z",
            "1970-13-01T00:00:00Z",
        ] {
            assert_eq!(timestamp_ms(bad), None, "{bad}");
        }
    }
}
