//! The `bridge` subcommand: draws the status line with claude-powerline.
//! Experimental.
//!
//! claude-powerline reads Claude Code's status line payload and, for what was
//! spent today and this month, Claude Code's transcripts. The bridge gives it
//! both in that shape, from Copilot's payload and database, and lets it print
//! the status line. See docs/adr/0002-experimental-claude-powerline-bridge.md.

use crate::db::{self, UsageSlot};
use crate::input::{ContextWindow, CopilotInput};
use crate::segments::cache::hit_rate;
use crate::units::nano_to_usd;
use crate::{state, utc};
use serde::de::IgnoredAny;
use serde_json::{Map, Value, json};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The Cache Hit Rate, for an `env` segment of claude-powerline to show.
const CACHE_HIT_RATE_VAR: &str = "COPILOT_POWERLINE_CACHE_HIT_RATE";

/// Settings of a claude-powerline that also runs in Claude Code. They would
/// win over the config file.
const OVERRIDES: [&str; 3] = [
    "CLAUDE_POWERLINE_CONFIG",
    "CLAUDE_POWERLINE_STYLE",
    "CLAUDE_POWERLINE_THEME",
];

/// Runs claude-powerline on `raw_payload`, with the claude-powerline config at
/// `config` or, without one, `~/.copilot/claude-powerline.json`. It prints the
/// status line itself. The error is the text to show in its place.
pub fn run(config: Option<&Path>, raw_payload: &str) -> Result<(), String> {
    let config = checked_config(config)?;
    let input = CopilotInput::from_json(raw_payload);
    let claude_dirs = ClaudeDirs::under(&state::base_dir().join("claude-powerline"))?;
    if let Err(reason) = export_usage(&claude_dirs) {
        // The panel can still show the rest, and the last export.
        eprintln!("copilot-powerline bridge: {reason}");
    }

    let mut command = Command::new("claude-powerline");
    // As two arguments: claude-powerline cuts `--config=PATH` at an `=` in
    // the path.
    command
        .arg("--config")
        .arg(config)
        .env("CLAUDE_CONFIG_DIR", &claude_dirs.config)
        .env("CLAUDE_POWERLINE_CACHE_DIR", &claude_dirs.totals)
        .stdin(Stdio::piped());
    for name in OVERRIDES {
        command.env_remove(name);
    }
    match cache_hit_rate(&input.context_window) {
        Some(rate) => command.env(CACHE_HIT_RATE_VAR, rate),
        None => command.env_remove(CACHE_HIT_RATE_VAR),
    };
    draw(&mut command, &claude_payload(raw_payload, &input))
}

/// The path of the config to use. claude-powerline draws its default look
/// without a word when it cannot use a config, so this says why instead.
fn checked_config(config: Option<&Path>) -> Result<PathBuf, String> {
    let path = match config {
        Some(path) => path.to_path_buf(),
        None => dirs::home_dir()
            .ok_or("home directory unavailable")?
            .join(".copilot")
            .join("claude-powerline.json"),
    };
    match std::fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str::<IgnoredAny>(&content)
            .map(|_| path.clone())
            .map_err(|error| format!("cannot parse {} ({error})", path.display())),
        // The path is still passed on: without one, claude-powerline would
        // look for Claude Code's config.
        Err(error) if error.kind() == ErrorKind::NotFound && config.is_none() => Ok(path),
        Err(error) => Err(format!("cannot read {} ({error})", path.display())),
    }
}

/// Runs claude-powerline with `payload` on its stdin and this process's
/// stdout.
fn draw(command: &mut Command, payload: &Value) -> Result<(), String> {
    let mut child = command.spawn().map_err(|error| match error.kind() {
        ErrorKind::NotFound => "claude-powerline is not on PATH, install it with: npm install -g @owloops/claude-powerline".into(),
        _ => format!("cannot run claude-powerline ({error})"),
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        // A program that stops before reading its input says more with its
        // exit status than the broken pipe does.
        let _ = stdin.write_all(payload.to_string().as_bytes());
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("claude-powerline failed ({status})")),
        Err(error) => Err(format!("cannot run claude-powerline ({error})")),
    }
}

/// Where claude-powerline looks for transcripts and saves its totals, apart
/// from the directories it uses with Claude Code.
#[derive(Debug)]
struct ClaudeDirs {
    /// Stands in for `~/.claude`.
    config: PathBuf,
    /// What claude-powerline counted in the export.
    totals: PathBuf,
}

impl ClaudeDirs {
    /// The directories under `base`, with `config` created. claude-powerline
    /// falls back to the real `~/.claude` when it finds none, and it takes a
    /// comma for the end of the path, so both are errors.
    fn under(base: &Path) -> Result<Self, String> {
        let claude_dirs = Self {
            config: base.join("claude"),
            totals: base.join("cache"),
        };
        let config = claude_dirs.config.display();
        if config.to_string().contains(',') {
            return Err(format!(
                "claude-powerline cannot use a path with a comma: {config}"
            ));
        }
        state::ensure_private_dir(base)
            .and_then(|()| state::ensure_private_dir(&claude_dirs.config))
            .map_err(|error| format!("cannot create {config} ({error})"))?;
        Ok(claude_dirs)
    }

    fn usage_file(&self) -> PathBuf {
        self.config.join("projects/copilot/usage.jsonl")
    }
}

/// Writes this month's usage of every Session as a Claude Code transcript.
/// Leaves the last one in place when nothing changed or the database cannot
/// be read.
fn export_usage(claude_dirs: &ClaudeDirs) -> Result<(), String> {
    let path = claude_dirs.usage_file();
    let db_path = db::default_db_path().ok_or("home directory unavailable")?;
    let transcript: String = db::read_recent_usage(&db_path)?
        .iter()
        .map(|slot| format!("{}\n", transcript_entry(slot)))
        .collect();
    if std::fs::read_to_string(&path).is_ok_and(|current| current == transcript) {
        return Ok(());
    }

    // claude-powerline never recounts a finished day once its total is saved,
    // so the totals go whenever the usage changes. They go first: if this
    // stops halfway, the next Refresh still sees a change.
    match std::fs::remove_dir_all(&claude_dirs.totals) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            let totals = claude_dirs.totals.display();
            return Err(format!("cannot delete {totals} ({error})"));
        }
        _ => {}
    }
    state::write_private_atomic(&path, transcript.as_bytes())
        .map_err(|error| format!("cannot write {} ({error})", path.display()))
}

/// A transcript line that claude-powerline counts `slot` from. With a
/// `costUSD` it does not look for the price of the model.
fn transcript_entry(slot: &UsageSlot) -> Value {
    // Copilot counts the tokens read from and written to the cache as input.
    let cached = slot.cache_read_tokens + slot.cache_write_tokens;
    json!({
        "timestamp": utc::format_timestamp(slot.start),
        "costUSD": nano_to_usd(slot.nano_aiu),
        "message": {
            "usage": {
                "input_tokens": slot.input_tokens.saturating_sub(cached),
                "output_tokens": slot.output_tokens,
                "cache_read_input_tokens": slot.cache_read_tokens,
                "cache_creation_input_tokens": slot.cache_write_tokens,
            },
        },
    })
}

/// Copilot's payload with the fields that Claude Code means differently, or
/// that Copilot does not send, set the way claude-powerline reads them.
fn claude_payload(raw_payload: &str, input: &CopilotInput) -> Value {
    let mut payload: Map<String, Value> = serde_json::from_str(raw_payload).unwrap_or_default();
    // Copilot's names the Session's directory, not a transcript.
    payload.remove("transcript_path");

    let model = object(&mut payload, "model");
    if !model.get("display_name").is_some_and(Value::is_string) {
        // claude-powerline would say "Claude".
        model.insert("display_name".into(), "Copilot".into());
    }

    let spend = nano_to_usd(input.ai_used.total_nano_aiu);
    object(&mut payload, "cost").insert("total_cost_usd".into(), json!(spend));

    let context = &input.context_window;
    let window = object(&mut payload, "context_window");
    // Copilot's holds the Session's totals, not the Context Window.
    window.remove("current_usage");
    if let Some(tokens) = context.current_context_tokens {
        window.insert(
            "current_usage".into(),
            json!({
                "input_tokens": tokens,
                "output_tokens": 0,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
            }),
        );
    }
    if let Some(limit) = context.displayed_context_limit {
        window.insert("context_window_size".into(), json!(limit));
    }
    window.insert(
        "used_percentage".into(),
        json!(context.current_context_used_percentage),
    );
    Value::Object(payload)
}

/// The object at `key`, put there when it is missing or anything else.
fn object<'a>(payload: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let value = payload.entry(key).or_insert(Value::Null);
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("just made an object")
}

/// The Cache Hit Rate as text, `None` before the first Step.
fn cache_hit_rate(context: &ContextWindow) -> Option<String> {
    let read = context.total_cache_read_tokens?;
    hit_rate(read, context.total_input_tokens?).map(|rate| format!("{rate:.0}%"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_directory_that_claude_powerline_would_misread() {
        let home = tempfile::tempdir().unwrap();

        let refused = ClaudeDirs::under(&home.path().join("a,b")).unwrap_err();

        assert!(refused.contains("a path with a comma"), "{refused}");
        assert!(ClaudeDirs::under(&home.path().join("a b")).is_ok());
    }
}
