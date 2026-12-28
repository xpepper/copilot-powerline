//! Runs `copilot-powerline bridge` with a stand-in `claude-powerline` that
//! records what the bridge hands it.
#![cfg(unix)]

mod common;

use common::{LONG_AGO, NOW, Sandbox, insert_step};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[test]
fn hands_the_payload_over_in_claude_codes_shape() {
    let bridge = Bridge::new();

    let shown = bridge.refresh(&copilot_payload(), &[]);

    assert_eq!(shown, "PANEL");
    let payload = bridge.received_payload();
    // Copilot's own `current_usage` holds Session totals, so the Context
    // Window replaces it.
    assert_eq!(
        payload["context_window"]["current_usage"],
        json!({
            "input_tokens": 89_000,
            "output_tokens": 0,
            "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": 0,
        })
    );
    assert_eq!(payload["context_window"]["context_window_size"], 400_000);
    assert_eq!(payload["context_window"]["used_percentage"], 22.0);
    // $2.20, next to the cost fields Copilot already sends.
    assert_eq!(payload["cost"]["total_cost_usd"], 2.2);
    assert_eq!(payload["cost"]["total_lines_added"], 120);
    assert_eq!(payload["model"]["display_name"], "GPT 6.2");
    assert_eq!(payload["version"], "1.0.129");
    // It names a directory, which claude-powerline would read as a file.
    assert_eq!(payload.get("transcript_path"), None);
    assert_eq!(bridge.received("cache_rate"), "88%");
}

#[test]
fn leaves_out_what_the_payload_does_not_say() {
    let bridge = Bridge::new();

    for payload in ["", "not json", "[]", "{}", r#"{"model":null,"cost":null}"#] {
        assert_eq!(bridge.refresh(payload, &[]), "PANEL", "{payload}");

        let received = bridge.received_payload();
        assert_eq!(
            received["context_window"].get("current_usage"),
            None,
            "{payload}"
        );
        assert_eq!(received["model"]["display_name"], "Copilot", "{payload}");
        assert_eq!(received["cost"]["total_cost_usd"], 0.0, "{payload}");
        assert_eq!(bridge.received("cache_rate"), "unset", "{payload}");
    }
}

#[test]
fn exports_the_spend_of_every_session_since_last_month() {
    let bridge = Bridge::new();
    let conn = bridge.sandbox.create_default_db();
    insert_step(&conn, "current", 150_000_000_000, NOW);
    insert_step(&conn, "other", 70_000_000_000, NOW);
    insert_step(&conn, "other", 900_000_000_000, LONG_AGO);

    bridge.refresh(&copilot_payload(), &[]);

    assert_exported_cost(&bridge, 2.2);
    let usage = bridge.received_usage();
    // Each Step sent 1,000 input tokens, 700 of them read from the Prompt
    // Cache and 200 written to it, and got 50 back. Claude counts them apart.
    for (field, expected) in [
        ("input_tokens", 200),
        ("cache_read_input_tokens", 1_400),
        ("cache_creation_input_tokens", 400),
        ("output_tokens", 100),
    ] {
        let sum: u64 = usage
            .iter()
            .map(|u| u["message"]["usage"][field].as_u64().unwrap())
            .sum();
        assert_eq!(sum, expected, "{field}");
    }
}

#[test]
fn exports_steps_by_quarter_hour_newest_first() {
    let bridge = Bridge::new();
    let conn = bridge.sandbox.create_default_db();
    let today = |time: &str| format!("{} {time}", today_utc(&conn));
    insert_step(&conn, "a", 100_000_000_000, &today("00:00:00"));
    insert_step(&conn, "b", 200_000_000_000, &today("00:14:59"));
    insert_step(&conn, "a", 400_000_000_000, &today("00:15:00"));

    bridge.refresh(&copilot_payload(), &[]);

    let day = today_utc(&conn);
    let exported: Vec<_> = bridge
        .received_usage()
        .iter()
        .map(|u| (u["timestamp"].clone(), u["costUSD"].clone()))
        .collect();
    assert_eq!(
        exported,
        [
            (json!(format!("{day}T00:15:00Z")), json!(4.0)),
            (json!(format!("{day}T00:00:00Z")), json!(3.0)),
        ]
    );
}

#[test]
fn exports_what_was_spent_since_the_last_refresh() {
    let bridge = Bridge::new();
    let conn = bridge.sandbox.create_default_db();
    insert_step(&conn, "current", 150_000_000_000, NOW);
    bridge.refresh(&copilot_payload(), &[]);
    assert_exported_cost(&bridge, 1.5);

    insert_step(&conn, "other", 70_000_000_000, NOW);
    bridge.refresh(&copilot_payload(), &[]);

    assert_exported_cost(&bridge, 2.2);
}

#[test]
fn keeps_the_last_export_and_saves_no_totals_while_the_database_cannot_be_read() {
    let bridge = Bridge::new();
    let conn = bridge.sandbox.create_default_db();
    insert_step(&conn, "current", 150_000_000_000, NOW);
    drop(conn);
    bridge.refresh(&copilot_payload(), &[]);
    let usage = bridge.received("usage");
    let cache_dir = bridge.received("cache_dir");
    assert!(Path::new(&cache_dir).is_dir());

    fs::write(
        bridge.sandbox.copilot_dir().join("session-store.db"),
        "not a database",
    )
    .unwrap();
    bridge.refresh(&copilot_payload(), &[]);

    assert_eq!(bridge.received("usage"), usage);
    // claude-powerline trusts a finished day's total once it is saved, so a
    // total made without the database must not outlive the Refresh.
    let throwaway = bridge.received("cache_dir");
    assert_ne!(throwaway, cache_dir);
    assert!(!Path::new(&throwaway).exists());
    assert!(Path::new(&cache_dir).is_dir());
}

#[test]
fn never_points_claude_powerline_at_the_real_claude_directory() {
    let bridge = Bridge::new();
    fs::create_dir_all(bridge.sandbox.home().join(".claude/projects")).unwrap();

    bridge.refresh(&copilot_payload(), &[]);

    let state_dir = bridge.sandbox.state_dir();
    for name in ["claude_dir", "cache_dir"] {
        let dir = PathBuf::from(bridge.received(name));
        assert!(dir.starts_with(&state_dir), "{}", dir.display());
    }
    assert!(Path::new(&bridge.received("claude_dir")).is_dir());
}

#[test]
fn uses_the_config_in_the_copilot_directory_unless_told_otherwise() {
    let bridge = Bridge::new();
    let custom = bridge.sandbox.home().join("custom.json");
    fs::write(&custom, "{}").unwrap();

    bridge.refresh(&copilot_payload(), &[]);
    let default = bridge.sandbox.copilot_dir().join("claude-powerline.json");
    assert_eq!(
        bridge.received("args"),
        format!("--config={}", default.display())
    );

    bridge.refresh(&copilot_payload(), &["--config", custom.to_str().unwrap()]);
    assert_eq!(
        bridge.received("args"),
        format!("--config={}", custom.display())
    );
}

#[test]
fn says_in_the_status_line_why_there_is_no_panel() {
    let bridge = Bridge::new();
    let payload = copilot_payload();

    // claude-powerline itself would fall back to its default look.
    assert_eq!(
        bridge.refresh(&payload, &["--config", "missing.json"]),
        "copilot-powerline bridge: no config file at missing.json"
    );

    bridge.install("exit 3");
    assert_eq!(
        bridge.refresh(&payload, &[]),
        "copilot-powerline bridge: claude-powerline failed (exit status: 3)"
    );

    fs::remove_file(bridge.bin().join("claude-powerline")).unwrap();
    assert_eq!(
        bridge.refresh(&payload, &[]),
        "copilot-powerline bridge: claude-powerline is not on PATH, install it with: npm install -g @owloops/claude-powerline"
    );
}

// Helpers.

/// Saves what the bridge handed over to files in `$HOME/received`.
const RECORD: &str = r#"
out="$HOME/received"
mkdir -p "$out"
cat > "$out/payload"
printf '%s' "$*" > "$out/args"
printf '%s' "${COPILOT_POWERLINE_CACHE_RATE-unset}" > "$out/cache_rate"
printf '%s' "$CLAUDE_CONFIG_DIR" > "$out/claude_dir"
printf '%s' "$CLAUDE_POWERLINE_CACHE_DIR" > "$out/cache_dir"
mkdir -p "$CLAUDE_POWERLINE_CACHE_DIR/usage"
cat "$CLAUDE_CONFIG_DIR"/projects/*/*.jsonl > "$out/usage" 2>/dev/null
echo PANEL
"#;

struct Bridge {
    sandbox: Sandbox,
}

impl Bridge {
    /// A throwaway `HOME` with a `claude-powerline` that records its input.
    fn new() -> Self {
        let bridge = Self {
            sandbox: Sandbox::new(),
        };
        bridge.install(RECORD);
        bridge
    }

    fn bin(&self) -> PathBuf {
        self.sandbox.home().join("bin")
    }

    /// Makes `claude-powerline` the shell script `body`.
    fn install(&self, body: &str) {
        fs::create_dir_all(self.bin()).unwrap();
        let program = self.bin().join("claude-powerline");
        fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn refresh(&self, payload: &str, args: &[&str]) -> String {
        let path = format!("{}:/usr/bin:/bin", self.bin().display());
        self.sandbox.refresh_with_env(
            payload,
            &[&["bridge"], args].concat(),
            &[("PATH", Path::new(&path))],
        )
    }

    /// One of the files `RECORD` saves.
    fn received(&self, name: &str) -> String {
        fs::read_to_string(self.sandbox.home().join("received").join(name)).unwrap()
    }

    fn received_payload(&self) -> Value {
        serde_json::from_str(&self.received("payload")).unwrap()
    }

    fn received_usage(&self) -> Vec<Value> {
        self.received("usage")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn assert_exported_cost(bridge: &Bridge, expected: f64) {
    let usage = bridge.received_usage();
    let cost: f64 = usage.iter().map(|u| u["costUSD"].as_f64().unwrap()).sum();
    assert!((cost - expected).abs() < 1e-9, "{usage:?}");
}

fn today_utc(conn: &rusqlite::Connection) -> String {
    conn.query_row("SELECT date('now')", [], |row| row.get(0))
        .unwrap()
}

/// A payload as Copilot CLI 1.0.129 sends it, without the fields that make no
/// difference here.
fn copilot_payload() -> String {
    json!({
        "session_id": "current",
        "transcript_path": "/state/current",
        "model": {"id": "gpt-6.2", "display_name": "GPT 6.2"},
        "version": "1.0.129",
        "cost": {"total_api_duration_ms": 84_000, "total_lines_added": 120},
        "context_window": {
            "total_input_tokens": 2_400_000,
            "total_output_tokens": 20_000,
            "total_cache_read_tokens": 2_100_000,
            "context_window_size": 128_000,
            "used_percentage": 70,
            "current_context_tokens": 89_000,
            "displayed_context_limit": 400_000,
            "current_context_used_percentage": 22.0,
            "current_usage": {"input_tokens": 2_400_000, "output_tokens": 20_000},
        },
        "ai_used": {"total_nano_aiu": 220_000_000_000_u64},
    })
    .to_string()
}
