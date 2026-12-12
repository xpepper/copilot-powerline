use crate::cli::Cli;
use crate::config::{Config, ConfigLoadError};
use crate::{db, github, worker};
use clap::Parser;
use serde_json::Value;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ok,
    Warning,
    Problem,
}

type Check = (Status, String);

pub fn run(config: Option<&Path>) -> i32 {
    let home = dirs::home_dir();
    let settings = home
        .as_deref()
        .map(|home| home.join(".copilot/settings.json"));
    let exe = env::current_exe().and_then(fs::canonicalize).ok();
    let path = env::var_os("PATH");
    let checks = [
        ("Config", check_config(config)),
        (
            "Copilot CLI",
            check_settings(
                settings.as_deref(),
                home.as_deref(),
                exe.as_deref(),
                path.as_deref(),
            ),
        ),
        ("Database", check_database(db::default_db_path().as_deref())),
        (
            "gh",
            check_gh(github::is_gh_available(), Command::new("gh")),
        ),
    ];

    for (name, (status, message)) in &checks {
        let label = match status {
            Status::Ok => "ok",
            Status::Warning => "warning",
            Status::Problem => "problem",
        };
        println!("{label} {name}: {message}");
    }
    i32::from(
        checks
            .iter()
            .any(|(_, (status, _))| *status == Status::Problem),
    )
}

fn check_config(custom: Option<&Path>) -> Check {
    let Some(path) = Config::resolve_path(custom) else {
        return (
            Status::Warning,
            "home directory unavailable, using built-in defaults".into(),
        );
    };
    let name = match custom {
        Some(path) => path.display().to_string().escape_debug().to_string(),
        None => "~/.copilot/powerline.toml".into(),
    };
    match Config::load_from_file(&path) {
        Ok(_) => (Status::Ok, format!("read {name}")),
        Err(ConfigLoadError::Read(error))
            if error.kind() == io::ErrorKind::NotFound && custom.is_none() =>
        {
            (
                Status::Ok,
                format!("{name} is missing, using built-in defaults"),
            )
        }
        Err(ConfigLoadError::Read(error)) => (
            Status::Problem,
            format!("cannot read {name} ({error}), using built-in defaults"),
        ),
        Err(ConfigLoadError::Parse(error)) => (
            Status::Problem,
            format!(
                "cannot parse {name} ({}), using built-in defaults",
                error.message().escape_debug()
            ),
        ),
    }
}

fn check_settings(
    settings: Option<&Path>,
    home: Option<&Path>,
    exe: Option<&Path>,
    path: Option<&OsStr>,
) -> Check {
    let Some(settings) = settings else {
        return (
            Status::Problem,
            "home directory unavailable, cannot check settings.json".into(),
        );
    };
    let content = match fs::read_to_string(settings) {
        Ok(content) => content,
        Err(error) => {
            return (
                Status::Problem,
                format!("cannot read ~/.copilot/settings.json ({error})"),
            );
        }
    };
    let settings: Value = match serde_json::from_str(&content) {
        Ok(settings) => settings,
        Err(error) => {
            return (
                Status::Problem,
                format!("cannot parse ~/.copilot/settings.json ({error})"),
            );
        }
    };
    let status_line = &settings["statusLine"];
    let interval = &status_line["refreshInterval"];
    let (interval_status, interval) = match interval.as_u64() {
        Some(seconds @ 1..=2_147_483) => (Status::Ok, format!("{seconds}s")),
        _ if status_line.get("refreshInterval").is_none() => (Status::Warning, "unset".into()),
        _ => (
            Status::Warning,
            "expected a whole number from 1 to 2147483 seconds".into(),
        ),
    };

    let (status, message) = match status_line["command"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => (
            Status::Problem,
            "set statusLine.command to copilot-powerline",
        ),
        Some(_) if status_line["type"] != "command" => {
            (Status::Problem, "set statusLine.type to command")
        }
        Some(command) => match check_command(command, home, exe, path) {
            Ok(()) => (
                interval_status,
                "statusLine.command resolves to copilot-powerline",
            ),
            Err(message) => (Status::Problem, message),
        },
    };
    (status, format!("{message} (refreshInterval: {interval})"))
}

// Resolve and validate a direct invocation without running configured code.
fn check_command(
    command: &str,
    home: Option<&Path>,
    exe: Option<&Path>,
    path: Option<&OsStr>,
) -> Result<(), &'static str> {
    let invalid = "statusLine.command does not render the status line. Use a direct invocation of copilot-powerline";
    #[cfg(unix)]
    let arguments = shlex::split(command).ok_or(invalid)?;
    #[cfg(not(unix))]
    let arguments = {
        let (program, args) = if let Some(quoted) = command.strip_prefix('"') {
            quoted.split_once('"').ok_or(invalid)?
        } else {
            command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""))
        };
        std::iter::once(program)
            .chain(args.split_whitespace())
            .collect::<Vec<_>>()
    };
    let program = arguments.first().ok_or(invalid)?;
    if exe.is_none()
        || executable_path(program, command.starts_with("~/"), home, path).as_deref() != exe
    {
        return Err("statusLine.command does not resolve to this copilot-powerline binary");
    }

    let cli = Cli::try_parse_from(arguments).map_err(|_| invalid)?;
    if cli.command.is_some()
        || cli.init
        || cli.toggle
        || cli.fetch_pr_cache.is_some()
        || cli.fetch_cycle_usage.is_some()
        || cli.fetch_branch_size.is_some()
    {
        return Err(invalid);
    }
    Ok(())
}

fn executable_path(
    program: &str,
    expand_home: bool,
    home: Option<&Path>,
    path: Option<&OsStr>,
) -> Option<PathBuf> {
    let mut candidate = PathBuf::from(program);
    if expand_home {
        candidate = home?.join(program.strip_prefix("~/")?);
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
    env::split_paths(path?).find_map(|dir| canonical_executable(&dir.join(&candidate)))
}

fn canonical_executable(path: &Path) -> Option<PathBuf> {
    let metadata = fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    metadata
        .is_file()
        .then(|| fs::canonicalize(path).ok())
        .flatten()
}

fn check_database(path: Option<&Path>) -> Check {
    let Some(path) = path else {
        return (
            Status::Problem,
            "home directory unavailable, cannot check session-store.db".into(),
        );
    };
    if matches!(path.try_exists(), Ok(false)) {
        return (Status::Problem, "session-store.db is missing".into());
    }
    // Opening a connection is lazy. Read the schema to confirm this is
    // a readable SQLite database without relying on Copilot's table layout.
    let result = db::open_read_only(path)
        .and_then(|conn| conn.query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0)));
    if result.is_ok() {
        (Status::Ok, "session-store.db opens read-only".into())
    } else {
        (
            Status::Problem,
            "cannot read session-store.db as a SQLite database".into(),
        )
    }
}

fn check_gh(installed: bool, mut command: Command) -> Check {
    if !installed {
        return (
            Status::Warning,
            "not installed on PATH (needed by pr and cycle_cost)".into(),
        );
    }
    // Read the authenticated user without printing an account name or
    // asking gh to refresh saved credentials.
    command
        .args(["api", "user", "--silent"])
        .env("GH_PROMPT_DISABLED", "1");
    match worker::status_with_timeout(&mut command, worker::WORKER_TIMEOUT) {
        Some(status) if status.success() => (Status::Ok, "authenticated".into()),
        Some(_) => (
            Status::Problem,
            "installed, but could not verify authentication. Run gh auth status for details".into(),
        ),
        None => (
            Status::Problem,
            "could not run the authentication check or it timed out".into(),
        ),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn config_reports_the_file_read_or_the_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("powerline.toml");

        fs::write(&path, "style = 'plain'").unwrap();
        let (status, message) = check_config(Some(&path));
        assert_eq!(status, Status::Ok);
        assert!(message.contains("powerline.toml"), "{message}");

        fs::write(&path, "segments = [").unwrap();
        let (status, message) = check_config(Some(&path));
        assert_eq!(status, Status::Problem);
        assert!(message.contains("unclosed array"), "{message}");
    }

    #[test]
    fn settings_resolve_quoted_and_home_relative_executables() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let exe = home.join("path with spaces").join("copilot-powerline");
        fs::create_dir(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let settings = home.join("settings.json");

        for command in [
            format!("\"{}\" --theme nord", exe.display()),
            "~/path\\ with\\ spaces/copilot-powerline".into(),
        ] {
            write_settings(&settings, "command", &command, Some(30.into()));

            let (status, message) = check_settings(Some(&settings), Some(&home), Some(&exe), None);
            assert_eq!(status, Status::Ok, "{command}: {message}");
            assert!(message.contains("refreshInterval: 30s"), "{message}");
        }

        fs::set_permissions(&exe, fs::Permissions::from_mode(0o644)).unwrap();
        let (status, message) = check_settings(Some(&settings), Some(&home), Some(&exe), None);
        assert_eq!(status, Status::Problem, "{message}");
    }

    #[test]
    fn settings_warn_when_refresh_interval_is_unset_or_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let exe = env::current_exe().unwrap().canonicalize().unwrap();
        let settings = dir.path().join("settings.json");
        for (interval, expected) in [
            (None, "unset"),
            (Some(2.5.into()), "expected a whole number"),
            (Some(2_147_484.into()), "expected a whole number"),
        ] {
            write_settings(
                &settings,
                "command",
                &format!("\"{}\"", exe.display()),
                interval,
            );
            let (status, message) = check_settings(Some(&settings), None, Some(&exe), None);
            assert_eq!(status, Status::Warning);
            assert!(
                message.contains(&format!("refreshInterval: {expected}")),
                "{message}"
            );
        }
    }

    #[test]
    fn settings_reject_the_wrong_status_line_type() {
        let dir = tempfile::tempdir().unwrap();
        let exe = env::current_exe().unwrap().canonicalize().unwrap();
        let settings = dir.path().join("settings.json");
        write_settings(
            &settings,
            "builtin",
            &format!("\"{}\"", exe.display()),
            Some(30.into()),
        );

        let (status, message) = check_settings(Some(&settings), None, Some(&exe), None);

        assert_eq!(status, Status::Problem, "{message}");
        assert!(
            message.contains("set statusLine.type to command"),
            "{message}"
        );
    }

    #[test]
    fn database_accepts_sqlite_and_reports_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-store.db");

        assert_eq!(check_database(Some(&path)).0, Status::Problem);
        assert!(!path.exists());
        drop(rusqlite::Connection::open(&path).unwrap());
        assert_eq!(check_database(Some(&path)).0, Status::Ok);
    }

    #[test]
    fn gh_reports_availability_and_authentication() {
        for (installed, exit_code, expected) in [
            (false, "exit 1", Status::Warning),
            (true, "exit 0", Status::Ok),
            (true, "exit 1", Status::Problem),
        ] {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", exit_code]);
            assert_eq!(check_gh(installed, command).0, expected);
        }
    }

    // Helpers.

    fn write_settings(path: &Path, kind: &str, command: &str, interval: Option<Value>) {
        let mut settings = serde_json::json!({
            "statusLine": {"type": kind, "command": command}
        });
        if let Some(interval) = interval {
            settings["statusLine"]["refreshInterval"] = interval;
        }
        fs::write(path, settings.to_string()).unwrap();
    }
}
