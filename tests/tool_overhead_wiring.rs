//! Runs the built binary against a throwaway `HOME` to check that the
//! `tool_overhead` segment finds the session's event log through the
//! payload's `transcript_path`. The unit tests in `src/events.rs` and
//! `src/segments/tool_overhead.rs` cover the rules; this covers what `main`
//! wires up.

mod common;

use common::{PLAIN, Sandbox, Session, assert_shows};
use serde_json::{Value, json};
use std::fs;

#[test]
fn test_shows_the_tool_overhead_from_the_event_log() {
    let line = session(LISTED, &[usage_record(68_000)]).refresh();

    assert_shows(&line, "Tools: 68k (34%)");
}

#[test]
fn test_is_not_shown_unless_listed() {
    let line = session("", &[usage_record(68_000)]).refresh();

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_min_tokens_keeps_a_low_count_quiet() {
    let config = format!("{LISTED}[tool_overhead]\nmin_tokens = 30000\n");
    let line = session(&config, &[usage_record(9_000)]).refresh();

    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_hides_quietly_without_a_transcript_path() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);

    let line = sandbox.refresh(&context().to_string(), &PLAIN);

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_hides_quietly_without_an_event_log() {
    let line = session(LISTED, &[]).refresh();

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_the_next_refresh_reads_what_was_appended_to_the_event_log() {
    let session = session(LISTED, &[usage_record(68_000)]);

    let line = session.refresh();

    assert_shows(&line, "Tools: 68k (34%)");
    assert_eq!(
        session.sandbox.state_files("events_").len(),
        1,
        "the session's summary is kept between Refreshes"
    );

    let line = session.refresh_after(&[usage_record(9_000)]);
    assert_shows(&line, "Tools: 9.0k (5%)");
}

#[test]
fn test_reads_the_event_log_again_when_it_was_rewritten() {
    let session = session(LISTED, &[usage_record(68_000)]);
    session.refresh();

    // The log was replaced with a shorter one.
    fs::write(
        session.dir.join("events.jsonl"),
        format!("{}\n", usage_record(9_000)),
    )
    .unwrap();
    let line = session.refresh();

    assert_shows(&line, "Tools: 9.0k (5%)");
}

#[test]
fn test_no_summary_is_kept_unless_an_event_segment_is_listed() {
    let session = session("segments = [\"tokens\"]\n", &[usage_record(68_000)]);

    session.refresh();

    let kept = session.sandbox.state_files("events_");
    assert!(kept.is_empty(), "unexpected summaries: {kept:?}");
}

#[test]
fn test_reads_the_event_log_without_a_session_id() {
    let session = session(LISTED, &[usage_record(68_000)]);
    let mut without_id = session.payload();
    without_id.as_object_mut().unwrap().remove("session_id");

    let line = session.sandbox.refresh(&without_id.to_string(), &PLAIN);

    assert_shows(&line, "Tools: 68k (34%)");
    let kept = session.sandbox.state_files("events_");
    assert!(kept.is_empty(), "nothing names the summaries by: {kept:?}");
}

// Helpers.

/// A main-agent Usage Record line with the given tool definition size.
fn usage_record(tool_tokens: u64) -> String {
    format!(
        r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","initiator":"agent","toolTokenCount":{tool_tokens},"availableToolCount":45}}}},"id":"a1","parentId":"a0","timestamp":"2026-10-18T10:00:00.000Z"}}"#
    )
}

/// The payload fields besides the Session's own.
fn context() -> Value {
    json!({
        "context_window": {
            "current_context_tokens": 140000,
            "displayed_context_limit": 200000,
            "current_context_used_percentage": 70
        },
        "ai_used": { "total_nano_aiu": 0 }
    })
}

/// A Session with `config` whose Event Log holds `lines`.
fn session(config: &str, lines: &[String]) -> Session {
    Session::new(config, lines, context())
}

const LISTED: &str = "segments = [\"tokens\", \"tool_overhead\"]\n";
