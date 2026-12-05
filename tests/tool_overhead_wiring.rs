//! Runs the built binary against a throwaway `HOME` to check that the
//! `tool_overhead` segment finds the session's event log through the
//! payload's `transcript_path`. The unit tests in `src/events.rs` and
//! `src/segments/tool_overhead.rs` cover the rules; this covers what `main`
//! wires up.

mod common;

use common::{PLAIN, Sandbox, append_event, assert_shows};
use std::fs;
use std::path::PathBuf;

/// A main-agent Usage Record line with the given tool definition size.
fn usage_record(tool_tokens: u64) -> String {
    format!(
        r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","initiator":"agent","toolTokenCount":{tool_tokens},"availableToolCount":45}}}},"id":"a1","parentId":"a0","timestamp":"2026-10-18T10:00:00.000Z"}}"#
    )
}

/// Creates the session directory under `~/.copilot/session-state` and
/// returns it. With `tool_tokens`, its event log holds one Usage Record.
fn session_dir(sandbox: &Sandbox, tool_tokens: Option<u64>) -> PathBuf {
    let dir = sandbox.copilot_dir().join("session-state").join("wiring");
    fs::create_dir_all(&dir).unwrap();
    if let Some(tokens) = tool_tokens {
        fs::write(dir.join("events.jsonl"), usage_record(tokens) + "\n").unwrap();
    }
    dir
}

/// A refresh payload, with the session directory when there is one.
fn payload(transcript_path: Option<&PathBuf>) -> String {
    serde_json::json!({
        "session_id": "wiring",
        "transcript_path": transcript_path,
        "context_window": {
            "current_context_tokens": 140000,
            "displayed_context_limit": 200000,
            "current_context_used_percentage": 70
        },
        "ai_used": { "total_nano_aiu": 0 }
    })
    .to_string()
}

const LISTED: &str = "segments = [\"tokens\", \"tool_overhead\"]\n";

#[test]
fn test_shows_the_tool_overhead_from_the_event_log() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox, Some(68_000));

    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert_shows(&line, "Tools: 68k (34%)");
}

#[test]
fn test_is_not_shown_unless_listed() {
    let sandbox = Sandbox::new();
    let dir = session_dir(&sandbox, Some(68_000));

    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_min_tokens_keeps_a_low_count_quiet() {
    let sandbox = Sandbox::new();
    sandbox.write_config(&format!("{LISTED}[tool_overhead]\nmin_tokens = 30000\n"));
    let dir = session_dir(&sandbox, Some(9_000));

    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_hides_quietly_without_a_transcript_path() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);

    let line = sandbox.refresh(&payload(None), &PLAIN);

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_hides_quietly_without_an_event_log() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox, None);

    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Tools:"), "unexpected Tools in {line:?}");
}

#[test]
fn test_the_next_refresh_reads_what_was_appended_to_the_event_log() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox, Some(68_000));

    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert_shows(&line, "Tools: 68k (34%)");
    assert_eq!(
        sandbox.state_files("events_").len(),
        1,
        "the session's summary is kept between Refreshes"
    );

    append_event(&dir, &usage_record(9_000));
    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);
    assert_shows(&line, "Tools: 9.0k (5%)");
}

#[test]
fn test_reads_the_event_log_again_when_it_was_rewritten() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox, Some(68_000));
    sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    // A rewind replaced the log with a shorter one.
    fs::write(
        dir.join("events.jsonl"),
        format!("{}\n", usage_record(9_000)),
    )
    .unwrap();
    let line = sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    assert_shows(&line, "Tools: 9.0k (5%)");
}

#[test]
fn test_no_summary_is_kept_unless_an_event_segment_is_listed() {
    let sandbox = Sandbox::new();
    sandbox.write_config("segments = [\"tokens\"]\n");
    let dir = session_dir(&sandbox, Some(68_000));

    sandbox.refresh(&payload(Some(&dir)), &PLAIN);

    let kept = sandbox.state_files("events_");
    assert!(kept.is_empty(), "unexpected summaries: {kept:?}");
}

#[test]
fn test_reads_the_event_log_without_a_session_id() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let dir = session_dir(&sandbox, Some(68_000));
    let without_id = serde_json::json!({
        "transcript_path": dir,
        "context_window": {
            "current_context_tokens": 140000,
            "displayed_context_limit": 200000,
            "current_context_used_percentage": 70
        },
        "ai_used": { "total_nano_aiu": 0 }
    });

    let line = sandbox.refresh(&without_id.to_string(), &PLAIN);

    assert_shows(&line, "Tools: 68k (34%)");
    let kept = sandbox.state_files("events_");
    assert!(kept.is_empty(), "nothing names the summaries by: {kept:?}");
}
