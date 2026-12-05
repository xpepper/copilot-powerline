//! Runs the built binary against a throwaway `HOME` with a session event log,
//! and checks that the long-break reminder (`cache_expiry`) follows the cache
//! expiry Copilot reported for the latest main-agent Step. The unit tests in
//! `src/segments/cache_expiry.rs` cover the rendering and the token floor.

mod common;

use common::{PLAIN, Sandbox, Session, assert_shows, session_dir, session_payload};
use serde_json::json;

/// Lists only `cache_expiry` among the Event Log's consumers.
const LISTED: &str = "segments = [\"tokens\", \"cache_expiry\"]\n";

/// A main-agent Step that ended at `end` on a day long past, its cache
/// expiring at `expires` (`HH:MM:SS`), when it says.
fn step(end: &str, expires: Option<&str>) -> String {
    let mut usage = json!({
        "model": "claude-sonnet-5.5",
        "inputTokens": 140_000,
        "cacheReadTokens": 139_000,
        "cacheWriteTokens": 1_000,
        "duration": 10_000,
        "toolTokenCount": 12_829,
        "availableToolCount": 69,
    });
    if let Some(expires) = expires {
        usage["cacheExpiresAt"] = at(expires).into();
    }
    json!({"type": "session.usage_record", "data": {"usage": usage}, "timestamp": at(end)})
        .to_string()
}

/// The same Step, run by a sub-agent.
fn sub_agent_step(end: &str, expires: Option<&str>) -> String {
    step(end, expires).replacen(r#""data":"#, r#""agentId":"sub-1","data":"#, 1)
}

fn at(time: &str) -> String {
    format!("2026-10-18T{time}.000Z")
}

/// A far-future expiry: the cache is still warm when the tests run.
fn far_future() -> String {
    "2999-01-01T00:00:00.000Z".to_string()
}

fn warm_step() -> String {
    step("10:00:00", Some("10:05:00")).replace(&at("10:05:00"), &far_future())
}

/// Refreshes once with `config` and an Event Log holding `lines`, the
/// session's context and token totals large enough for the reminder.
fn refresh(config: &str, lines: &[String]) -> String {
    Session::new(
        config,
        lines,
        json!({"context_window": {
            "current_context_tokens": 140000,
            "displayed_context_limit": 200000,
            "total_input_tokens": 140000,
            "total_output_tokens": 600,
        }}),
    )
    .refresh()
}

#[track_caller]
fn assert_quiet(line: &str) {
    assert_shows(line, "Tokens:");
    assert!(!line.contains("Idle:"), "unexpected reminder in {line:?}");
}

#[test]
fn test_reminds_once_the_reported_cache_expired() {
    let line = refresh(LISTED, &[step("10:00:00", Some("10:05:00"))]);
    assert_shows(&line, "Idle: 0s · cache cold");
}

#[test]
fn test_quiet_while_the_reported_cache_is_warm() {
    assert_quiet(&refresh(LISTED, &[warm_step()]));
}

#[test]
fn test_quiet_without_a_reported_expiry() {
    assert_quiet(&refresh(LISTED, &[step("10:00:00", None)]));
}

#[test]
fn test_the_latest_main_step_decides() {
    let line = refresh(LISTED, &[step("09:00:00", Some("09:05:00")), warm_step()]);
    assert_quiet(&line);
}

#[test]
fn test_a_later_sub_agent_step_changes_nothing() {
    let line = refresh(
        LISTED,
        &[
            step("10:00:00", Some("10:05:00")),
            sub_agent_step("10:01:00", None),
        ],
    );
    assert_shows(&line, "Idle: 0s · cache cold");
    let line = refresh(
        LISTED,
        &[warm_step(), sub_agent_step("10:01:00", Some("10:06:00"))],
    );
    assert_quiet(&line);
}

#[test]
fn test_idle_seconds_in_the_config_has_no_effect() {
    let config = format!("{LISTED}[cache_expiry]\nidle_seconds = 1\n");
    assert_quiet(&refresh(&config, &[warm_step()]));
}

#[test]
fn test_quiet_without_an_event_log() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox);
    let mut payload = session_payload(
        &dir,
        json!({"context_window": {
            "current_context_tokens": 140000,
            "displayed_context_limit": 200000,
            "total_input_tokens": 140000,
        }}),
    );
    payload.as_object_mut().unwrap().remove("transcript_path");
    assert_quiet(&sandbox.refresh(&payload.to_string(), &PLAIN));
}
