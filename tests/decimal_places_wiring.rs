//! Runs the built binary with a `decimal_places` larger than any amount needs,
//! which the config accepts and the status line must still render. The unit
//! tests cover the limit itself; this covers the path from the config file to
//! the screen.

mod common;

use common::{PLAIN, SESSION, SESSION_SPEND, Sandbox, payload};

#[test]
fn test_too_many_decimal_places_show_as_many_as_the_limit() {
    // 65536 is more than Rust can format.
    for (segment, expected) in [
        ("session_cost", "Session: $50.00000000000"),
        ("month_cost", "Month: $50.00000000000"),
    ] {
        assert_eq!(line_for(segment, "decimal_places = 65536"), expected);
    }
}

#[test]
fn test_the_spend_alert_stays_right_with_too_many_decimal_places() {
    // Without the limit, scaling $50.00 by 10^308 overflows to infinity, and
    // 10^309 is itself infinite.
    for (settings, expected) in [
        (
            "decimal_places = 308\nalert_above_usd = 100.0",
            "Session: $50.00000000000",
        ),
        (
            "decimal_places = 309\nalert_above_usd = 10.0",
            "Session: 💸 $50.00000000000",
        ),
    ] {
        assert_eq!(line_for("session_cost", settings), expected, "{settings}");
    }
}

// Helpers.

/// One refresh showing only `segment`, with `settings` in its config section
/// and a $50.00 session spend.
fn line_for(segment: &str, settings: &str) -> String {
    let sandbox = Sandbox::new();
    sandbox.write_config(&format!(
        "segments = [\"{segment}\"]\n\n[{segment}]\n{settings}\n"
    ));
    sandbox.refresh(&payload(SESSION, SESSION_SPEND), &PLAIN)
}
