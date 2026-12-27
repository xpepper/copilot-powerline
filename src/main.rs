use clap::Parser;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

mod branch_size;
mod cache_report;
mod cache_trend;
mod cli;
mod config;
mod cycle_usage;
mod db;
mod doctor;
mod events;
mod flash;
mod git;
mod github;
mod icons;
mod idle;
mod input;
mod mode;
mod month_spend;
mod payload_log;
mod renderer;
mod segments;
mod spend;
mod state;
mod theme;
mod utc;
mod worker;

use cli::{Cli, Command};
use config::{Config, IconSet, Style};
use git::Head;
use input::CopilotInput;
use renderer::render_segments;
use segments::branch_size::{self as branch_size_segment, render_branch_size_segment};
use segments::cache::{self, render_cache_segment};
use segments::cache_expiry::{self, render_cache_expiry_segment};
use segments::cycle_cost::{self, render_cycle_cost_segment};
use segments::flash::{self as flash_segment, render_flash_segment};
use segments::fusion::{self, render_fusion_segment};
use segments::model::{self, render_model_segment};
use segments::month_cost::{self, render_month_cost_segment};
use segments::pr::{self, render_pr_segment};
use segments::reasoning::{self, render_reasoning_segment};
use segments::session_cost::{self, render_session_cost_segment};
use segments::spend_format::NanoAiu;
use segments::tokens::{self, render_tokens_segment};
use segments::tool_overhead::{self, render_tool_overhead_segment};
use segments::total_tokens::{self, render_total_tokens_segment};
use theme::Palette;

fn read_stdin() -> String {
    let mut buffer = String::new();
    let stdin = io::stdin();
    let mut handle = stdin.lock();
    let _ = handle.read_to_string(&mut buffer);
    buffer
}

fn detect_copilot_theme() -> Option<String> {
    let content = std::fs::read_to_string(config::copilot_settings_path()?).ok()?;
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    val.get("theme")
        .and_then(|t| t.as_str())
        .map(ToString::to_string)
}

/// Writes the default configuration to `target`, or to
/// `~/.copilot/powerline.toml` without one. Never overwrites an existing
/// file. With no target and no home directory, prints it instead.
fn init_config(target: Option<&Path>) -> Result<(), String> {
    let toml_str = Config::default()
        .to_toml_string()
        .map_err(|e| format!("Failed to serialize the default config: {e}"))?;

    let Some(path) = Config::resolve_path(target) else {
        println!("{toml_str}");
        return Ok(());
    };

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    // `create_new` makes "never overwrite" atomic and refuses to follow a
    // symlink, which a separate `exists()` check could not.
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            eprintln!("Config file already exists at {}", path.display());
            return Ok(());
        }
        Err(e) => return Err(format!("Failed to write {}: {e}", path.display())),
    };
    file.write_all(toml_str.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    println!("Initialized config at {}", path.display());
    Ok(())
}

fn main() {
    let cli = Cli::parse();

    if let Some(cache_path) = cli.fetch_pr_cache {
        let repo_dir = cli.repo_dir.unwrap_or_else(|| PathBuf::from("."));
        github::fetch_and_write_pr_cache(&repo_dir, &cache_path, cli.show_unresolved);
        return;
    }

    if let Some(cache_path) = cli.fetch_branch_size {
        let repo_dir = cli.repo_dir.unwrap_or_else(|| PathBuf::from("."));
        branch_size::fetch_and_write_branch_size(
            &repo_dir,
            &cache_path,
            cli.default_branch.as_deref(),
        );
        return;
    }

    if let Some(cache_path) = cli.fetch_cycle_usage {
        cycle_usage::fetch_and_write_cycle_cache(&cache_path);
        return;
    }

    match cli.command {
        Some(Command::Doctor { config }) => std::process::exit(doctor::run(config.as_deref())),
        Some(Command::Report(args)) => {
            let db_path = args
                .db
                .or_else(db::default_db_path)
                .unwrap_or_else(|| PathBuf::from("session-store.db"));
            let report = match &args.session {
                Some(prefix) => cache_report::run_session(&db_path, prefix, args.all_steps),
                None => cache_report::run(&db_path, args.days, args.top, utc::now()),
            };
            match report {
                Ok(report) => print!("{report}"),
                Err(failure) => {
                    eprintln!("{}", failure.message);
                    std::process::exit(failure.exit_code);
                }
            }
            return;
        }
        None => {}
    }

    if cli.init {
        if let Err(message) = init_config(cli.config.as_deref()) {
            eprintln!("{message}");
            std::process::exit(1);
        }
        return;
    }

    let mut config = Config::load_from_file_or_default(cli.config.as_deref());

    if let Some(s) = cli.style.and_then(|s| s.parse::<Style>().ok()) {
        config.style = s;
    }

    if let Some(i) = cli.icon_set.and_then(|i| i.parse::<IconSet>().ok()) {
        config.icon_set = i;
    }

    if let Some(theme_override) = cli.theme {
        config.theme = theme_override;
    } else if config.theme == "colorblind" {
        // Check if Copilot settings has a theme preference
        if let Some(copilot_theme) = detect_copilot_theme() {
            config.theme = copilot_theme;
        }
    }

    let mode_path = mode::override_file_path();

    if cli.toggle {
        match mode::toggle(&mode_path, config.mode) {
            Ok(m) => println!("copilot-powerline: {} mode", m.as_str()),
            Err(e) => eprintln!("Failed to save display mode: {e}"),
        }
        return;
    }

    let segments = config
        .segments_for(mode::effective(&mode_path, config.mode))
        .to_vec();

    let palette = Palette::for_theme(&config.theme);

    let raw_input = read_stdin();
    let input = if raw_input.trim().is_empty() {
        CopilotInput::default()
    } else {
        CopilotInput::from_json(&raw_input)
    };

    let db_path = config
        .month_cost
        .db_path
        .clone()
        .or_else(db::default_db_path)
        .unwrap_or_else(|| PathBuf::from("session-store.db"));

    // Copilot CLI spawns the status line command in the session's current
    // working directory (it follows `/cwd` and session switches), so the
    // process cwd is the right place for PR and branch lookups. The payload's
    // `cwd` field carries the same value, so it is not parsed.
    let pr_visible = pr::is_visible(&segments, &config.pr);
    let branch_size_visible = branch_size_segment::is_visible(&segments, &config.branch_size);
    let repo_head = if pr_visible || branch_size_visible {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        // Use the resolved repository root (not the raw cwd) so the cache
        // key and the worker's directory stay stable regardless of which
        // subdirectory of the repo the status line was invoked from.
        git::find_repo_root(&cwd)
            .and_then(|repo_dir| git::read_head(&repo_dir).map(|head| (repo_dir, head)))
    } else {
        None
    };

    let pr_info = match &repo_head {
        Some((repo_dir, Head::Branch(branch) | Head::Detached(branch))) if pr_visible => {
            github::get_pr_info(repo_dir, branch, &config.pr, github::is_gh_available())
        }
        _ => None,
    };

    let measured_branch = match &repo_head {
        Some((repo_dir, Head::Branch(branch)))
            if branch_size_visible && worker::is_on_path("git") =>
        {
            Some((repo_dir.as_path(), branch.as_str()))
        }
        _ => None,
    };
    let branch_size = measured_branch.and_then(|(repo_dir, branch)| {
        branch_size::get_branch_size(
            &branch_size::cache_path(repo_dir, branch),
            config.branch_size.cache_ttl_seconds,
            utc::now(),
            |cache_path| {
                branch_size::spawn_background_fetch(
                    repo_dir,
                    cache_path,
                    config.branch_size.default_branch.as_deref(),
                )
            },
        )
    });

    let cycle_usage =
        if cycle_cost::is_visible(&segments, &config.cycle_cost) && github::is_gh_available() {
            cycle_usage::get_cycle_usage(
                &cycle_usage::cache_path(),
                config.cycle_cost.cache_ttl_seconds,
                utc::now(),
                cycle_usage::spawn_background_fetch,
            )
        } else {
            None
        };

    let other_nano = if month_cost::is_visible(&segments, &config.month_cost) {
        let session_id = input.session_id.as_deref();
        let query = || db::get_month_other_sessions_nano(&db_path, session_id);
        match session_id {
            Some(id) => {
                month_spend::other_sessions_nano(&month_spend::snapshot_path(id), utc::now(), query)
            }
            None => query(),
        }
    } else {
        0
    };
    let session_nano = input.ai_used.total_nano_aiu;
    let total_month_nano = other_nano + session_nano;

    let spend_spike = session_cost::needs_spike_check(&segments, &config.session_cost)
        && input.session_id.as_deref().is_some_and(|id| {
            spend::check_spike(
                &spend::snapshot_path(id),
                session_nano,
                input.context_window.session_tokens(),
                spend::SpikeRule {
                    ratio: config.session_cost.spike_ratio,
                    min_usd: config.session_cost.spike_min_usd,
                },
            )
        });

    let cache_signals = if cache::needs_snapshot(&segments, &config.cache)
        && let Some(id) = input.session_id.as_deref()
        && let Some(input_tokens) = input.context_window.total_input_tokens
    {
        cache_trend::check(
            &cache_trend::snapshot_path(id),
            input_tokens,
            input.context_window.total_cache_read_tokens.unwrap_or(0),
            utc::now(),
            cache_trend::MissRule {
                min_tokens: config.cache.miss_min_tokens,
                visible_seconds: config.cache.miss_visible_seconds,
            },
        )
    } else {
        cache_trend::Signals::default()
    };

    let cache_expiry_visible = cache_expiry::is_visible(&segments, &config.cache_expiry);
    let idle_seconds = if cache_expiry_visible && let Some(id) = input.session_id.as_deref() {
        idle::idle_seconds(
            &idle::snapshot_path(id),
            input.context_window.session_tokens(),
            utc::now(),
        )
    } else {
        None
    };

    // One read of the session's Event Log serves every segment that needs it.
    let fusion_wanted = config.fusion.enabled
        && segments::is_listed(&segments, fusion::NAME)
        && matches!(
            input.model.as_ref().and_then(|model| model.id.as_deref()),
            Some("auto" | "hydrafusion" | "hydrafusion-max")
        );
    let now = utc::now();
    let state_path = input.session_id.as_deref().map(events::state_path);
    let event_log = if (tool_overhead::is_visible(&segments, &config.tool_overhead)
        || flash_segment::is_visible(&segments, &config.flash)
        || cache_expiry_visible
        || fusion_wanted)
        && let Some(dir) = input.transcript_path.as_deref()
    {
        events::read(
            state_path.as_deref(),
            Path::new(dir),
            now,
            config.flash.visible_seconds,
        )
    } else {
        None
    };

    let tool_usage = event_log.as_ref().and_then(|log| log.usage);

    let recent_flash = if flash_segment::is_visible(&segments, &config.flash) {
        event_log.as_ref().and_then(|log| {
            flash::current(
                &log.recent,
                now,
                flash::Rule {
                    min_tokens: config.flash.min_tokens,
                    visible_seconds: config.flash.visible_seconds,
                },
            )
        })
    } else {
        None
    };

    // Only main-agent Steps are kept: a sub-agent's Step does not refresh the
    // main prompt cache.
    let cache_expires_ms = event_log
        .as_ref()
        .filter(|_| cache_expiry_visible)
        .and_then(|log| log.recent.latest_step())
        .and_then(|step| step.cache_expires_ms);

    let fusion_routing = event_log
        .as_ref()
        .filter(|_| fusion_wanted)
        .and_then(|log| log.fusion.routing());

    if let Some(log_path) = payload_log::path_from_env() {
        payload_log::append(
            &log_path,
            &payload_log::Entry {
                now: utc::now(),
                session_id: input.session_id.as_deref(),
                total_tokens: input.context_window.session_tokens(),
                total_nano_aiu: session_nano,
                idle_seconds,
            },
        );
    }

    let mut rendered_segments = Vec::new();

    for seg in &segments {
        match seg.as_str() {
            tokens::NAME => {
                if let Some(s) = render_tokens_segment(
                    &input.context_window,
                    &config.tokens,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            session_cost::NAME => {
                if let Some(s) = render_session_cost_segment(
                    NanoAiu::new(session_nano),
                    spend_spike,
                    &config.session_cost,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            month_cost::NAME => {
                if let Some(s) = render_month_cost_segment(
                    NanoAiu::new(total_month_nano),
                    &config.month_cost,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            cycle_cost::NAME => {
                if let Some(s) = render_cycle_cost_segment(
                    cycle_usage.as_ref(),
                    &config.cycle_cost,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            cache::NAME => {
                if let Some(s) = render_cache_segment(
                    &input.context_window,
                    cache_signals,
                    &config.cache,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            cache_expiry::NAME => {
                if let Some(s) = render_cache_expiry_segment(
                    &input.context_window,
                    idle_seconds,
                    cache_expires_ms,
                    now,
                    &config.cache_expiry,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            reasoning::NAME => {
                if let Some(s) = render_reasoning_segment(
                    &input.context_window,
                    &config.reasoning,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            total_tokens::NAME => {
                if let Some(s) = render_total_tokens_segment(
                    &input.context_window,
                    &config.total_tokens,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            model::NAME => {
                if let Some(s) = render_model_segment(
                    input.model.as_ref(),
                    &config.model,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            fusion::NAME => {
                if let Some(s) =
                    render_fusion_segment(fusion_routing, &config.fusion, config.icon_set, &palette)
                {
                    rendered_segments.push(s);
                }
            }
            pr::NAME => {
                if let Some(s) =
                    render_pr_segment(pr_info.as_ref(), &config.pr, config.icon_set, &palette)
                {
                    rendered_segments.push(s);
                }
            }
            branch_size_segment::NAME => {
                if let Some(s) = measured_branch.and_then(|(_, branch)| {
                    render_branch_size_segment(
                        branch_size.as_ref(),
                        branch,
                        &config.branch_size,
                        &palette,
                    )
                }) {
                    rendered_segments.push(s);
                }
            }
            tool_overhead::NAME => {
                if let Some(s) = render_tool_overhead_segment(
                    tool_usage,
                    &input.context_window,
                    &config.tool_overhead,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            flash_segment::NAME => {
                if let Some(s) = render_flash_segment(
                    recent_flash.as_ref(),
                    &config.flash,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
            _ => {}
        }
    }

    let output = render_segments(&rendered_segments, config.style, &palette);
    println!("{output}");

    state::prune_if_due(&state::base_dir(), std::time::SystemTime::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_state_file_kind_is_prunable() {
        let prunable = [
            spend::snapshot_path("s"),
            cache_trend::snapshot_path("s"),
            idle::snapshot_path("s"),
            month_spend::snapshot_path("s"),
            github::get_cache_file_path(Path::new("repo"), "branch"),
            branch_size::cache_path(Path::new("repo"), "branch"),
            events::state_path("s"),
        ];

        for path in &prunable {
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(
                state::is_prunable_name(&name),
                "{name} would never be pruned"
            );
        }
        for path in [mode::override_file_path(), cycle_usage::cache_path()] {
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(
                !state::is_prunable_name(&name),
                "{name} is global state and must not be pruned"
            );
        }
    }

    #[test]
    fn test_default_segments_use_segment_names() {
        // `config` must not depend on a segment, so its defaults spell the
        // names out; this catches a renamed segment they still list.
        let known = [
            tokens::NAME,
            session_cost::NAME,
            month_cost::NAME,
            cycle_cost::NAME,
            cache::NAME,
            reasoning::NAME,
            total_tokens::NAME,
            cache_expiry::NAME,
            model::NAME,
            fusion::NAME,
            pr::NAME,
            tool_overhead::NAME,
            flash_segment::NAME,
            branch_size_segment::NAME,
        ];
        let config = Config::default();
        for name in config.segments.iter().chain(&config.compact_segments) {
            assert!(known.contains(&name.as_str()), "unknown segment {name}");
        }
    }
}
