//! Exercises the doctor subcommand with a throwaway HOME and PATH.
#![cfg(unix)]

mod common;

use common::Sandbox;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[test]
fn doctor_reports_four_checks_for_a_working_setup() {
    let sandbox = Sandbox::new();
    sandbox.write_config("style = 'plain'");
    sandbox.create_default_db();
    write_settings(&sandbox, "copilot-powerline --style plain", 30);
    let path = sandbox.home().join("bin");
    fs::create_dir(&path).unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_copilot-powerline"),
        path.join("copilot-powerline"),
    )
    .unwrap();
    write_gh(&path, "0");

    let output = sandbox.run_with_env(&["doctor"], &[("PATH", &path)]);
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    for expected in [
        "ok Config: read ~/.copilot/powerline.toml",
        "ok Copilot CLI: statusLine.command resolves to copilot-powerline (refreshInterval: 30s)",
        "ok Database: session-store.db opens read-only",
        "ok gh: authenticated",
    ] {
        assert!(stdout.lines().any(|line| line == expected), "{stdout}");
    }
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn doctor_reports_setup_problems_without_echoing_private_details() {
    let sandbox = Sandbox::new();
    sandbox.write_config("style = 'plain'");
    write_settings(&sandbox, "missing-command --note private-setting", 15);
    fs::write(
        sandbox.copilot_dir().join("session-store.db"),
        "invalid SQLite file",
    )
    .unwrap();
    let config = sandbox.home().join("broken.toml");
    fs::write(&config, "segments = [").unwrap();
    write_gh(sandbox.home(), "1");

    let output = sandbox.run_with_env(
        &["doctor", "--config", "broken.toml"],
        &[("PATH", sandbox.home())],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    for expected in [
        "problem Config: cannot parse broken.toml (unclosed array",
        "problem Copilot CLI:",
        "refreshInterval: 15s",
        "problem Database: cannot read session-store.db",
        "problem gh: installed, but could not verify authentication",
    ] {
        assert!(stdout.contains(expected), "{stdout}");
    }
    for private in [
        "private-setting",
        "private-gh-output",
        sandbox.home().to_str().unwrap(),
    ] {
        assert!(!stdout.contains(private), "{stdout}");
    }
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn doctor_flags_a_command_that_cannot_render_the_status_line() {
    let sandbox = Sandbox::new();
    sandbox.create_default_db();
    let binary = env!("CARGO_BIN_EXE_copilot-powerline");

    for args in [
        "--config",
        "report",
        "--init",
        "--toggle",
        "--fetch-pr-cache cache",
        "--fetch-cycle-usage cache",
        "--fetch-branch-size cache",
    ] {
        write_settings(&sandbox, &format!("\"{binary}\" {args}"), 30);
        let output = sandbox.run_with_env(&["doctor"], &[("PATH", sandbox.home())]);
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            stdout.contains(
                "problem Copilot CLI: statusLine.command does not render the status line"
            ),
            "{args}: {stdout}"
        );
    }
}

#[test]
fn doctor_uses_defaults_when_the_default_config_is_missing() {
    let sandbox = Sandbox::new();
    sandbox.create_default_db();
    let binary = env!("CARGO_BIN_EXE_copilot-powerline");
    write_settings(&sandbox, &format!("\"{binary}\""), 30);

    let output = sandbox.run_with_env(&["doctor"], &[("PATH", sandbox.home())]);
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        stdout.contains("ok Config: ~/.copilot/powerline.toml is missing, using built-in defaults"),
        "{stdout}"
    );
}

#[test]
fn doctor_reports_an_unreadable_default_config_or_a_missing_explicit_config() {
    let sandbox = Sandbox::new();
    fs::create_dir_all(sandbox.copilot_dir().join("powerline.toml")).unwrap();

    for (args, file) in [
        (&["doctor"][..], "~/.copilot/powerline.toml"),
        (&["doctor", "--config", "missing.toml"][..], "missing.toml"),
    ] {
        let output = sandbox.run_with_env(args, &[("PATH", sandbox.home())]);
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            stdout.starts_with(&format!("problem Config: cannot read {file}")),
            "{stdout}"
        );
    }
}

// Helpers.

fn write_settings(sandbox: &Sandbox, command: &str, interval: u64) {
    let path = sandbox.copilot_dir().join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        serde_json::json!({
            "statusLine": {
                "type": "command",
                "command": command,
                "refreshInterval": interval
            }
        })
        .to_string(),
    )
    .unwrap();
}

fn write_gh(path: &Path, code: &str) {
    let gh = path.join("gh");
    fs::write(
        &gh,
        format!("#!/bin/sh\n[ \"$*\" = 'api user --silent' ] || exit 99\necho private-gh-output\necho private-gh-output >&2\nexit {code}\n"),
    )
    .unwrap();
    fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
}
