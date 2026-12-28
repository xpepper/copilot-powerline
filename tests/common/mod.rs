//! Fixture for the binary-level wiring tests: a throwaway `HOME` holding an
//! optional config and Copilot database, and a way to run one status line
//! refresh against it. Each test crate uses a different subset of it.
#![allow(dead_code)]

use rusqlite::Connection;
use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

/// SQLite date arguments for `insert_usage`. A fixed past date is always in
/// an earlier month, unlike `-1 month`, which can land in the current one.
pub const NOW: &str = "now";
pub const LONG_AGO: &str = "2000-01-01";

/// The session `refresh_plain` reports, and its spend: $50.00 in nano AIU.
pub const SESSION: &str = "current";
pub const SESSION_SPEND: u64 = 5_000_000_000_000;

/// Refresh arguments for the plain style, icon set and theme, so the line
/// holds only segment text that assertions can match.
pub const PLAIN: [&str; 6] = [
    "--style",
    "plain",
    "--icon-set",
    "plain",
    "--theme",
    "plain",
];

/// A refresh payload for session `session_id`, with the given session spend.
/// The token totals are non-zero so lookups that watch them (the idle clock)
/// take effect.
pub fn payload(session_id: &str, session_nano_aiu: u64) -> String {
    format!(
        r#"{{"session_id":"{session_id}","context_window":{{"current_context_tokens":1000,"displayed_context_limit":200000,"current_context_used_percentage":1,"total_input_tokens":1000,"total_output_tokens":100}},"ai_used":{{"total_nano_aiu":{session_nano_aiu}}}}}"#
    )
}

/// Appends `line` to the Event Log in the session directory `dir`, as
/// Copilot CLI does between two Refreshes.
pub fn append_event(dir: &Path, line: &str) {
    let mut log = fs::OpenOptions::new()
        .append(true)
        .open(dir.join("events.jsonl"))
        .unwrap();
    log.write_all(format!("{line}\n").as_bytes()).unwrap();
}

/// Creates the directory of the Session the wiring tests refresh,
/// `~/.copilot/session-state/wiring`, and returns it.
pub fn session_dir(sandbox: &Sandbox) -> PathBuf {
    let dir = sandbox.copilot_dir().join("session-state").join("wiring");
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A refresh payload for the Session in `dir`: `fields`, with the
/// `session_id` and `transcript_path` that name it.
pub fn session_payload(dir: &Path, mut fields: Value) -> Value {
    fields["session_id"] = "wiring".into();
    fields["transcript_path"] = dir.to_str().unwrap().into();
    fields
}

/// A Copilot Session with an Event Log, refreshed with the same payload
/// fields each time, to add to between Refreshes.
pub struct Session {
    pub sandbox: Sandbox,
    pub dir: PathBuf,
    fields: Value,
}

impl Session {
    /// A Session in a new sandbox with `config`, whose Event Log holds
    /// `lines` (no log when there are none), refreshed with `fields`.
    pub fn new(config: &str, lines: &[String], fields: Value) -> Self {
        let sandbox = Sandbox::new();
        sandbox.write_config(config);
        let dir = session_dir(&sandbox);
        if !lines.is_empty() {
            fs::write(dir.join("events.jsonl"), lines.join("\n") + "\n").unwrap();
        }
        Self {
            sandbox,
            dir,
            fields,
        }
    }

    /// The refresh payload, naming this Session.
    pub fn payload(&self) -> Value {
        session_payload(&self.dir, self.fields.clone())
    }

    /// Runs one refresh with the plain style.
    pub fn refresh(&self) -> String {
        self.sandbox.refresh(&self.payload().to_string(), &PLAIN)
    }

    /// Refreshes once more, after `lines` were appended to the Event Log.
    pub fn refresh_after(&self, lines: &[String]) -> String {
        for line in lines {
            append_event(&self.dir, line);
        }
        self.refresh()
    }
}

pub struct Sandbox {
    home: TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
        }
    }

    pub fn home(&self) -> &Path {
        self.home.path()
    }

    pub fn copilot_dir(&self) -> PathBuf {
        self.home().join(".copilot")
    }

    pub fn state_dir(&self) -> PathBuf {
        let cache = if cfg!(target_os = "macos") {
            self.home().join("Library/Caches")
        } else {
            self.home().join(".cache")
        };
        cache.join("copilot-powerline")
    }

    pub fn write_config(&self, toml: &str) {
        fs::create_dir_all(self.copilot_dir()).unwrap();
        fs::write(self.copilot_dir().join("powerline.toml"), toml).unwrap();
    }

    /// Creates the database at the default location, `~/.copilot/session-store.db`.
    pub fn create_default_db(&self) -> Connection {
        create_db(&self.copilot_dir().join("session-store.db"))
    }

    fn command(&self, args: &[&str], envs: &[(&str, &Path)]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_copilot-powerline"));
        command
            .args(args)
            .env_remove("COPILOT_POWERLINE_LOG")
            .envs(envs.iter().copied())
            .env("HOME", self.home())
            .env_remove("XDG_CACHE_HOME")
            .current_dir(self.home());
        command
    }

    /// Runs one refresh and returns its stdout without the trailing newline.
    ///
    /// `HOME` and the working directory are set on the child only, so tests
    /// can run in parallel without sharing process state.
    pub fn refresh(&self, payload: &str, args: &[&str]) -> String {
        self.refresh_with_env(payload, args, &[])
    }

    /// Like `refresh`, with extra environment variables set on the child.
    pub fn refresh_with_env(&self, payload: &str, args: &[&str], envs: &[(&str, &Path)]) -> String {
        let output = self.refresh_output(payload, args, envs);
        assert!(
            output.status.success(),
            "refresh failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    /// Runs one refresh and returns the whole output, so a test can check the
    /// exit status and stderr as well as stdout.
    pub fn refresh_output(&self, payload: &str, args: &[&str], envs: &[(&str, &Path)]) -> Output {
        let mut child = self
            .command(args, envs)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// Runs the binary with `args` and no stdin, returning the whole output so
    /// a test can check the exit status and stderr as well as stdout.
    pub fn run(&self, args: &[&str]) -> Output {
        self.run_with_env(args, &[])
    }

    /// Like `run`, with extra environment variables set on the child.
    pub fn run_with_env(&self, args: &[&str], envs: &[(&str, &Path)]) -> Output {
        self.command(args, envs)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Runs one refresh for `SESSION` with the plain style and icons, so the
    /// line holds only segment text.
    pub fn refresh_plain(&self) -> String {
        self.refresh(
            &payload(SESSION, SESSION_SPEND),
            &["--style", "plain", "--icon-set", "plain"],
        )
    }

    /// State files whose name starts with `prefix`, e.g. `month_`.
    pub fn state_files(&self, prefix: &str) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.state_dir()) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
            })
            .collect()
    }

    /// Waits for the detached worker a refresh spawned: done once `caches`
    /// state files starting with `prefix` are cached and every claim lock has
    /// a cache sibling written at or after the lock.
    pub fn wait_for_worker(&self, prefix: &str, caches: usize) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let files = self.state_files(prefix);
            let cached = files
                .iter()
                .filter(|p| p.extension().is_some_and(|e| e == "json"))
                .count();
            let all_written = files
                .iter()
                .filter(|p| p.extension().is_some_and(|e| e == "lock"))
                .all(|lock| {
                    let lock_mtime = fs::metadata(lock).and_then(|m| m.modified()).ok();
                    let json_mtime = fs::metadata(lock.with_extension("json"))
                        .and_then(|m| m.modified())
                        .ok();
                    matches!((json_mtime, lock_mtime), (Some(j), Some(l)) if j >= l)
                });
            if cached == caches && all_written {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the {prefix} worker never finished"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Backdates `.lock` and `.json` mtimes for `prefix` by 20 s so a
    /// follow-up refresh can reclaim the throttle lock (15 s) and
    /// `wait_for_worker` can distinguish the new cache write from the old one.
    ///
    /// Backdating `.json` is only for `wait_for_worker`; re-fetch tests still
    /// set `cache_ttl_seconds = 0` to make the JSON `timestamp` stale.
    pub fn expire_worker_locks(&self, prefix: &str) {
        let past = SystemTime::now() - Duration::from_secs(20);
        for path in self.state_files(prefix) {
            if path.extension().is_some_and(|e| e == "lock" || e == "json") {
                File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(past)
                    .unwrap();
            }
        }
    }
}

/// Creates an empty Copilot database at `path` with the one table the spend
/// queries read.
pub fn create_db(path: &Path) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "CREATE TABLE assistant_usage_events (
            session_id TEXT,
            input_tokens INTEGER,
            output_tokens INTEGER,
            cache_read_tokens INTEGER,
            cache_write_tokens INTEGER,
            total_nano_aiu INTEGER,
            created_at TEXT
        )",
        [],
    )
    .unwrap();
    conn
}

/// Asserts that a refreshed `line` shows the segment text `text`. Matching
/// the segment rather than the whole line leaves separators and padding free
/// to change.
pub fn assert_shows(line: &str, text: &str) {
    assert!(line.contains(text), "expected {text:?} in {line:?}");
}

pub fn insert_usage(conn: &Connection, session_id: &str, nano_aiu: i64, created_at: &str) {
    conn.execute(
        "INSERT INTO assistant_usage_events (session_id, total_nano_aiu, created_at)
         VALUES (?1, ?2, datetime(?3))",
        (session_id, nano_aiu, created_at),
    )
    .unwrap();
}

/// Like `insert_usage`, for a Step with token counts: 1,000 input tokens, of
/// which 700 were read from the Prompt Cache and 200 written to it, and 50
/// output tokens. `created_at` is stored in the form Copilot CLI writes.
pub fn insert_step(conn: &Connection, session_id: &str, nano_aiu: i64, created_at: &str) {
    conn.execute(
        "INSERT INTO assistant_usage_events (session_id, input_tokens, output_tokens,
             cache_read_tokens, cache_write_tokens, total_nano_aiu, created_at)
         VALUES (?1, 1000, 50, 700, 200, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', ?3))",
        (session_id, nano_aiu, created_at),
    )
    .unwrap();
}

/// Makes the file at `path` a shell script that runs `script`.
#[cfg(unix)]
pub fn write_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
