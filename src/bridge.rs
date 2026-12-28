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
use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The Cache Hit Rate, for an `env` segment of claude-powerline to show.
const CACHE_RATE_VAR: &str = "COPILOT_POWERLINE_CACHE_RATE";

/// Runs claude-powerline on `raw_payload`, with the claude-powerline config at
/// `config` or, without one, `~/.copilot/claude-powerline.json`. It prints the
/// status line itself. The error is the text to show in its place.
pub fn run(config: Option<&Path>, raw_payload: &str) -> Result<(), String> {
    if let Some(path) = config.filter(|path| !path.is_file()) {
        return Err(format!("no config file at {}", path.display()));
    }
    // A missing default file is passed on: without the argument,
    // claude-powerline would look for Claude Code's config.
    let config = config
        .map(Path::to_path_buf)
        .or_else(default_config_path)
        .unwrap_or_default();
    let mut config_arg = OsString::from("--config=");
    config_arg.push(config);

    let input = CopilotInput::from_json(raw_payload);
    let dirs = Dirs::prepare()?;
    let exported = export_usage(&dirs.usage_file());
    let cache_dir = match exported {
        Ok(()) => dirs.cache.clone(),
        Err(_) => dirs.throwaway_cache.clone(),
    };

    let mut command = Command::new("claude-powerline");
    command
        .arg(config_arg)
        .env("CLAUDE_CONFIG_DIR", &dirs.claude)
        .env("CLAUDE_POWERLINE_CACHE_DIR", &cache_dir)
        .stdin(Stdio::piped());
    match cache_rate(&input.context_window) {
        Some(rate) => command.env(CACHE_RATE_VAR, rate),
        None => command.env_remove(CACHE_RATE_VAR),
    };
    let drawn = draw(&mut command, &claude_payload(raw_payload, &input));

    if exported.is_err() {
        let _ = std::fs::remove_dir_all(&dirs.throwaway_cache);
    }
    drawn
}

fn default_config_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".copilot").join("claude-powerline.json"))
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

/// Where claude-powerline looks for transcripts and keeps its totals, apart
/// from the ones it uses with Claude Code.
struct Dirs {
    /// Stands in for `~/.claude`.
    claude: PathBuf,
    cache: PathBuf,
    /// Used in place of `cache`, and then deleted, while the export may be
    /// out of date: claude-powerline never recounts a finished day once its
    /// total is saved.
    throwaway_cache: PathBuf,
}

impl Dirs {
    /// Creates the `claude` directory. claude-powerline falls back to the real
    /// `~/.claude` when it is missing, so nothing is drawn without it.
    fn prepare() -> Result<Self, String> {
        let base = state::base_dir().join("claude-powerline");
        let dirs = Self {
            claude: base.join("claude"),
            cache: base.join("cache"),
            throwaway_cache: base.join(format!("cache.{}", std::process::id())),
        };
        state::ensure_private_dir(&base)
            .and_then(|()| state::ensure_private_dir(&dirs.claude))
            .map_err(|error| format!("cannot create {} ({error})", dirs.claude.display()))?;
        Ok(dirs)
    }

    fn usage_file(&self) -> PathBuf {
        self.claude.join("projects/copilot/usage.jsonl")
    }
}

/// Writes the usage of every Session to `path` as a Claude Code transcript.
/// Leaves the file as it is when nothing changed or the database cannot be
/// read.
fn export_usage(path: &Path) -> Result<(), String> {
    let db_path = db::default_db_path().ok_or("home directory unavailable")?;
    // Newest first, so that any change shows in the first bytes of the file:
    // claude-powerline compares those to tell a rewritten transcript from one
    // that has only grown.
    let transcript: String = db::read_recent_usage(&db_path)?
        .iter()
        .map(|slot| format!("{}\n", transcript_entry(slot)))
        .collect();
    if std::fs::read_to_string(path).is_ok_and(|current| current == transcript) {
        return Ok(());
    }
    state::write_private_atomic(path, transcript.as_bytes())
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
fn cache_rate(context: &ContextWindow) -> Option<String> {
    let read = context.total_cache_read_tokens?;
    hit_rate(read, context.total_input_tokens?).map(|rate| format!("{rate:.0}%"))
}
