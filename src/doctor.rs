//! The `doctor` subcommand: checks the setup that the status line depends on.
//!
//! It prints one line per check. It runs outside the refresh path, so it may
//! run `gh`, but it never runs the configured status-line command.

use crate::cli::Cli;
use crate::config::{self, Config, ConfigLoadError};
use crate::segments::known;
use crate::{db, github, worker};
use clap::Parser;
use serde_json::Value;
use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The largest `refreshInterval` Copilot CLI accepts, in seconds.
const MAX_REFRESH_INTERVAL: u64 = 2_147_483;

/// How serious a check's result is, least serious first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    Ok,
    Warning,
    Problem,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Ok => "ok",
            Status::Warning => "warning",
            Status::Problem => "problem",
        })
    }
}

/// The result of one check.
#[derive(Debug)]
struct Check {
    status: Status,
    message: String,
}

impl Check {
    fn ok(message: impl Into<String>) -> Self {
        Self::new(Status::Ok, message)
    }

    fn warning(message: impl Into<String>) -> Self {
        Self::new(Status::Warning, message)
    }

    fn problem(message: impl Into<String>) -> Self {
        Self::new(Status::Problem, message)
    }

    fn new(status: Status, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

/// What the status-line command is resolved against.
#[derive(Debug)]
struct Environment<'a> {
    home: Option<&'a Path>,
    /// This binary, with symlinks resolved.
    exe: Option<&'a Path>,
    /// The value of `PATH`.
    search_path: Option<&'a OsStr>,
}

/// Runs every check, prints one line for each, and returns the exit code.
///
/// The code is 1 when any check found a problem, 0 otherwise.
pub fn run(config: Option<&Path>) -> i32 {
    let home = dirs::home_dir();
    let exe = env::current_exe().and_then(fs::canonicalize).ok();
    let search_path = env::var_os("PATH");
    let environment = Environment {
        home: home.as_deref(),
        exe: exe.as_deref(),
        search_path: search_path.as_deref(),
    };
    let checks = [
        ("Config", check_config(config)),
        (
            "Copilot CLI",
            check_settings(config::copilot_settings_path().as_deref(), &environment),
        ),
        ("Database", check_database(db::default_db_path().as_deref())),
        (
            "gh",
            check_gh(github::is_gh_available().then(|| Command::new("gh"))),
        ),
    ];

    for (name, check) in &checks {
        println!("{} {name}: {}", check.status, check.message);
    }
    i32::from(
        checks
            .iter()
            .any(|(_, check)| check.status == Status::Problem),
    )
}

fn check_config(config: Option<&Path>) -> Check {
    let Some(path) = Config::resolve_path(config) else {
        return Check::warning("home directory unavailable, using built-in defaults");
    };
    let name = config.map_or_else(
        || "~/.copilot/powerline.toml".into(),
        |path| on_one_line(&path.display().to_string()),
    );
    match Config::load_from_file(&path) {
        Ok(config) => check_segment_names(&config, &name),
        Err(ConfigLoadError::Read(error))
            if error.kind() == io::ErrorKind::NotFound && config.is_none() =>
        {
            Check::ok(format!("{name} is missing, using built-in defaults"))
        }
        Err(ConfigLoadError::Read(error)) => Check::problem(format!(
            "cannot read {name} ({error}), using built-in defaults"
        )),
        Err(ConfigLoadError::Parse { error, line }) => {
            let reason = on_one_line(error.message());
            let position = line.map_or_else(String::new, |line| format!(" at line {line}"));
            Check::problem(format!(
                "cannot parse {name} ({reason}{position}), using built-in defaults"
            ))
        }
    }
}

/// Warns about the names in `segments` and `compact_segments` that match no
/// segment, which a refresh skips. `file` names the config they come from.
fn check_segment_names(config: &Config, file: &str) -> Check {
    let mut unknown = Vec::new();
    for name in config.segments.iter().chain(&config.compact_segments) {
        if known::NAMES.contains(&name.as_str()) {
            continue;
        }
        let quoted = format!("\"{}\"", on_one_line(name));
        if !unknown.contains(&quoted) {
            unknown.push(quoted);
        }
    }
    if unknown.is_empty() {
        return Check::ok(format!("read {file}"));
    }
    Check::warning(format!(
        "read {file}, ignoring unknown segment names: {}",
        unknown.join(", ")
    ))
}

/// `text` with control characters replaced by spaces.
///
/// So it cannot break the one line per check, or send escape sequences to the
/// terminal.
fn on_one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn check_settings(settings_path: Option<&Path>, environment: &Environment) -> Check {
    let Some(settings_path) = settings_path else {
        return Check::problem("home directory unavailable, cannot check settings.json");
    };
    let content = match fs::read_to_string(settings_path) {
        Ok(content) => content,
        Err(error) => {
            return Check::problem(format!("cannot read ~/.copilot/settings.json ({error})"));
        }
    };
    let settings: Value = match serde_json::from_str(&content) {
        Ok(settings) => settings,
        Err(error) => {
            return Check::problem(format!("cannot parse ~/.copilot/settings.json ({error})"));
        }
    };
    let status_line = &settings["statusLine"];
    let command = check_command(status_line, environment);
    let interval = check_refresh_interval(status_line);
    Check::new(
        command.status.max(interval.status),
        format!(
            "{} (refreshInterval: {})",
            command.message, interval.message
        ),
    )
}

fn check_refresh_interval(status_line: &Value) -> Check {
    let Some(interval) = status_line.get("refreshInterval") else {
        return Check::warning(
            "unset, so the status line refreshes only on Copilot CLI events; set it to 30",
        );
    };
    match interval.as_u64() {
        Some(seconds @ 1..=MAX_REFRESH_INTERVAL) => Check::ok(format!("{seconds}s")),
        _ => Check::warning(format!(
            "expected a whole number from 1 to {MAX_REFRESH_INTERVAL} seconds"
        )),
    }
}

/// Checks, without running it, that `statusLine.command` renders the status line.
///
/// Copilot CLI hands the command to a shell, so a command that only a shell
/// can interpret gets a warning, not a problem.
fn check_command(status_line: &Value, environment: &Environment) -> Check {
    const RESOLVES: &str = "statusLine.command resolves to copilot-powerline";
    const UNCONFIRMED: &str =
        "cannot confirm that statusLine.command runs this copilot-powerline binary";

    let Some(command) = status_line["command"]
        .as_str()
        .map(str::trim)
        .filter(|command| !command.is_empty())
    else {
        return Check::problem("set statusLine.command to copilot-powerline");
    };
    if status_line
        .get("type")
        .is_some_and(|kind| kind != "command")
    {
        return Check::problem("set statusLine.type to command");
    }
    let Some(exe) = environment.exe else {
        return Check::warning(UNCONFIRMED);
    };

    // Copilot CLI runs a command that is the path of a file without a shell,
    // so that path may contain unquoted spaces.
    let in_home = command.starts_with("~/");
    if executable_path(command, in_home, environment).as_deref() == Some(exe) {
        return Check::ok(RESOLVES);
    }

    let Some(words) = split_direct_invocation(command) else {
        return Check::warning(UNCONFIRMED);
    };
    let program = words
        .first()
        .and_then(|program| executable_path(program, in_home, environment));
    match program {
        None => Check::problem(
            "the program in statusLine.command was not found. Use copilot-powerline or its full path",
        ),
        Some(program) if program != exe => Check::warning(UNCONFIRMED),
        Some(_) if Cli::try_parse_from(words).is_ok_and(|cli| cli.renders_status_line()) => {
            Check::ok(RESOLVES)
        }
        Some(_) => Check::problem(
            "statusLine.command does not render the status line. Use copilot-powerline with only display options or --config",
        ),
    }
}

/// The words of a command that starts a program directly.
///
/// `None` when only a shell can tell what it runs: expansions, redirections,
/// several commands, variable assignments or `exec`. Always `None` outside
/// Unix, where shells split words by other rules.
fn split_direct_invocation(command: &str) -> Option<Vec<String>> {
    if cfg!(not(unix)) || command.contains(['$', '`', '|', '&', ';', '<', '>', '(', ')', '\n']) {
        return None;
    }
    shlex::split(command).filter(|words| {
        words
            .first()
            .is_some_and(|program| program != "exec" && !program.contains('='))
    })
}

/// The file that `program` starts, with symlinks resolved.
///
/// `in_home` expands a leading `~/`, which a shell does only when it is not
/// quoted.
fn executable_path(program: &str, in_home: bool, environment: &Environment) -> Option<PathBuf> {
    let mut candidate = PathBuf::from(program);
    if in_home {
        candidate = environment.home?.join(program.strip_prefix("~/")?);
    }
    #[cfg(windows)]
    if candidate.extension().is_none() {
        candidate.set_extension("exe");
    }
    if candidate
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty())
    {
        return canonical_executable(&candidate);
    }
    env::split_paths(environment.search_path?)
        .find_map(|dir| canonical_executable(&dir.join(&candidate)))
}

fn canonical_executable(path: &Path) -> Option<PathBuf> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    fs::canonicalize(path).ok()
}

fn check_database(path: Option<&Path>) -> Check {
    let Some(path) = path else {
        return Check::problem("home directory unavailable, cannot check session-store.db");
    };
    if matches!(path.try_exists(), Ok(false)) {
        return Check::problem("session-store.db is missing");
    }
    // Opening a connection is lazy. Read the schema to confirm this is
    // a readable SQLite database without relying on Copilot's table layout.
    let schema_version = db::open_read_only(path)
        .and_then(|conn| conn.query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0)));
    match schema_version {
        Ok(_) => Check::ok("session-store.db opens read-only"),
        Err(error) => {
            // SQLite's own description: the full error can name the path.
            let reason = error
                .sqlite_error()
                .map_or_else(|| "unexpected error".into(), ToString::to_string);
            Check::problem(format!("cannot read session-store.db ({reason})"))
        }
    }
}

/// Checks that `gh`, the command that starts it when it is installed, is
/// logged in.
fn check_gh(gh: Option<Command>) -> Check {
    let Some(mut command) = gh else {
        return Check::warning("not installed on PATH (needed by pr and cycle_cost)");
    };
    // Read the authenticated user without printing an account name or
    // asking gh to refresh saved credentials.
    command
        .args(["api", "user", "--silent"])
        .env("GH_PROMPT_DISABLED", "1");
    match worker::output_with_timeout(&mut command, worker::WORKER_TIMEOUT) {
        Some(output) if output.status.success() => Check::ok("authenticated"),
        Some(_) => Check::problem(
            "installed, but could not verify authentication (needed by pr, and by cycle_cost unless COPILOT_GITHUB_TOKEN is set). Run gh auth status for details",
        ),
        None => Check::problem("could not run the authentication check or it timed out"),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn config_reports_the_file_read_or_the_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("powerline.toml");

        fs::write(&path, "style = 'plain'").unwrap();
        let check = check_config(Some(&path));
        assert_check(&check, Status::Ok, "powerline.toml");

        fs::write(&path, "segments = [").unwrap();
        let check = check_config(Some(&path));
        assert_check(&check, Status::Problem, "unclosed array");
    }

    #[test]
    fn config_locates_a_value_of_the_wrong_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("powerline.toml");
        fs::write(&path, "style = 'plain'\n\n[cache]\nenabled = \"yes\"\n").unwrap();

        let check = check_config(Some(&path));

        assert_check(
            &check,
            Status::Problem,
            "(invalid type: string \"yes\", expected a boolean at line 4)",
        );
    }

    #[test]
    fn config_name_cannot_break_the_line() {
        let check = check_config(Some(Path::new("missing\n\u{1b}[31m.toml")));

        assert_check(&check, Status::Problem, "cannot read missing  [31m.toml (");
    }

    #[test]
    fn settings_resolve_only_an_executable_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let exe = home.join("copilot-powerline");
        fs::write(&exe, "").unwrap();
        let settings = write_settings(
            &home,
            json!({"command": "~/copilot-powerline", "refreshInterval": 30}),
        );
        let environment = Environment {
            home: Some(&home),
            exe: Some(&exe),
            search_path: None,
        };

        for (mode, status) in [(0o755, Status::Ok), (0o644, Status::Problem)] {
            fs::set_permissions(&exe, fs::Permissions::from_mode(mode)).unwrap();

            let check = check_settings(Some(&settings), &environment);

            assert_check(&check, status, "refreshInterval: 30s");
        }
    }

    #[test]
    fn settings_warn_when_this_binary_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let settings = write_settings(
            dir.path(),
            json!({"command": "copilot-powerline", "refreshInterval": 30}),
        );
        let environment = Environment {
            home: None,
            exe: None,
            search_path: None,
        };

        let check = check_settings(Some(&settings), &environment);

        assert_check(&check, Status::Warning, "cannot confirm");
    }

    #[test]
    fn settings_report_a_missing_or_invalid_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let check = check_settings_with_this_exe(&path);
        assert_check(&check, Status::Problem, "cannot read ~/.copilot");

        fs::write(&path, "{").unwrap();
        let check = check_settings_with_this_exe(&path);
        assert_check(&check, Status::Problem, "cannot parse ~/.copilot");
    }

    #[test]
    fn settings_report_a_missing_or_blank_command() {
        for status_line in [json!({}), json!({"command": "  "})] {
            let check = check_status_line(status_line);
            assert_check(&check, Status::Problem, "set statusLine.command to");
        }
    }

    #[test]
    fn settings_warn_when_refresh_interval_is_unset_or_invalid() {
        for (interval, expected) in [
            (None, "unset, so the status line refreshes only on"),
            (Some(json!(0)), "expected a whole number"),
            (Some(json!(2.5)), "expected a whole number"),
            (
                Some(json!(2_147_484)),
                "expected a whole number from 1 to 2147483 seconds",
            ),
        ] {
            let mut status_line = json!({"type": "command", "command": this_exe()});
            if let Some(interval) = interval {
                status_line["refreshInterval"] = interval;
            }

            let check = check_status_line(status_line);

            assert_check(
                &check,
                Status::Warning,
                &format!("refreshInterval: {expected}"),
            );
        }
    }

    #[test]
    fn settings_reject_the_wrong_status_line_type() {
        let check = check_status_line(
            json!({"type": "builtin", "command": this_exe(), "refreshInterval": 30}),
        );

        assert_check(&check, Status::Problem, "set statusLine.type to command");
    }

    #[test]
    fn database_accepts_sqlite_and_reports_a_missing_or_invalid_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-store.db");

        let check = check_database(Some(&path));
        assert_check(&check, Status::Problem, "missing");
        assert!(!path.exists());

        fs::write(&path, "not a database").unwrap();
        let check = check_database(Some(&path));
        assert_check(&check, Status::Problem, "not a database");

        fs::remove_file(&path).unwrap();
        drop(rusqlite::Connection::open(&path).unwrap());
        let check = check_database(Some(&path));
        assert_check(&check, Status::Ok, "opens read-only");
    }

    #[test]
    fn gh_reports_availability_and_authentication() {
        assert_check(&check_gh(None), Status::Warning, "not installed");

        for (script, status, text) in [
            ("exit 0", Status::Ok, "authenticated"),
            ("exit 1", Status::Problem, "could not verify authentication"),
        ] {
            let mut gh = Command::new("/bin/sh");
            gh.args(["-c", script]);
            assert_check(&check_gh(Some(gh)), status, text);
        }
    }

    #[test]
    fn config_warns_once_about_each_unknown_segment_name() {
        let check = check_config_holding(
            r#"
            segments = ["tokens", "session_cots", "session_cots"]
            compact_segments = ["session_cots", "modle"]
            "#,
        );

        assert_check(
            &check,
            Status::Warning,
            r#"ignoring unknown segment names: "session_cots", "modle""#,
        );
    }

    #[test]
    fn config_unknown_segment_name_cannot_break_the_line() {
        let check = check_config_holding(r#"segments = ["a\n\u001b[31mb"]"#);

        assert_check(&check, Status::Warning, r#""a  [31mb""#);
    }

    #[test]
    fn config_accepts_every_segment_name() {
        let check = check_config_holding(
            r#"segments = [
                "tokens", "session_cost", "month_cost", "cycle_cost", "cache",
                "reasoning", "total_tokens", "cache_expiry", "model", "fusion",
                "pr", "tool_overhead", "flash", "branch_size",
            ]"#,
        );

        assert_check(&check, Status::Ok, "read ");
        assert!(!check.message.contains("unknown"), "{}", check.message);
    }

    // Helpers.

    /// Checks a config file holding `toml`.
    fn check_config_holding(toml: &str) -> Check {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("powerline.toml");
        fs::write(&path, toml).unwrap();
        check_config(Some(&path))
    }

    fn this_exe() -> PathBuf {
        env::current_exe().unwrap().canonicalize().unwrap()
    }

    fn write_settings(dir: &Path, status_line: Value) -> PathBuf {
        let path = dir.join("settings.json");
        fs::write(&path, json!({"statusLine": status_line}).to_string()).unwrap();
        path
    }

    fn check_settings_with_this_exe(settings_path: &Path) -> Check {
        let exe = this_exe();
        let environment = Environment {
            home: None,
            exe: Some(&exe),
            search_path: None,
        };
        check_settings(Some(settings_path), &environment)
    }

    /// Checks a `settings.json` holding `status_line`, as if the test binary
    /// were the installed one.
    fn check_status_line(status_line: Value) -> Check {
        let dir = tempfile::tempdir().unwrap();
        check_settings_with_this_exe(&write_settings(dir.path(), status_line))
    }

    fn assert_check(check: &Check, status: Status, text: &str) {
        assert_eq!(check.status, status, "{}", check.message);
        assert!(
            check.message.contains(text),
            "expected {text:?} in {:?}",
            check.message
        );
    }
}
