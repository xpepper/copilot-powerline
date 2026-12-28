//! Exercises the doctor subcommand with a throwaway HOME and PATH.
#![cfg(unix)]

mod common;

use common::Sandbox;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[test]
fn doctor_reports_four_checks_for_a_working_setup() {
    let (sandbox, bin) = working_setup("style = 'plain'");

    let (code, stdout) = doctor(&sandbox, &[], &bin);

    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    for expected in [
        "ok Config: read ~/.copilot/powerline.toml",
        "ok Copilot CLI: statusLine.command resolves to copilot-powerline (refreshInterval: 30s)",
        "ok Database: session-store.db opens read-only",
        "ok gh: authenticated",
    ] {
        assert!(stdout.lines().any(|line| line == expected), "{stdout}");
    }
}

#[test]
fn doctor_warns_about_an_unknown_segment_name() {
    let (sandbox, bin) = working_setup("segments = ['tokens', 'session_cots']");

    let (code, stdout) = doctor(&sandbox, &[], &bin);

    assert_eq!(code, Some(0), "{stdout}");
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    let expected = "warning Config: read ~/.copilot/powerline.toml, ignoring unknown segment names: \"session_cots\"";
    assert!(stdout.lines().any(|line| line == expected), "{stdout}");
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

    let (code, stdout) = doctor(&sandbox, &["--config", "broken.toml"], sandbox.home());

    assert_eq!(code, Some(1), "{stdout}");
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
        let (code, stdout) = doctor(&sandbox, &[], sandbox.home());

        assert_eq!(code, Some(1), "{args}: {stdout}");
        assert!(
            stdout.contains(
                "problem Copilot CLI: statusLine.command does not render the status line"
            ),
            "{args}: {stdout}"
        );
    }
}

#[test]
fn doctor_accepts_the_direct_forms_copilot_runs() {
    let sandbox = Sandbox::new();
    sandbox.create_default_db();
    let bin = link_binary(&sandbox, "bin with spaces");

    for command in [
        "copilot-powerline --theme nord".to_string(),
        "copilot-powerline bridge --config panel.json".to_string(),
        "\"$BIN/copilot-powerline\"".replace("$BIN", bin.to_str().unwrap()),
        "~/bin\\ with\\ spaces/copilot-powerline".to_string(),
        "~/bin with spaces/copilot-powerline".to_string(),
    ] {
        write_status_line(
            &sandbox,
            serde_json::json!({"command": command, "refreshInterval": 30}),
        );
        let (code, stdout) = doctor(&sandbox, &[], &bin);

        assert_eq!(code, Some(0), "{command}: {stdout}");
        assert!(stdout.contains("ok Copilot CLI:"), "{command}: {stdout}");
    }
}

#[test]
fn doctor_warns_about_a_command_it_cannot_confirm() {
    let sandbox = Sandbox::new();
    sandbox.create_default_db();
    let bin = link_binary(&sandbox, "bin");
    write_executable(&bin.join("wrapper"), "exec copilot-powerline");

    for command in [
        "$HOME/bin/copilot-powerline",
        "copilot-powerline 2>/dev/null",
        "COPILOT_POWERLINE_LOG=log copilot-powerline",
        "exec copilot-powerline",
        "wrapper",
    ] {
        write_settings(&sandbox, command, 30);
        let (code, stdout) = doctor(&sandbox, &[], &bin);

        assert_eq!(code, Some(0), "{command}: {stdout}");
        assert!(
            stdout.contains("warning Copilot CLI: cannot confirm that statusLine.command"),
            "{command}: {stdout}"
        );
    }
}

#[test]
fn doctor_uses_defaults_when_the_default_config_is_missing() {
    let sandbox = Sandbox::new();
    sandbox.create_default_db();
    let binary = env!("CARGO_BIN_EXE_copilot-powerline");
    write_settings(&sandbox, &format!("\"{binary}\""), 30);

    let (code, stdout) = doctor(&sandbox, &[], sandbox.home());

    assert_eq!(code, Some(0), "{stdout}");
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
        (&[][..], "~/.copilot/powerline.toml"),
        (&["--config", "missing.toml"][..], "missing.toml"),
    ] {
        let (code, stdout) = doctor(&sandbox, args, sandbox.home());

        assert_eq!(code, Some(1), "{stdout}");
        assert!(
            stdout.starts_with(&format!("problem Config: cannot read {file}")),
            "{stdout}"
        );
    }
}

// Helpers.

/// A sandbox with `config`, a database, settings that run the linked binary
/// and a logged-in `gh`, and the directory to use as `PATH`.
fn working_setup(config: &str) -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new();
    sandbox.write_config(config);
    sandbox.create_default_db();
    write_settings(&sandbox, "copilot-powerline --style plain", 30);
    let bin = link_binary(&sandbox, "bin");
    write_gh(&bin, "0");
    (sandbox, bin)
}

/// Runs `doctor` with `args` and `path` as the whole `PATH`, and returns its
/// exit code and stdout. It must never write to stderr.
fn doctor(sandbox: &Sandbox, args: &[&str], path: &Path) -> (Option<i32>, String) {
    let args = [&["doctor"], args].concat();
    let output = sandbox.run_with_env(&args, &[("PATH", path)]);
    assert!(output.stderr.is_empty(), "{output:?}");
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
    )
}

/// Links the binary under test as `copilot-powerline` in the directory `name`
/// of the sandbox's home, and returns that directory.
fn link_binary(sandbox: &Sandbox, name: &str) -> PathBuf {
    let bin = sandbox.home().join(name);
    fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_copilot-powerline"),
        bin.join("copilot-powerline"),
    )
    .unwrap();
    bin
}

fn write_settings(sandbox: &Sandbox, command: &str, interval: u64) {
    write_status_line(
        sandbox,
        serde_json::json!({"type": "command", "command": command, "refreshInterval": interval}),
    );
}

fn write_status_line(sandbox: &Sandbox, status_line: Value) {
    fs::create_dir_all(sandbox.copilot_dir()).unwrap();
    fs::write(
        sandbox.copilot_dir().join("settings.json"),
        serde_json::json!({"statusLine": status_line}).to_string(),
    )
    .unwrap();
}

/// A `gh` that accepts only the authentication check and exits with `code`.
fn write_gh(dir: &Path, code: &str) {
    write_executable(
        &dir.join("gh"),
        &format!(
            "[ \"$*\" = 'api user --silent' ] || exit 99\n\
             echo private-gh-output\n\
             echo private-gh-output >&2\n\
             exit {code}"
        ),
    );
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
