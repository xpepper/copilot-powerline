//! Runs the built binary against a throwaway `HOME` with a session event log,
//! and checks what the `flash` segment shows for it. The unit tests in
//! `src/flash.rs` cover the window and the ranking of several events.

mod common;

use common::{PLAIN, Sandbox, append_event, assert_shows};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

/// Lists the segment, with a window wide enough for the fixed timestamps.
const LISTED: &str = "segments = [\"tokens\", \"flash\"]\n[flash]\nvisible_seconds = 4000000000\n";

const SONNET: &str = "claude-sonnet-5.5";
const GEMINI: &str = "gemini-4-neon";

/// A Step on the fixed day the examples happen on. `start` and `end` are
/// `HH:MM:SS`.
#[derive(Clone, Copy)]
struct Step {
    model: &'static str,
    start: &'static str,
    end: &'static str,
    read: u64,
    write: u64,
    /// Input tokens neither read from nor written to the cache.
    fresh: u64,
    expires: Option<&'static str>,
    tool_tokens: Option<u64>,
}

/// The previous step of the examples: ended at 10:00, cache warm until 10:05.
const PREVIOUS: Step = Step {
    model: SONNET,
    start: "09:59:50",
    end: "10:00:00",
    read: 157_000,
    write: 1_000,
    fresh: 0,
    expires: Some("10:05:00"),
    tool_tokens: Some(12_829),
};

/// A step one minute after `PREVIOUS`, with the cache still warm.
const NEXT: Step = Step {
    start: "10:01:00",
    end: "10:01:10",
    read: 100_000,
    write: 32_000,
    expires: Some("10:06:10"),
    ..PREVIOUS
};

fn millis_between(start: &str, end: &str) -> u64 {
    let seconds = |time: &str| {
        time.split(':')
            .fold(0, |total, part| total * 60 + part.parse::<u64>().unwrap())
    };
    (seconds(end) - seconds(start)) * 1000
}

fn at(time: &str) -> String {
    format!("2026-10-18T{time}.000Z")
}

impl Step {
    /// The Usage Record line, priced at GitHub's rates for the model.
    fn line(&self) -> String {
        let (input_rate, write_rate) = match self.model {
            GEMINI => (300_000_000_000_u64, 0_u64),
            _ => (200_000_000_000, 250_000_000_000),
        };
        let detail = |kind: &str, count: u64, rate: u64| json!({"tokenType": kind, "tokenCount": count, "costPerBatch": rate, "batchSize": 1_000_000});
        let mut usage = json!({
            "model": self.model,
            "inputTokens": self.read + self.write + self.fresh,
            "cacheReadTokens": self.read,
            "cacheWriteTokens": self.write,
            "duration": millis_between(self.start, self.end),
            "availableToolCount": if self.tool_tokens.is_some() { 69 } else { 0 },
            "copilotUsage": {"tokenDetails": [
                detail("input", self.fresh, input_rate),
                detail("cache_read", self.read, 10_000_000_000),
                detail("cache_write", self.write, write_rate),
                detail("output", 600, 1_000_000_000_000),
            ]},
        });
        if let Some(tool_tokens) = self.tool_tokens {
            usage["toolTokenCount"] = tool_tokens.into();
        }
        if let Some(expires) = self.expires {
            usage["cacheExpiresAt"] = at(expires).into();
        }
        event("session.usage_record", json!({ "usage": usage }), self.end)
    }

    fn sub_agent_line(&self) -> String {
        self.line()
            .replacen(r#","data":"#, r#","agentId":"sub-1","data":"#, 1)
    }
}

/// An event line, with `type` first as Copilot writes it.
fn event(kind: &str, data: Value, time: &str) -> String {
    format!(
        r#"{{"type":"{kind}","data":{data},"timestamp":"{}"}}"#,
        at(time)
    )
}

fn compaction(success: bool, time: &str) -> String {
    event(
        "session.compaction_complete",
        json!({"success": success, "preCompactionTokens": 164_036, "postCompactionTokens": 50_983}),
        time,
    )
}

/// A session with an Event Log, to add to between Refreshes.
struct Session {
    sandbox: Sandbox,
    dir: PathBuf,
}

impl Session {
    /// A session whose Event Log starts with `lines`.
    fn new(config: &str, lines: &[String]) -> Self {
        let sandbox = Sandbox::new();
        sandbox.write_config(config);
        let dir: PathBuf = sandbox.copilot_dir().join("session-state").join("wiring");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"), lines.join("\n") + "\n").unwrap();
        Self { sandbox, dir }
    }

    fn refresh(&self) -> String {
        let payload = json!({
            "session_id": "wiring",
            "transcript_path": self.dir,
            "context_window": {"current_context_tokens": 140000, "displayed_context_limit": 200000},
        });
        self.sandbox.refresh(&payload.to_string(), &PLAIN)
    }

    /// Refreshes once more, after `lines` were appended to the Event Log.
    fn refresh_after(&self, lines: &[String]) -> String {
        for line in lines {
            append_event(&self.dir, line);
        }
        self.refresh()
    }
}

/// Refreshes once with `config` and an event log holding `lines`.
fn refresh(config: &str, lines: &[String]) -> String {
    Session::new(config, lines).refresh()
}

#[track_caller]
fn assert_flashes(lines: &[String], text: &str) {
    assert_shows(&refresh(LISTED, lines), text);
}

#[track_caller]
fn assert_quiet(config: &str, lines: &[String]) {
    let line = refresh(config, lines);
    assert_shows(&line, "Tokens:");
    assert!(!line.contains("Flash:"), "unexpected Flash in {line:?}");
}

/// A step one minute after `PREVIOUS`'s cache expired, at 10:08.
const AFTER_EXPIRY: Step = Step {
    start: "10:08:00",
    end: "10:08:10",
    read: 0,
    write: 159_295,
    fresh: 3,
    ..NEXT
};

#[test]
fn test_prompt_after_the_cache_expired() {
    assert_flashes(
        &[PREVIOUS.line(), AFTER_EXPIRY.line()],
        "Flash: wrote 159k · $0.40 · idle 8m",
    );
}

#[test]
fn test_the_next_refresh_reads_what_was_appended() {
    let session = Session::new(LISTED, &[PREVIOUS.line()]);
    let first = session.refresh();
    assert!(!first.contains("Flash:"), "unexpected Flash in {first:?}");

    let next = session.refresh_after(&[AFTER_EXPIRY.line()]);
    assert_shows(&next, "Flash: wrote 159k · $0.40 · idle 8m");
}

#[test]
fn test_the_cause_survives_output_spread_over_several_refreshes() {
    let session = Session::new(LISTED, &[PREVIOUS.line()]);
    let first = session.refresh();
    assert!(!first.contains("Flash:"), "unexpected Flash in {first:?}");
    // More than one Refresh reads in all, but less on each.
    let _ = session.refresh_after(&[tool_output(3 << 20, "10:00:30")]);
    let _ = session.refresh_after(&[tool_output(3 << 20, "10:01:30")]);

    let next = session.refresh_after(&[AFTER_EXPIRY.line()]);
    assert_shows(&next, "Flash: wrote 159k · $0.40 · idle 8m");
}

#[test]
fn test_a_step_in_a_skipped_part_of_the_log_leaves_no_false_cause() {
    // The cache was warm again from 10:07, so a cause read from `PREVIOUS`
    // (idle 8m) would be false.
    let warm = Step {
        start: "10:06:50",
        end: "10:07:00",
        expires: Some("10:12:00"),
        ..NEXT
    };
    let session = Session::new(LISTED, &[PREVIOUS.line()]);
    let _ = session.refresh();

    let next = session.refresh_after(&[
        warm.line(),
        tool_output(5 << 20, "10:07:30"),
        AFTER_EXPIRY.line(),
    ]);
    assert_shows(&next, "Tokens:");
    assert!(!next.contains("Flash:"), "unexpected Flash in {next:?}");
}

/// A tool's output of `len` bytes, logged at `time`.
fn tool_output(len: usize, time: &str) -> String {
    event(
        "tool.execution_complete",
        json!({"result": "x".repeat(len)}),
        time,
    )
}

#[test]
fn test_events_older_than_the_flash_window_are_not_saved() {
    // The default window is 90 s, and the examples happen on a day long past.
    let config = "segments = [\"tokens\", \"flash\"]\n";
    let session = Session::new(config, &[PREVIOUS.line(), AFTER_EXPIRY.line()]);
    let _ = session.refresh();

    let summaries = session.sandbox.state_files("events_");
    let [summary] = summaries.as_slice() else {
        panic!("the session's summary was not saved")
    };
    let saved = fs::read_to_string(summary).unwrap();
    assert!(
        saved.contains(r#""events":[]"#),
        "old events kept in {saved:?}"
    );
    assert!(
        saved.contains(r#""previous":{"#),
        "no Step to compare with in {saved:?}"
    );
}

#[test]
fn test_slow_tool_inside_a_turn_outlives_the_cache() {
    let after_tool = Step {
        start: "10:10:00",
        end: "10:10:10",
        read: 0,
        write: 159_295,
        fresh: 3,
        ..NEXT
    };
    assert_flashes(
        &[PREVIOUS.line(), after_tool.line()],
        "Flash: wrote 159k · $0.40 · idle 10m",
    );
}

#[test]
fn test_model_switch() {
    let switched = Step {
        model: "gpt-6.2-sol",
        read: 0,
        write: 88_000,
        ..NEXT
    };
    assert_flashes(
        &[PREVIOUS.line(), switched.line()],
        "Flash: wrote 88k · $0.22 · model switch",
    );
}

#[test]
fn test_tool_definitions_changed() {
    let changed = Step {
        read: 120_000,
        write: 45_000,
        tool_tokens: Some(18_111),
        ..NEXT
    };
    assert_flashes(
        &[PREVIOUS.line(), changed.line()],
        "Flash: wrote 45k · $0.11 · tools changed",
    );
}

#[test]
fn test_no_known_cause() {
    let line = refresh(LISTED, &[PREVIOUS.line(), NEXT.line()]);
    assert!(
        line.ends_with("Flash: wrote 32k · $0.08"),
        "unexpected cause in {line:?}"
    );
}

#[test]
fn test_gemini_rereads_without_writing_and_never_says_idle() {
    let first = Step {
        model: GEMINI,
        expires: None,
        write: 0,
        ..PREVIOUS
    };
    let late = Step {
        start: "10:08:00",
        end: "10:08:10",
        read: 50_000,
        fresh: 90_000,
        ..first
    };
    let line = refresh(LISTED, &[first.line(), late.line()]);
    assert!(
        line.ends_with("Flash: re-read 90k · $0.27"),
        "unexpected cause in {line:?}"
    );
}

#[test]
fn test_successful_compaction() {
    assert_flashes(
        &[PREVIOUS.line(), compaction(true, "10:00:30")],
        "Flash: compacted 164k → 51k",
    );
}

#[test]
fn test_step_after_a_compaction() {
    let compacted = Step {
        read: 0,
        write: 52_000,
        ..NEXT
    };
    assert_flashes(
        &[
            PREVIOUS.line(),
            compaction(true, "10:00:30"),
            compacted.line(),
        ],
        "Flash: wrote 52k · $0.13 · compaction",
    );
}

#[test]
fn test_step_after_a_compaction_needs_no_previous_step() {
    let compacted = Step {
        read: 0,
        write: 52_000,
        ..NEXT
    };
    assert_flashes(
        &[compaction(true, "10:00:30"), compacted.line()],
        "Flash: wrote 52k · $0.13 · compaction",
    );
}

#[test]
fn test_threshold_is_20k_uncached_tokens() {
    let below = Step {
        write: 19_999,
        ..NEXT
    };
    assert_quiet(LISTED, &[PREVIOUS.line(), below.line()]);
    let at_it = Step {
        write: 20_000,
        ..NEXT
    };
    assert_flashes(&[PREVIOUS.line(), at_it.line()], "Flash: wrote 20k");
}

#[test]
fn test_min_tokens_is_configurable() {
    let config = format!("{LISTED}min_tokens = 40000\n");
    assert_quiet(&config, &[PREVIOUS.line(), NEXT.line()]);
}

#[test]
fn test_first_step_of_a_session_is_quiet() {
    assert_quiet(LISTED, &[NEXT.line()]);
}

#[test]
fn test_sub_agent_step_is_neither_shown_nor_a_previous_step() {
    let huge = Step {
        write: 90_000,
        ..NEXT
    };
    assert_quiet(LISTED, &[PREVIOUS.line(), huge.sub_agent_line()]);
    assert_quiet(LISTED, &[PREVIOUS.sub_agent_line(), huge.line()]);
}

#[test]
fn test_side_call_without_tools_is_neither_shown_nor_a_previous_step() {
    let side = Step {
        model: "gpt-6-luna",
        start: "10:00:20",
        end: "10:00:25",
        read: 0,
        write: 30_000,
        tool_tokens: None,
        ..NEXT
    };
    assert_quiet(LISTED, &[PREVIOUS.line(), side.line()]);
    let line = refresh(LISTED, &[PREVIOUS.line(), side.line(), NEXT.line()]);
    assert!(
        line.ends_with("Flash: wrote 32k · $0.08"),
        "unexpected cause in {line:?}"
    );
}

#[test]
fn test_failed_compaction_is_quiet() {
    assert_quiet(LISTED, &[PREVIOUS.line(), compaction(false, "10:00:30")]);
}

#[test]
fn test_old_event_is_quiet_with_the_default_window() {
    assert_quiet(
        "segments = [\"tokens\", \"flash\"]\n",
        &[PREVIOUS.line(), NEXT.line()],
    );
}

#[test]
fn test_malformed_line_is_skipped() {
    let torn = r#"{"type":"session.usage_record","data":{"usage""#.to_string();
    assert_flashes(&[PREVIOUS.line(), torn, NEXT.line()], "Flash: wrote 32k");
}

#[test]
fn test_finds_the_previous_step_behind_large_tool_output() {
    let output = event(
        "tool.execution_complete",
        json!({"result": "x".repeat(3 << 20)}),
        "10:00:30",
    );
    assert_flashes(
        &[PREVIOUS.line(), output, NEXT.line()],
        "Flash: wrote 32k · $0.08",
    );
}

#[test]
fn test_hides_quietly_without_an_event_log() {
    let sandbox = Sandbox::new();
    sandbox.write_config(LISTED);
    let line = sandbox.refresh(r#"{"transcript_path":"/nonexistent"}"#, &PLAIN);
    assert!(!line.contains("Flash:"), "unexpected Flash in {line:?}");
}

#[test]
fn test_is_not_shown_unless_listed() {
    assert_quiet("", &[PREVIOUS.line(), NEXT.line()]);
}
