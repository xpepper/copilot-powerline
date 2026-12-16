//! Exercises the theme that the status line takes from Copilot CLI's settings.

mod common;

use common::{SESSION, SESSION_SPEND, Sandbox, payload};
use std::fs;

#[test]
fn the_status_line_follows_copilots_theme() {
    let sandbox = Sandbox::new();
    sandbox.write_config("segments = [\"session_cost\"]\n");
    let refresh = |args: &[&str]| sandbox.refresh(&payload(SESSION, SESSION_SPEND), args);
    let colorblind = refresh(&[]);

    fs::write(
        sandbox.copilot_dir().join("settings.json"),
        r#"{"theme": "github"}"#,
    )
    .unwrap();

    let line = refresh(&[]);
    assert_ne!(line, colorblind);
    assert_eq!(line, refresh(&["--theme", "github"]));
}
