//! Runs the built binary against a throwaway `HOME` to check when the spend
//! spike check runs. The unit tests in `src/spend.rs` cover the rule itself;
//! this covers the switches `main` applies: only for a listed `session_cost`
//! segment with `spike_alert` on.

mod common;

use common::{PLAIN, Sandbox};
use serde_json::json;

#[test]
fn test_a_steep_step_shows_the_spike_warning() {
    let sandbox = Sandbox::new();
    sandbox.write_config(ALERT_ON);

    let (baseline, spike) = replay_steep_step(&sandbox);

    assert_eq!(baseline, "Session: $0.50");
    assert_eq!(spike, "Session: 📈 $0.80");
}

#[test]
fn test_no_spike_warning_while_the_alert_is_off() {
    let sandbox = Sandbox::new();
    sandbox.write_config(ALERT_OFF);

    let (baseline, after_step) = replay_steep_step(&sandbox);

    assert_eq!(baseline, "Session: $0.50");
    assert_eq!(after_step, "Session: $0.80");
}

#[test]
fn test_no_snapshot_while_the_alert_is_off() {
    let sandbox = Sandbox::new();
    sandbox.write_config(ALERT_OFF);

    replay_steep_step(&sandbox);

    assert!(sandbox.state_files("spend_").is_empty());
}

#[test]
fn test_no_snapshot_while_the_segment_is_not_listed() {
    let sandbox = Sandbox::new();
    sandbox.write_config(ALERT_ON_UNLISTED);

    replay_steep_step(&sandbox);

    assert!(sandbox.state_files("spend_").is_empty());
}

// Helpers.

/// Lists `session_cost` with the spike alert on, as it is off by default.
const ALERT_ON: &str =
    "theme = \"plain\"\nsegments = [\"session_cost\"]\n\n[session_cost]\nspike_alert = true\n";

/// Lists `session_cost` with the spike alert left off.
const ALERT_OFF: &str = "theme = \"plain\"\nsegments = [\"session_cost\"]\n";

/// The spike alert on, with `session_cost` not listed.
const ALERT_ON_UNLISTED: &str =
    "theme = \"plain\"\nsegments = [\"tokens\"]\n\n[session_cost]\nspike_alert = true\n";

/// Refreshes twice for one session: $0.50 per 100k tokens, then a step that
/// adds $0.30 for 10k tokens, six times the session's rate so far. Returns
/// the two lines.
fn replay_steep_step(sandbox: &Sandbox) -> (String, String) {
    let baseline = refresh(sandbox, 50 * CENT, 100_000);
    let spike = refresh(sandbox, 80 * CENT, 110_000);
    (baseline, spike)
}

/// $0.01 in nano AIU.
const CENT: u64 = 1_000_000_000;

fn refresh(sandbox: &Sandbox, nano_aiu: u64, total_tokens: u64) -> String {
    let payload = json!({
        "session_id": "wiring",
        "context_window": {
            "current_context_tokens": 1000,
            "displayed_context_limit": 200_000,
            "current_context_used_percentage": 1,
            "total_tokens": total_tokens,
        },
        "ai_used": {"total_nano_aiu": nano_aiu},
    });
    sandbox.refresh(&payload.to_string(), &PLAIN)
}
