//! The column formatting that the Cache Cost Report's sections share: how
//! they print a Session's repository and summary, cut text to a width, and
//! group digits by three.

use crate::db::SessionRow;

/// The Session `session_id`, followed by its repository in parentheses and
/// its summary, from its `sessions` row `row`.
pub fn describe(session_id: &str, row: Option<&SessionRow>) -> String {
    format!("{session_id} ({}): {}", repo(row), summary(row))
}

/// The `Repo` column: the Session's `repository`, else the last part of its
/// `cwd`, else `unknown`.
pub fn repo(row: Option<&SessionRow>) -> &str {
    row.and_then(|row| {
        row.repository
            .as_deref()
            .filter(|repository| !repository.is_empty())
            .or_else(|| {
                row.cwd
                    .as_deref()
                    .filter(|cwd| !cwd.is_empty())
                    .map(last_part)
            })
    })
    .unwrap_or("unknown")
}

/// The last part of `path`, without its trailing slashes.
fn last_part(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map_or(trimmed, |(_, last)| last)
}

/// The `Summary` column: the Session's summary on one line, without the
/// whitespace at either end, cut to 50 characters.
pub fn summary(row: Option<&SessionRow>) -> String {
    row.and_then(|row| row.summary.as_deref())
        .unwrap_or("")
        .replace('\n', " ")
        .trim()
        .chars()
        .take(50)
        .collect()
}

/// `text` cut to its first `width` characters.
pub fn cut(text: &str, width: usize) -> &str {
    match text.char_indices().nth(width) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

/// The whole number `count` with a comma between each group of three
/// digits, and its sign before them.
pub fn thousands(count: impl std::fmt::Display) -> String {
    let text = count.to_string();
    let (sign, digits) = text.split_at(usize::from(text.starts_with('-')));
    let mut grouped = String::with_capacity(text.len() + digits.len() / 3);
    grouped.push_str(sign);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_thousands_groups_digits_by_three() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(12_345), "12,345");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn test_thousands_keeps_the_sign_of_a_negative_number_before_its_digits() {
        assert_eq!(thousands(-1), "-1");
        assert_eq!(thousands(-123), "-123");
        assert_eq!(thousands(-1_234), "-1,234");
        assert_eq!(thousands(-123_456), "-123,456");
    }
}
