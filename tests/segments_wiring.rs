//! Runs the built binary against a throwaway `HOME` to check that a segment
//! listed in the config reaches the status line. The unit tests in
//! `src/segments/` cover how each segment renders; this covers the dispatch
//! in `main`, where a segment left out of the `match` never renders. Each
//! remaining segment has its own `*_wiring.rs` file.

mod common;

use common::{PLAIN, Sandbox, assert_shows};

#[test]
fn test_each_payload_segment_renders_when_listed() {
    let cases = [
        ("tokens", "Tokens: 🔥 150k/200k (75%)"),
        ("session_cost", "Session: $50.00"),
        ("reasoning", "Think: 3.2k"),
        ("total_tokens", "Total: 62k"),
        ("model", "Model: Claude Sonnet 4.5"),
    ];

    for (segment, expected) in cases {
        let line = line_for(segment);
        assert_shows(&line, expected);
    }
}

// Helpers.

/// One refresh with `segments = [segment]` and a payload in which every
/// field a segment reads is set to a value it renders.
fn line_for(segment: &str) -> String {
    let sandbox = Sandbox::new();
    sandbox.write_config(&format!("theme = \"plain\"\nsegments = [\"{segment}\"]\n"));
    sandbox.refresh(PAYLOAD, &PLAIN)
}

const PAYLOAD: &str = r#"{"session_id":"wiring","context_window":{"current_context_tokens":150000,"displayed_context_limit":200000,"current_context_used_percentage":75,"total_reasoning_tokens":3200,"total_tokens":62000},"ai_used":{"total_nano_aiu":5000000000000},"model":{"id":"claude-sonnet-4.5","display_name":"Claude Sonnet 4.5"}}"#;
