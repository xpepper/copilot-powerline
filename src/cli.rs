use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "copilot-powerline")]
#[command(author, version, about = "Customizable statusline for GitHub Copilot CLI", long_about = None)]
// The flags below configure the status line, `--init` and `--toggle`, so a
// subcommand refuses them rather than ignoring them.
#[command(args_conflicts_with_subcommands = true)]
pub struct Cli {
    /// A command to run instead of rendering the status line
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Path to TOML configuration file
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Override the display style (minimal, powerline, capsule, plain)
    #[arg(short, long)]
    pub style: Option<String>,

    /// Override the color theme (colorblind, github, nord, tokyo-night, plain)
    #[arg(short, long)]
    pub theme: Option<String>,

    /// Override the icon set (plain, nerd, emoji)
    #[arg(short = 'i', long = "icon-set")]
    pub icon_set: Option<String>,

    /// Write a default config to --config or ~/.copilot/powerline.toml (never overwrites)
    #[arg(long)]
    pub init: bool,

    /// Switch between full and compact mode (takes effect on the next refresh)
    #[arg(long)]
    pub toggle: bool,

    /// Internal worker flag to update the PR cache in the background
    #[arg(long, hide = true)]
    pub fetch_pr_cache: Option<PathBuf>,

    /// Internal worker flag to update the cycle usage cache in the background
    #[arg(long, hide = true)]
    pub fetch_cycle_usage: Option<PathBuf>,

    /// Internal worker flag to update the branch size cache in the background
    #[arg(long, hide = true)]
    pub fetch_branch_size: Option<PathBuf>,

    /// Internal worker flag: the branch on `origin` the branch size compares
    /// with, instead of `origin/HEAD`
    #[arg(long, hide = true)]
    pub default_branch: Option<String>,

    /// Internal worker flag indicating the target repo directory for the PR
    /// and branch size workers
    #[arg(long, hide = true)]
    pub repo_dir: Option<PathBuf>,

    /// Internal worker flag: also count the PR's unresolved review threads
    #[arg(long, hide = true)]
    pub show_unresolved: bool,
}

impl Cli {
    /// Whether these arguments render the status line.
    ///
    /// They do not when they name a subcommand other than `bridge`, `--init`,
    /// `--toggle` or a background worker.
    pub fn renders_status_line(&self) -> bool {
        matches!(self.command, None | Some(Command::Bridge { .. }))
            && !self.init
            && !self.toggle
            && self.fetch_pr_cache.is_none()
            && self.fetch_cycle_usage.is_none()
            && self.fetch_branch_size.is_none()
    }
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Print the Cache Cost Report: spend by model and by Session, what the
    /// Prompt Cache saved against the No-Cache Price, the Prefix Loss Cost,
    /// and the Prefix Loss rate by Step Gap
    Report(ReportArgs),
    /// Experimental: render the status line with claude-powerline, which must
    /// be installed, for its look and feel in Copilot CLI
    Bridge {
        /// Path to a claude-powerline JSON configuration file
        /// [default: ~/.copilot/claude-powerline.json]
        #[arg(short, long, value_name = "FILE")]
        config: Option<PathBuf>,
    },
    /// Check the status-line setup
    Doctor {
        /// Path to TOML configuration file
        #[arg(short, long, value_name = "FILE")]
        config: Option<PathBuf>,
    },
}

#[derive(Args, Debug)]
pub struct ReportArgs {
    /// Report on the last N days (0 for all history)
    #[arg(long, value_name = "N", default_value_t = 30)]
    pub days: u32,

    /// List the N most expensive Sessions
    #[arg(long, value_name = "N", default_value_t = 15)]
    pub top: usize,

    /// Walk through the one Session whose id starts with PREFIX, Step by
    /// Step, instead of the last N days (ignores --days and --top)
    #[arg(long, value_name = "PREFIX")]
    pub session: Option<String>,

    /// With --session, list every Step, not only the first Step, the Prefix
    /// Losses, and the Steps after a Step Gap of 5 minutes or more or that
    /// cost $0.40 or more
    #[arg(long, requires = "session")]
    pub all_steps: bool,

    /// Copilot's session database, opened read-only [default: ~/.copilot/session-store.db]
    #[arg(long, value_name = "PATH")]
    pub db: Option<PathBuf>,
}
