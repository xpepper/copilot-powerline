# copilot-powerline: a linear code walkthrough

*2026-12-08T13:47:39Z by Showboat 0.6.1*
<!-- showboat-id: eba64905-145a-4b96-a6e4-f8c86cab5d92 -->

This walkthrough reads the source of `copilot-powerline` from the top down, in the order a single status line refresh executes it, then covers the background workers and the `report` subcommand that hang off the same binary.

Every code excerpt below is pulled live from the repository with `sed`, `grep` or `cat`, and every demo runs the release binary (`target/release/copilot-powerline`) against a throwaway `HOME`, so nothing touches your real `~/.copilot` or cache directory. Re-run it all with `uvx showboat verify walkthrough.md`.

## 1. The contract: JSON in, one line out

GitHub Copilot CLI runs the configured status line command on every **Refresh** (an event, or a timer tick). It pipes a JSON payload on stdin and paints whatever single line the command prints. Every Refresh is a fresh process, so the whole program is designed around three constraints from `AGENTS.md`:

- it must finish in well under 15 ms,
- it must never block on the network or spawn `git`/`gh` inline,
- it must survive any payload shape, including an empty one.

The source tree, with line counts:

```bash
wc -l src/*.rs src/segments/*.rs src/cache_report/*.rs | sort -k2
```

```output
     325 src/branch_size.rs
     202 src/cache_report/by_model.rs
     430 src/cache_report/by_session.rs
     317 src/cache_report/by_step_gap.rs
     280 src/cache_report/by_step.rs
      53 src/cache_report/columns.rs
     130 src/cache_report/figures.rs
     258 src/cache_report/mod.rs
     188 src/cache_report/one_hour_writes.rs
     915 src/cache_report/steps.rs
     398 src/cache_trend.rs
      98 src/cli.rs
    1164 src/config.rs
     394 src/cycle_usage.rs
     207 src/db.rs
    1505 src/events.rs
     366 src/flash.rs
     122 src/git.rs
     651 src/github.rs
     230 src/icons.rs
     126 src/idle.rs
     171 src/input.rs
     545 src/main.rs
      99 src/mode.rs
     110 src/month_spend.rs
     132 src/payload_log.rs
      59 src/renderer.rs
     374 src/segments/branch_size.rs
     246 src/segments/cache_expiry.rs
     354 src/segments/cache.rs
     171 src/segments/cycle_cost.rs
     171 src/segments/flash.rs
      58 src/segments/fusion.rs
      77 src/segments/mod.rs
     100 src/segments/model.rs
     158 src/segments/month_cost.rs
     460 src/segments/pr.rs
      88 src/segments/reasoning.rs
     335 src/segments/session_cost.rs
     141 src/segments/spend_format.rs
      44 src/segments/spend_total.rs
     135 src/segments/tokens.rs
     214 src/segments/tool_overhead.rs
      80 src/segments/total_tokens.rs
     167 src/spend.rs
     417 src/state.rs
     165 src/theme.rs
     195 src/utc.rs
     532 src/worker.rs
   14157 total
```

Most files are half tests: every module keeps its unit tests in a `mod tests` at the bottom, and `tests/*_wiring.rs` run the built binary end to end.

Here is the contract in action. The demos use the `plain` style, icon set and theme so the output has no ANSI escapes, and a fresh `HOME` each time:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
echo '{"context_window":{"current_context_tokens":120000,"displayed_context_limit":200000,"current_context_used_percentage":60,"total_input_tokens":300000,"total_cache_read_tokens":240000,"total_output_tokens":9000,"total_reasoning_tokens":2100},"ai_used":{"total_nano_aiu":500000000000}}' \
  | $B --style plain --icon-set plain --theme plain

```

```output
Tokens: 🔥 120k/200k (60%)  |  Session: $5.00  |  Month: $5.00  |  Cache: 80%  |  Think: 2.1k  |  Total: 309k
```

Seven default segments were asked for and six printed: `cache_expiry` hides itself unless the prompt cache has gone cold. Hiding by returning `None` is the norm for every segment, as we will see.

## 2. `main`: one binary, five jobs

`src/main.rs` declares every module, then `main()` decides which job this process is doing. The order matters: the hidden `--fetch-*` worker flags come first, because background workers are this same binary re-invoked, and they must return before any status line work starts.

```bash
sed -n '105,154p' src/main.rs
```

```output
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

    if let Some(Command::Report(args)) = cli.command {
        let db_path = args
            .db
            .or_else(db::default_db_path)
            .unwrap_or_else(|| PathBuf::from("session-store.db"));
        let report = match &args.session {
            Some(prefix) => cache_report::run_session(&db_path, prefix, args.all_steps),
            None => cache_report::run(&db_path, args.days, args.top, github::current_timestamp()),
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

    if cli.init {
        if let Err(message) = init_config(cli.config.as_deref()) {
            eprintln!("{message}");
            std::process::exit(1);
        }
        return;
    }
```

So one executable serves as:

1. **PR worker** (`--fetch-pr-cache`), **branch size worker** (`--fetch-branch-size`) and **cycle usage worker** (`--fetch-cycle-usage`): slow lookups run detached, covered in section 9.
2. **`report` subcommand**: the Cache Cost Report, section 11.
3. **`--init`**: write a default config.
4. **`--toggle`**: flip the display mode.
5. Otherwise, **render the status line**: the rest of `main`.

The flags themselves live in `src/cli.rs` (clap derive). The worker flags are `hide = true`, so `--help` shows only the user-facing ones, and `args_conflicts_with_subcommands` stops `report` from silently ignoring status line flags:

```bash
sed -n '4,13p;39,49p;66,72p' src/cli.rs
```

```output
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
    /// Internal worker flag to update the PR cache in the background
    #[arg(long, hide = true)]
    pub fetch_pr_cache: Option<PathBuf>,

    /// Internal worker flag to update the cycle usage cache in the background
    #[arg(long, hide = true)]
    pub fetch_cycle_usage: Option<PathBuf>,

    /// Internal worker flag to update the branch size cache in the background
    #[arg(long, hide = true)]
    pub fetch_branch_size: Option<PathBuf>,
#[derive(Subcommand, Debug)]
pub enum Command {
    /// Print the Cache Cost Report: spend by model and by Session, what the
    /// Prompt Cache saved against the No-Cache Price, the Prefix Loss Cost,
    /// and the Prefix Loss rate by Step Gap
    Report(ReportArgs),
}
```

```bash
target/release/copilot-powerline --help
```

```output
Customizable statusline for GitHub Copilot CLI

Usage: copilot-powerline [OPTIONS]
       copilot-powerline <COMMAND>

Commands:
  report  Print the Cache Cost Report: spend by model and by Session, what the Prompt Cache saved against the No-Cache Price, the Prefix Loss Cost, and the Prefix Loss rate by Step Gap
  help    Print this message or the help of the given subcommand(s)

Options:
  -c, --config <FILE>        Path to TOML configuration file
  -s, --style <STYLE>        Override the display style (minimal, powerline, capsule, plain)
  -t, --theme <THEME>        Override the color theme (colorblind, github, nord, tokyo-night, plain)
  -i, --icon-set <ICON_SET>  Override the icon set (plain, nerd, emoji)
      --init                 Write a default config to --config or ~/.copilot/powerline.toml (never overwrites)
      --toggle               Switch between full and compact mode (takes effect on the next refresh)
  -h, --help                 Print help
  -V, --version              Print version
```

## 3. Configuration

`src/config.rs` is the largest non-test module, but its shape is simple: one top-level `Config` with global presentation settings, two segment lists (full and compact), and one sub-struct per segment.

```bash
sed -n '84,100p;130,153p' src/config.rs
```

```output
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub style: Style,
    #[serde(default)]
    pub icon_set: IconSet,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub mode: DisplayMode,
    #[serde(default = "default_segments")]
    pub segments: Vec<String>,
    /// Segments shown in compact mode: the always-useful essentials, leaving
    /// diagnostic segments (cache, reasoning, totals) for full mode.
    #[serde(default = "default_compact_segments")]
    pub compact_segments: Vec<String>,
    #[serde(default)]
fn default_theme() -> String {
    "colorblind".to_string()
}

fn default_compact_segments() -> Vec<String> {
    vec![
        "tokens".to_string(),
        "session_cost".to_string(),
        "month_cost".to_string(),
        "cache_expiry".to_string(),
    ]
}

fn default_segments() -> Vec<String> {
    vec![
        "tokens".to_string(),
        "session_cost".to_string(),
        "month_cost".to_string(),
        "cache".to_string(),
        "reasoning".to_string(),
        "total_tokens".to_string(),
        "cache_expiry".to_string(),
    ]
}
```

Every field carries `#[serde(default...)]`, so a partial TOML file is valid and a missing file is the same as an empty one. Loading never fails: a missing, unreadable or malformed file silently falls back to `Config::default()`. A status line that crashes on a typo would leave the user with a blank bar.

```bash
sed -n '705,736p' src/config.rs
```

```output
impl Config {
    pub fn from_toml(content: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(content)
    }

    pub fn to_toml_string(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn segments_for(&self, mode: DisplayMode) -> &[String] {
        match mode {
            DisplayMode::Full => &self.segments,
            DisplayMode::Compact => &self.compact_segments,
        }
    }

    pub fn default_config_path() -> Option<PathBuf> {
        dirs::home_dir().map(|home| home.join(".copilot").join("powerline.toml"))
    }

    pub fn resolve_path(path: Option<&Path>) -> Option<PathBuf> {
        path.map(Path::to_path_buf)
            .or_else(Self::default_config_path)
    }

    pub fn load_from_file_or_default(path: Option<&Path>) -> Self {
        Self::resolve_path(path)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|content| Self::from_toml(&content).ok())
            .unwrap_or_default()
    }
}
```

`--init` serializes that same `Config::default()` back to TOML. `init_config` in `main.rs` opens the file with `create_new(true)`, which makes "never overwrite" atomic and refuses to follow a symlink planted at the target path:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
$B --init >/dev/null
$B --init 2>&1 | sed "s|$HOME|~|"
sed -n '1,12p' ~/.copilot/powerline.toml

```

```output
Config file already exists at ~/.copilot/powerline.toml
style = "minimal"
icon_set = "plain"
theme = "colorblind"
mode = "full"
segments = [
    "tokens",
    "session_cost",
    "month_cost",
    "cache",
    "reasoning",
    "total_tokens",
    "cache_expiry",
```

Back in `main`, CLI flags then override the file. One special case: the default theme is `colorblind`, and while it is still the default, `detect_copilot_theme` borrows the `theme` from Copilot's own `~/.copilot/settings.json`:

```bash
sed -n '156,173p' src/main.rs
```

```output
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
```

## 4. Display mode and `--toggle`

Users switch between the full and compact segment lists without editing the config. Since each Refresh is a new process, the choice has to live on disk. `src/mode.rs` stores it as a one-word file in the state directory, and deletes the file when the toggle lands back on the configured mode, so a stale override can never mask a later config edit:

```bash
sed -n '18,36p' src/mode.rs
```

```output
/// The mode to render: the toggled override if one exists, else the config's.
pub fn effective(path: &Path, configured: DisplayMode) -> DisplayMode {
    read_override(path).unwrap_or(configured)
}

/// Flips the effective mode and returns it. The override is only kept while
/// it differs from the configured mode, so it never masks later config edits.
pub fn toggle(path: &Path, configured: DisplayMode) -> std::io::Result<DisplayMode> {
    let next = effective(path, configured).toggled();
    if next == configured {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    } else {
        crate::state::write_private_atomic(path, next.as_str().as_bytes())?;
    }
    Ok(next)
}
```

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
P='{"context_window":{"current_context_tokens":1000,"displayed_context_limit":200000,"current_context_used_percentage":0.5,"total_input_tokens":5000,"total_cache_read_tokens":4000,"total_output_tokens":300},"ai_used":{"total_nano_aiu":1000000000}}'
run() { echo "$P" | $B -s plain -i plain -t plain; }
run
$B --toggle
run
$B --toggle
run

```

```output
Tokens: 1.0k/200k (0.5%)  |  Session: $0.01  |  Month: $0.01  |  Cache: 80%  |  Total: 5.3k
copilot-powerline: compact mode
Tokens: 1.0k/200k (0.5%)  |  Session: $0.01  |  Month: $0.01
copilot-powerline: full mode
Tokens: 1.0k/200k (0.5%)  |  Session: $0.01  |  Month: $0.01  |  Cache: 80%  |  Total: 5.3k
```

## 5. Reading the payload defensively

With the segment list and palette chosen, `main` reads stdin. `src/input.rs` models the payload with every field optional or defaulted, and `from_json` turns any parse error into `CopilotInput::default()` instead of a panic. Copilot's payload is not a documented API, so new, missing or `null` fields must all be harmless:

```bash
sed -n '1,16p;57,71p' src/input.rs
```

```output
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CopilotInput {
    pub session_id: Option<String>,
    /// The session's directory under Copilot's state dir, which holds its
    /// Event Log. `null` while the session has no id.
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub context_window: ContextWindow,
    #[serde(default)]
    pub ai_used: AiUsed,
    #[serde(default)]
    pub model: Option<ModelInfo>,
}
impl ContextWindow {
    /// Cumulative session tokens: `total_tokens`, or input plus output when
    /// the payload lacks it. Moves on every model call.
    pub fn session_tokens(&self) -> u64 {
        self.total_tokens.unwrap_or_else(|| {
            self.total_input_tokens.unwrap_or(0) + self.total_output_tokens.unwrap_or(0)
        })
    }
}

impl CopilotInput {
    pub fn from_json(json_str: &str) -> Self {
        serde_json::from_str(json_str).unwrap_or_default()
    }
}
```

The comment in `ContextWindow` records a finding worth keeping: `current_usage` sounds per-call but actually mirrors session totals, so it is not parsed. That is why the per-Step detectors in section 7 have to derive Step deltas themselves.

An empty payload, garbage, and an unknown field all still render:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
for payload in '' 'not json at all' '{"brand_new_field":{"x":1},"ai_used":{"total_nano_aiu":2500000000}}'; do
  printf '%s' "$payload" | $B -s plain -i plain -t plain
done

```

```output
Tokens: 0/0  |  Session: $0.00  |  Month: $0.00  |  Total: 0
Tokens: 0/0  |  Session: $0.00  |  Month: $0.00  |  Total: 0
Tokens: 0/0  |  Session: $0.03  |  Month: $0.03  |  Total: 0
```

## 6. Gather first, render second

The rest of `main` has two phases. First it gathers every piece of data the active segments need. Then a single loop formats each segment. Gathering is where the cost lives (disk, SQLite, subprocess spawns), so each lookup is gated on whether its segment would actually render. Each segment module exports its `NAME` and an `is_visible` (or `needs_*`) check built on one shared helper:

```bash
sed -n '18,23p' src/segments/mod.rs; echo ...; sed -n '10,16p' src/segments/pr.rs
```

```output
/// Whether `name` is one of the `segments` active for the current display
/// mode. Callers combine it with the segment's own flags to decide whether a
/// lookup that touches the disk, the database or the network is worth running.
pub fn is_listed(segments: &[String], name: &str) -> bool {
    segments.iter().any(|s| s == name)
}
...
/// Whether the segment will render, so callers can skip the PR lookup (a
/// disk cache read and a possible background `gh` refresh) when nothing
/// would show it.
pub fn is_visible(segments: &[String], config: &PrConfig) -> bool {
    config.enabled && is_listed(segments, NAME)
}

```

Here is how `main` uses those gates. The month query only runs when `month_cost` is visible, and the Event Log is read once if any of four segments needs it, then shared:

```bash
sed -n '263,278p;322,346p' src/main.rs
```

```output

    let other_nano = if month_cost::is_visible(&segments, &config.month_cost) {
        let session_id = input.session_id.as_deref();
        let query = || db::get_month_other_sessions_nano(&db_path, session_id);
        match session_id {
            Some(id) => month_spend::other_sessions_nano(
                &month_spend::snapshot_path(id),
                github::current_timestamp(),
                query,
            ),
            None => query(),
        }
    } else {
        0
    };
    let session_nano = input.ai_used.total_nano_aiu;

    // One read of the session's Event Log serves every segment that needs it.
    let fusion_wanted = config.fusion.enabled
        && segments::is_listed(&segments, fusion::NAME)
        && matches!(
            input.model.as_ref().and_then(|model| model.id.as_deref()),
            Some("auto" | "hydrafusion" | "hydrafusion-max")
        );
    let now = github::current_timestamp();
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
```

## 7. Memory between Refreshes: `src/state.rs`

A process that lives for a few milliseconds cannot remember anything, yet several segments need to compare "now" with "last Refresh". `src/state.rs` is the single place cross-Refresh files are made. Files go to the user's private cache directory (not the world-writable temp dir), are written atomically through a temp file plus `rename`, with mode `0600`, and session ids are hashed so an arbitrary id can never escape the directory:

```bash
sed -n '36,44p;56,92p' src/state.rs
```

```output
/// Base directory for state files. Prefers the user-private cache directory
/// (e.g. `~/.cache` on Linux, `~/Library/Caches` on macOS) over the shared
/// system temp dir, since the temp dir's predictable, world-writable path
/// would let another local user pre-create or race the state files.
pub fn base_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("copilot-powerline")
}
/// Writes `contents` to `path` with owner-only permissions, via a temp file
/// and rename so concurrent readers never see a partial write.
pub fn write_private_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }

    let tmp_path = path.with_extension(format!("tmp.{}", std::process::id()));
    {
        let mut file = File::create(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(contents)?;
        file.flush()?;
    }

    fs::rename(&tmp_path, path)
}

/// 16-hex-digit hash of a session id, so it can name a file or appear in a
/// log without exposing the id. Stable across refreshes of one build, not
/// guaranteed across Rust versions (state files are short-lived caches).
pub fn session_hash(session_id: &str) -> String {
    let mut hasher = DefaultHasher::new();
    session_id.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Path of a per-session state file, e.g. `spend_<hash>.json`. The session id
/// is hashed so arbitrary ids can never escape the state directory.
pub fn session_file(kind: &str, session_id: &str) -> PathBuf {
    debug_assert_prunable(kind);
    base_dir().join(format!("{kind}_{}.json", session_hash(session_id)))
}
```

The core helper is `update_snapshot`: load the previous value, let a pure `assess` function compute the next one, and write only if it changed. Write failures are ignored on purpose, so a read-only cache directory degrades a segment instead of breaking the line:

```bash
sed -n '111,129p' src/state.rs
```

```output
/// Loads the snapshot at `path` (if readable), lets `assess` derive the next
/// one, and persists it only when it changed. Write failures are ignored: the
/// status line must render even when the cache dir is read-only.
pub fn update_snapshot<T>(path: &Path, assess: impl FnOnce(Option<T>) -> T) -> T
where
    T: Serialize + DeserializeOwned + PartialEq + Clone,
{
    let prev = fs::read_to_string(path)
        .ok()
        .and_then(|content| serde_json::from_str(&content).ok());
    let next = assess(prev.clone());

    if prev.as_ref() != Some(&next)
        && let Ok(json) = serde_json::to_string(&next)
    {
        let _ = write_private_atomic(path, json.as_bytes());
    }
    next
}
```

Four modules are built on this pattern, each a pure `assess(prev, current...) -> Snapshot` plus a thin wrapper, which keeps the decision logic unit-testable without touching disk:

| Module | Kind | What it derives |
|---|---|---|
| `src/idle.rs` | `idle_<hash>.json` | seconds since the session token counter last moved (Idle Time) |
| `src/cache_trend.rs` | `cache_<hash>.json` | the latest Step's cache hit rate vs the session average, and the latest large Cache Miss |
| `src/spend.rs` | `spend_<hash>.json` | a Spend Spike: a Step that cost far more per token than average |
| `src/month_spend.rs` | `month_<hash>.json` | a 60-second cache of the month SQL query (section 8) |

`cache_trend::assess` shows the technique. The payload only has cumulative totals, so a Step is the difference between this Refresh and the snapshot. Identical counters return `prev` unchanged, so timer-driven Refreshes between Steps don't make the arrow flicker, and counters that went backwards (a new session reusing the id) reset the baseline:

```bash
sed -n '60,110p' src/cache_trend.rs
```

```output
pub fn assess(
    prev: Option<Snapshot>,
    input_tokens: u64,
    cache_read_tokens: u64,
    now: u64,
    miss_min_tokens: u64,
) -> Snapshot {
    let baseline = |trend, last_miss| Snapshot {
        input_tokens,
        cache_read_tokens,
        trend,
        last_miss,
    };

    let Some(prev) = prev else {
        return baseline(None, None);
    };
    if input_tokens == prev.input_tokens && cache_read_tokens == prev.cache_read_tokens {
        return prev;
    }
    if input_tokens <= prev.input_tokens
        || cache_read_tokens < prev.cache_read_tokens
        || prev.input_tokens == 0
    {
        return baseline(None, None);
    }

    let step_input = input_tokens - prev.input_tokens;
    let step_read = cache_read_tokens - prev.cache_read_tokens;

    let uncached = step_input.saturating_sub(step_read);
    let last_miss = if uncached > 0 && uncached >= miss_min_tokens {
        Some(Miss {
            tokens: uncached,
            at: now,
        })
    } else {
        prev.last_miss
    };

    let pct = |read: u64, input: u64| read as f64 / input as f64 * 100.0;
    let delta = pct(step_read, step_input) - pct(prev.cache_read_tokens, prev.input_tokens);
    let trend = if delta > TREND_TOLERANCE_PCT {
        Some(Trend::Up)
    } else if delta < -TREND_TOLERANCE_PCT {
        Some(Trend::Down)
    } else {
        None
    };
    baseline(trend, last_miss)
}
```

Three Refreshes of one session show these detectors at work. The first sets the baselines. The second is a Step of 100k input tokens with only 10k read from cache (a 10% hit rate against a 90% session average) that also cost $2.50 against a $1.00 average for a similar token count. The third is a timer Refresh with identical counters, which keeps the verdicts on screen. `spike_alert` is opt-in, so a small config enables it:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
mkdir -p "$HOME/.copilot"
printf 'segments = ["session_cost", "cache"]\n[session_cost]\nspike_alert = true\n' > "$HOME/.copilot/powerline.toml"
refresh() { # input_tokens cache_read nano_aiu total_tokens
  printf '{"session_id":"demo","context_window":{"total_input_tokens":%s,"total_cache_read_tokens":%s,"total_tokens":%s},"ai_used":{"total_nano_aiu":%s}}' "$1" "$2" "$4" "$3" \
    | $B -s plain -i plain -t plain
}
refresh 100000  90000 100000000000 110000
refresh 200000 100000 350000000000 220000
refresh 200000 100000 350000000000 220000
echo "--- state files:"
ls "$(find "$HOME" -type d -name copilot-powerline)" | sed -E 's/_[0-9a-f]{16}/_<hash>/'

```

```output
Session: $1.00  |  Cache: 90%
Session: 📈 $3.50  |  Cache: 50% ↓ · miss 90k
Session: 📈 $3.50  |  Cache: 50% ↓ · miss 90k
--- state files:
cache_<hash>.json
last_prune
spend_<hash>.json
```

`📈` is the spike icon, `↓` the Cache Trend arrow, and `miss 90k` the remembered Cache Miss, kept for `miss_visible_seconds` (5 minutes by default) because the cumulative rate would otherwise bury it.

State files would pile up forever, so the very last line of `main` calls `state::prune_if_due`. It costs one `stat` of a marker file per Refresh and only scans the directory once a day, deleting files of known kinds (by exact `<kind>_<16 hex>` name) untouched for 30 days:

```bash
sed -n '174,199p' src/state.rs
```

```output
/// Prunes `dir` about once per `PRUNE_INTERVAL`, tracked by the mtime of a
/// marker file, so the common case costs a single `stat`. Refreshes that
/// overlap at the moment the marker goes stale may each scan once; the scan
/// is idempotent, so that is cheaper than a lock needing stale-lock handling.
/// Only ever call it with the state directory.
pub fn prune_if_due(dir: &Path, now: SystemTime) {
    let marker = dir.join(PRUNE_MARKER);
    let recently_pruned = fs::metadata(&marker)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            now.duration_since(modified)
                .is_ok_and(|age| age < PRUNE_INTERVAL)
        });
    if recently_pruned {
        return;
    }

    // Stamp before scanning, and skip the scan when stamping fails, so an
    // unwritable directory is not rescanned on every refresh.
    if File::create(&marker)
        .and_then(|file| file.set_modified(now))
        .is_ok()
    {
        prune_stale(dir, now);
    }
}
```

## 8. Month Spend: read-only SQLite

Session Spend comes straight from the payload (`ai_used.total_nano_aiu`). Month Spend also needs every *other* session this month, which only Copilot's own database, `~/.copilot/session-store.db`, knows. `src/db.rs` opens it with the flags `AGENTS.md` makes non-negotiable: read-only, and a 500 ms busy timeout so a write lock held by Copilot can never hang the status line. Every failure collapses to `0`:

```bash
sed -n '9,44p' src/db.rs
```

```output
/// Opens Copilot's database read-only, waiting at most 500 ms for a lock
/// that Copilot holds while it writes.
fn open_read_only(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    Ok(conn)
}

pub fn get_month_other_sessions_nano(db_path: &Path, session_id: Option<&str>) -> u64 {
    if !db_path.exists() {
        return 0;
    }

    let Ok(conn) = open_read_only(db_path) else {
        return 0;
    };

    let sess_id = session_id.unwrap_or("");
    let query = "
        SELECT COALESCE(SUM(total_nano_aiu), 0)
        FROM assistant_usage_events
        WHERE session_id != ?1 AND created_at >= strftime('%Y-%m-01', 'now')
    ";

    let mut stmt = match conn.prepare(query) {
        Ok(s) => s,
        Err(_) => return 0,
    };

    stmt.query_row([sess_id], |row| row.get::<_, i64>(0))
        .map(|val| val.max(0) as u64)
        .unwrap_or(0)
}
```

That table has no index on `created_at`, so the query is a full scan that used to dominate Refresh time on long histories. `src/month_spend.rs` wraps it in a per-session snapshot reused for 60 seconds. Other sessions' spend rarely changes while you work in this one, and this session's spend comes live from the payload anyway:

```bash
sed -n '21,30p' src/month_spend.rs
```

```output
/// Keeps `prev` while it is younger than the TTL, otherwise runs `query`.
pub fn assess(prev: Option<Snapshot>, now: u64, query: impl FnOnce() -> u64) -> Snapshot {
    match prev {
        Some(prev) if now >= prev.fetched_at && now - prev.fetched_at < TTL_SECS => prev,
        _ => Snapshot {
            nano_aiu: query(),
            fetched_at: now,
        },
    }
}
```

A demo with a hand-made database: $12 spent by another session this month, $40 by a session last year (outside the month), and $5 in the current session, which the query excludes by id because the payload already counts it. Month shows $12 + $5:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
mkdir -p "$HOME/.copilot"
sqlite3 "$HOME/.copilot/session-store.db" <<'SQL'
CREATE TABLE assistant_usage_events (session_id TEXT, total_nano_aiu INTEGER, created_at TEXT);
INSERT INTO assistant_usage_events VALUES
  ('other',   1200000000000, datetime('now')),
  ('old',     4000000000000, '2000-01-01 00:00:00'),
  ('current',  500000000000, datetime('now'));
SQL
echo '{"session_id":"current","ai_used":{"total_nano_aiu":500000000000}}' \
  | $B -s plain -i plain -t plain

```

```output
Tokens: 0/0  |  Session: $5.00  |  Month: $17.00  |  Total: 0
```

## 9. The Event Log: `src/events.rs`

The payload has session totals but nothing per Step: no timestamps, no model per call, no tool sizes, no cache expiry. Copilot does write all of that to an internal, undocumented `events.jsonl` in the session directory, which the payload names as `transcript_path`. `src/events.rs` (the biggest module) reads it, under three rules spelled out in its header:

```bash
sed -n '1,12p' src/events.rs
```

```output
//! Reads Copilot CLI's event log (`events.jsonl`) for what the status line
//! payload does not carry.
//!
//! The file is internal and undocumented, so every read fails quietly: a
//! missing or unreadable file, or a line in an unexpected shape, is skipped
//! and the segment that needed it simply hides.
//!
//! Each Refresh reads only what the log has beyond the point the last one
//! stopped at, and folds it into a per-session [`Summary`]. Without a usable
//! saved summary, or when more than [`WINDOW`] bytes are new, it reads the
//! last [`WINDOW`] bytes into a new one, so no Refresh reads more than that
//! however much the log has grown.
```

The log grows for the life of a session and can reach many megabytes, so re-parsing it on every Refresh would blow the time budget. Instead, a per-session `Summary` is saved with the byte `offset` where the last Refresh stopped, plus a `fingerprint` hash of the 256 bytes before it, to tell a log that only grew from one that was rewritten:

```bash
sed -n '371,397p' src/events.rs
```

```output
/// What the status line has made of a Session's Event Log so far. One is
/// saved per Session between Refreshes.
///
/// A new consumer adds a `#[serde(default)]` field here and updates
/// `Summary::fold` (or bumps `VERSION` when older saved summaries must not
/// be read).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// `VERSION` when it was written.
    #[serde(default)]
    version: u32,
    /// Where the last Refresh stopped reading: the first byte it has not
    /// read, which is the start of a line or the end of the log.
    #[serde(default)]
    offset: u64,
    /// Hash of the bytes just before `offset`.
    #[serde(default)]
    fingerprint: u64,
    /// The latest main-agent Usage Record that has a tool count.
    pub usage: Option<UsageRecord>,
    /// The main events that ended within the kept window of time, with the
    /// Step before them.
    #[serde(default)]
    pub recent: RecentEvents,
    #[serde(default)]
    pub fusion: FusionState,
}
```

`update` decides where to start. A saved summary is trusted only if its offset sits inside the last `WINDOW` (4 MiB) and the fingerprint still matches; otherwise it starts fresh from the last 4 MiB. It then drops a cut-off first line, and leaves an unterminated last line for the next Refresh, since Copilot may be mid-write:

```bash
sed -n '473,530p' src/events.rs
```

```output
fn update(
    saved: Option<Summary>,
    file: &mut File,
    len: u64,
    now: u64,
    visible_seconds: u64,
) -> Summary {
    let window_start = len.saturating_sub(WINDOW);
    let (mut summary, mut from) = match saved {
        // More than a window can arrive between two Refreshes of a Session
        // whose segments were hidden. What the skipped part held is unknown,
        // so the log is then read like a first time.
        Some(saved)
            if (window_start..=len).contains(&saved.offset)
                && fingerprint(file, saved.offset) == saved.fingerprint =>
        {
            let from = saved.offset;
            (saved, from)
        }
        _ => (
            Summary {
                version: VERSION,
                ..Default::default()
            },
            window_start,
        ),
    };

    // Begin one byte early: when that byte is a newline, `from` starts a line.
    let start = from.saturating_sub(1);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return summary;
    }
    let mut body = bytes.as_slice();
    if from > 0 {
        // `from` can sit inside a line. Drop its cut-off beginning, or wait
        // for the rest of it when nothing whole follows.
        let Some(line_end) = body.iter().position(|&b| b == b'\n') else {
            return summary;
        };
        body = &body[line_end + 1..];
        from = start + line_end as u64 + 1;
    }

    // A last line without its newline is still being written, so it waits
    // for the next Refresh.
    let whole = body
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |end| end as u64 + 1);
    for line in body[..whole as usize].split(|&b| b == b'\n') {
        summary.fold(line, now, visible_seconds);
    }
    summary.recent.expire(now, visible_seconds);
    summary.stopped_at(file, from + whole);
    summary
}
```

Parsing every line as JSON would be wasteful when most lines are irrelevant. Copilot always writes `type` as the first field, so `kind` reads it with a byte-prefix match and only falls back to a real parse for an unusual line:

```bash
sed -n '546,561p' src/events.rs
```

```output
/// An Event Log line that starts with its type field, as Copilot CLI writes
/// every one.
const TYPE_FIRST: &[u8] = br#"{"type":""#;

/// The type of the event on `line`. Copilot CLI writes it as the first field,
/// which is matched without parsing; any other line is parsed for its
/// top-level `type` field.
fn kind(line: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(after) = line.strip_prefix(TYPE_FIRST) {
        let kind = std::str::from_utf8(after).ok()?.split('"').next()?;
        return Some(Cow::Borrowed(kind));
    }
    serde_json::from_slice::<Typed>(line)
        .ok()
        .map(|typed| typed.kind)
}
```

`Summary::fold` routes each line by kind. Usage Records of the main agent (no `agentId`) become `Step`s in a `RecentEvents` window of the last `flash.visible_seconds`, which always keeps the Step just before the window, because explaining a Cache Miss means comparing with the Step before it. Compactions join the same window, and Fusion events feed a small state machine for the `fusion` segment:

```bash
sed -n '399,424p' src/events.rs
```

```output
impl Summary {
    /// Folds one whole line of the Event Log into the summary.
    fn fold(&mut self, line: &[u8], now: u64, visible_seconds: u64) {
        match kind(line).as_deref() {
            Some("session.usage_record") => {
                if let Some(usage) = main_agent_usage(line) {
                    self.usage = Some(usage);
                }
                if let Some(step) = main_step(line) {
                    self.recent
                        .push(MainEvent::Step(step), now, visible_seconds);
                }
                self.fusion.fold(line);
            }
            Some("session.compaction_complete") => {
                if let Some(done) = main_compaction(line) {
                    self.recent
                        .push(MainEvent::Compaction(done), now, visible_seconds);
                }
            }
            Some(event_kind) if is_fusion_routing_event(event_kind) => {
                self.fusion.fold(line);
            }
            _ => {}
        }
    }
```

### What the Event Log feeds

Four consumers read that one `Summary`:

- **`tool_overhead`**: `summary.usage.tool_tokens`, the size of the tool definitions sent with every request.
- **`flash`**: `src/flash.rs` scans `recent` for the most expensive Step that sent at least `min_tokens` uncached tokens, or else a compaction, and guesses why by comparing the Step with its predecessor, most certain cause first:

```bash
sed -n '110,130p' src/flash.rs
```

```output
/// The first cause that applies when nothing was compacted, in order of how
/// surely it empties the cache.
fn cause_of(step: &Step, previous: &Step) -> Option<Cause> {
    let started_ms = step.ended_ms.saturating_sub(step.duration_ms);
    let expired = previous
        .cache_expires_ms
        .is_some_and(|expires| started_ms > expires);
    if step.model != previous.model {
        Some(Cause::ModelSwitch)
    } else if expired {
        Some(Cause::Idle {
            seconds: started_ms.saturating_sub(previous.ended_ms) / 1_000,
        })
    } else if (step.tool_tokens, step.available_tools)
        != (previous.tool_tokens, previous.available_tools)
    {
        Some(Cause::ToolsChanged)
    } else {
        None
    }
}
```

- **`cache_expiry`**: the Long-Break Reminder. It fires once the `cacheExpiresAt` that Copilot reported for the latest main-agent Step is in the past, so it knows the cache is cold rather than guessing from a fixed TTL (Claude and GPT caches expire at different times).
- **`fusion`**: the routing decision of Copilot's `auto`/Fusion models.

A demo session log with two main-agent Steps on the same model: the first ended ten minutes ago and its cache expired five minutes ago, the second started 8 seconds ago and had to write 159k tokens back to the cache. The line also shows the tool definitions as a share of the context window:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
ts() { date -u -r "$1" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "@$1" +%Y-%m-%dT%H:%M:%SZ; }
now=$(date +%s)
step() { # ended expires input cache_read cache_write
  printf '{"type":"session.usage_record","timestamp":"%s","data":{"usage":{"model":"claude-sonnet-4.5","duration":3000,"inputTokens":%s,"cacheReadTokens":%s,"cacheWriteTokens":%s,"cacheExpiresAt":"%s","toolTokenCount":15000,"availableToolCount":40,"copilotUsage":{"tokenDetails":[{"tokenType":"input","tokenCount":1000,"costPerBatch":300000,"batchSize":1},{"tokenType":"cache_write","tokenCount":%s,"costPerBatch":375000,"batchSize":1}]}}}}\n' \
    "$(ts "$1")" "$3" "$4" "$5" "$(ts "$2")" "$5"
}
dir="$HOME/.copilot/session-state/demo"; mkdir -p "$dir" "$HOME/.copilot"
step $((now-600)) $((now-300)) 150000 140000  10000 >  "$dir/events.jsonl"
step $((now-5))   $((now+295)) 160000      0 159000 >> "$dir/events.jsonl"
printf 'segments = ["tool_overhead", "flash"]\n' > "$HOME/.copilot/powerline.toml"
printf '{"session_id":"demo","transcript_path":"%s","context_window":{"displayed_context_limit":200000}}' "$dir" \
  | $B -s plain -i plain -t plain
echo "--- log size vs saved offset:"
wc -c < "$dir/events.jsonl" | tr -d ' '
cat "$(find "$HOME" -name 'events_*.json')" | grep -o '"offset":[0-9]*'

```

```output
Tools: 15k (8%)  |  Flash: wrote 160k · $0.60 · idle 9m
--- log size vs saved offset:
959
"offset":959
```

`wrote 160k` (not `re-read`) because the Step wrote to the cache; `$0.60` is the price of its input and cache-write tokens from the record's `tokenDetails`; `idle 9m` is the gap from the previous Step's end to this one's start, the cause because the previous cache had expired by then. The saved offset equals the log size, so the next Refresh reads zero bytes unless Copilot appends something.

The Long-Break Reminder in action: one Step whose cache expired 100 seconds ago, on a 120k context (it stays quiet under `min_tokens`, 50k by default, where re-reading is cheap):

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
ts() { date -u -r "$1" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "@$1" +%Y-%m-%dT%H:%M:%SZ; }
now=$(date +%s)
dir="$HOME/.copilot/session-state/demo"; mkdir -p "$dir"
printf '{"type":"session.usage_record","timestamp":"%s","data":{"usage":{"model":"claude-sonnet-4.5","inputTokens":120000,"cacheExpiresAt":"%s","toolTokenCount":15000}}}\n' \
  "$(ts $((now-400)))" "$(ts $((now-100)))" > "$dir/events.jsonl"
printf '{"session_id":"demo","transcript_path":"%s","context_window":{"current_context_tokens":120000,"displayed_context_limit":200000,"total_tokens":130000}}' "$dir" \
  | $B -s plain -i plain -t plain

```

```output
Tokens: 🔥 120k/200k  |  Session: $0.00  |  Month: $0.00  |  Total: 130k  |  Idle: 0s · cache cold
```

Note the `0s`: the idle time comes from `src/idle.rs`, the time since *this status line* saw the session token counter move, and this is its first Refresh. In real use Copilot keeps refreshing on its timer (`statusLine.refreshInterval`), so the number grows while you are away. Its rendering is in `src/segments/cache_expiry.rs`:

```bash
sed -n '24,42p' src/segments/cache_expiry.rs
```

```output
pub fn render_cache_expiry_segment(
    ctx: &ContextWindow,
    idle_seconds: Option<u64>,
    cache_expires_ms: Option<u64>,
    now: u64,
    config: &CacheExpiryConfig,
    icon_set: IconSet,
    palette: &Palette,
) -> Option<String> {
    let idle = idle_seconds?;
    let expired = cache_expires_ms? <= now.saturating_mul(1_000);
    if !config.enabled || !expired {
        return None;
    }

    let context_tokens = ctx.current_context_tokens.unwrap_or(0);
    if context_tokens < config.min_tokens {
        return None;
    }
```

## 10. Slow lookups: detached background workers

Three segments need data that costs real time: `pr` (`gh pr view`, a network call), `cycle_cost` (`gh api /copilot_internal/user`, about a second) and `branch_size` (`git diff`). None of them may block a Refresh. They all share one pattern from `src/worker.rs`: **read a disk cache, and if it is stale, re-launch this binary detached with a hidden `--fetch-*` flag to refresh it for a later Refresh**.

First, the Refresh never even spawns `git` to learn the branch. `src/git.rs` walks up to `.git` and reads `HEAD` as a file (following `gitdir:` files for worktrees):

```bash
sed -n '12,25p' src/git.rs
```

```output
/// Reads `HEAD` without spawning a subprocess.
pub fn read_head(start_path: &Path) -> Option<Head> {
    let (_, git_dir) = find_git_dir(start_path)?;
    let content = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let line = content.trim();

    if let Some(branch) = line.strip_prefix("ref: refs/heads/") {
        Some(Head::Branch(branch.to_string()))
    } else if line.len() >= 7 {
        Some(Head::Detached(line[..7].to_string()))
    } else {
        None
    }
}
```

The hot-path side of the pattern returns whatever is cached, fresh or stale, and at most kicks off a refresh:

```bash
sed -n '128,158p' src/worker.rs
```

```output
/// Reads the cache entry at `cache_path` and, when it is missing or
/// `cache_ttl_seconds` old, starts a refresh through `spawn_refresh` (see
/// `refresh_if_stale`). Never waits for the refresh: returns whatever was
/// cached.
pub fn read_cache_refreshing<E: Timestamped>(
    cache_path: &Path,
    cache_ttl_seconds: u64,
    now: u64,
    spawn_refresh: impl FnOnce(&Path),
) -> Option<E> {
    let entry: Option<E> = read_cache(cache_path);
    let cached_at = entry.as_ref().map(Timestamped::cached_at);
    refresh_if_stale(cache_path, cached_at, cache_ttl_seconds, now, spawn_refresh);
    entry
}

/// Starts a background refresh of `cache_path` through `spawn_refresh` when
/// the cache, written at `cached_at`, is missing or `cache_ttl_seconds` old. At
/// most one refresh starts per throttle window.
fn refresh_if_stale(
    cache_path: &Path,
    cached_at: Option<u64>,
    cache_ttl_seconds: u64,
    now: u64,
    spawn_refresh: impl FnOnce(&Path),
) {
    let fresh = cached_at.is_some_and(|at| now.saturating_sub(at) < cache_ttl_seconds);
    if !fresh && try_claim_spawn(cache_path, now, THROTTLE_SECONDS) {
        spawn_refresh(cache_path);
    }
}
```

Many Refreshes can fire close together, so `try_claim_spawn` makes sure only one worker starts per cache file per 15-second `THROTTLE_SECONDS` window. The claim is a separate `.lock` file created with `create_new` (atomic: exactly one racer wins), judged by its mtime. A stale lock left by a crashed worker is reclaimed under a second short-lived guard file, so two processes can't both delete and recreate it:

```bash
sed -n '172,210p' src/worker.rs
```

```output
/// Atomically claims the right to spawn a background refresh for
/// `cache_path`. Returns true if this call won the claim, false if another
/// process already holds a live claim (or won a concurrent race for a new
/// one). The claim never reads or writes the cache entry, so a losing (or
/// failing) refresh attempt can never mark stale cached data as fresh.
pub fn try_claim_spawn(cache_path: &Path, now: u64, throttle_seconds: u64) -> bool {
    if should_throttle_spawn(cache_path, now, throttle_seconds) {
        return false;
    }

    let lock_path = lock_file_path(cache_path);
    if let Some(parent) = lock_path.parent() {
        let _ = crate::state::ensure_private_dir(parent);
    }

    if create_lock(&lock_path) {
        return true;
    }

    // A lock exists and looked stale (its throttle window expired, or a
    // crashed worker left it behind). Only the holder of a short-lived reclaim
    // guard may delete it, and it re-checks staleness under the guard, so a
    // lock freshly created by a concurrent claimer is never removed.
    let guard_path = lock_path.with_extension("lock.reclaim");
    if !create_lock(&guard_path) {
        if !is_lock_fresh(&guard_path, now, throttle_seconds) {
            // A crashed reclaimer left its guard behind; clear it so a
            // later refresh can reclaim.
            let _ = fs::remove_file(&guard_path);
        }
        return false;
    }
    let won = !is_lock_fresh(&lock_path, now, throttle_seconds) && {
        let _ = fs::remove_file(&lock_path);
        create_lock(&lock_path)
    };
    let _ = fs::remove_file(&guard_path);
    won
}
```

The worker itself is spawned with all stdio set to null, so it never holds Copilot's pipe open, and any external command it runs is killed after `WORKER_TIMEOUT` (10 s). A compile-time assertion keeps that timeout below the throttle window, so a hung `gh` can never overlap the next worker:

```bash
sed -n '14,21p;53,64p' src/worker.rs
```

```output
/// Minimum time between two background refreshes of one cache, even while
/// they keep failing.
pub const THROTTLE_SECONDS: u64 = 15;

/// How long a worker's external command may run. Shorter than the refresh
/// throttle, so a hung call is killed before the next worker can start.
pub const WORKER_TIMEOUT: Duration = Duration::from_secs(10);
const _: () = assert!(WORKER_TIMEOUT.as_secs() < THROTTLE_SECONDS);
/// Re-invokes this binary with `args` as a detached worker. Its stdio is
/// null, so it never holds the status line's pipes open.
pub fn spawn_detached(args: &[&OsStr]) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}
```

The whole cycle, with `branch_size` in a throwaway repository: a `feature` branch with one committed file (3 lines) and one uncommitted edit. The first Refresh finds no cache, prints nothing for the segment and spawns the worker. A second later, the worker has written the cache and the next Refresh shows it:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
repo="$HOME/repo"; mkdir -p "$repo" "$HOME/.copilot"
git -C "$repo" init -q -b main
git -C "$repo" -c user.name=demo -c user.email=demo@example.com commit -q --allow-empty -m base
git -C "$repo" update-ref refs/remotes/origin/main HEAD
git -C "$repo" switch -q -c feature
printf 'a\nb\nc\n' > "$repo/notes.txt"
git -C "$repo" add notes.txt
git -C "$repo" -c user.name=demo -c user.email=demo@example.com commit -q -m notes
printf 'a\nB\nc\n' > "$repo/notes.txt"
printf 'segments = ["branch_size"]\n[branch_size]\ndefault_branch = "main"\n' > "$HOME/.copilot/powerline.toml"
cd "$repo"
refresh() { echo '{}' | $B -s plain -i plain -t plain; }
echo "refresh 1: [$(refresh)]"
sleep 1
echo "refresh 2: [$(refresh)]"
echo "--- cache files:"
ls "$(find "$HOME" -type d -name copilot-powerline)" | sed -E 's/_[0-9a-f]{16}/_<hash>/'
```

```output
refresh 1: []
refresh 2: [+3 -0 · 1 file vs main · +1 -1 uncommitted]
--- cache files:
branch_size_<hash>.json
branch_size_<hash>.lock
last_prune
```

The `.lock` stays behind on purpose: its mtime is what holds the throttle for the rest of the window.

The worker side of `pr` (`src/github.rs`) adds two robustness rules. A failed `gh pr view` keeps the last known PR rather than hiding the segment on a transient network error, and the extra GraphQL call that counts Unresolved Threads only runs when `show_unresolved` is on:

```bash
sed -n '192,204p;220,260p' src/github.rs
```

```output
/// The cache entry a refresh produces. A failed `gh pr view` keeps the last
/// known PR (backing off for `cache_ttl_seconds`) instead of hiding the
/// segment on a transient error.
fn entry_from(
    pr: Option<PullRequestInfo>,
    previous: Option<&PrCacheEntry>,
    now: u64,
) -> PrCacheEntry {
    PrCacheEntry {
        timestamp: now,
        pr: pr.or_else(|| previous.and_then(|p| p.pr.clone())),
    }
}
pub fn fetch_and_write_pr_cache(repo_dir: &Path, cache_path: &Path, show_unresolved: bool) {
    let deadline = Deadline::start();

    let output = output_with_timeout(
        Command::new("gh")
            .args([
                "pr",
                "view",
                "--json",
                "number,url,state,isDraft,reviewDecision,latestReviews",
            ])
            .current_dir(repo_dir),
        deadline.remaining(),
    );

    let view = output
        .filter(|out| out.status.success())
        .and_then(|out| parse_pr_view(&out.stdout));

    let entry = match view {
        Some(mut view) => {
            if view.open && show_unresolved {
                view.pr.unresolved_threads =
                    fetch_unresolved_threads(repo_dir, &view.pr.url, deadline.remaining()).or_else(
                        || {
                            let previous: Option<PrCacheEntry> =
                                crate::worker::read_cache(cache_path);
                            known_threads(previous.as_ref(), &view.pr.url)
                        },
                    );
            }
            entry_from(Some(view.pr), None, current_timestamp())
        }
        None => {
            let previous: Option<PrCacheEntry> = crate::worker::read_cache(cache_path);
            entry_from(None, previous.as_ref(), current_timestamp())
        }
    };

    write_cache(cache_path, &entry);
}
```

Because that cache file is on disk, a local process could tamper with it. The `pr` segment therefore checks the URL before splicing it into an OSC 8 terminal hyperlink escape (`src/segments/pr.rs`):

```bash
sed -n '17,36p' src/segments/pr.rs
```

```output
/// Returns true if `url` is safe to splice into a raw terminal escape
/// sequence: a `https://github.com` URL containing no control characters.
///
/// The URL comes from an on-disk cache (see `github::PrCacheEntry`) that a
/// local writer could tamper with, so it must never be trusted verbatim when
/// building an OSC 8 hyperlink.
fn is_safe_github_url(url: &str) -> bool {
    if url.contains(|c: char| c.is_control()) {
        return false;
    }

    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };

    rest == "github.com"
        || rest.starts_with("github.com/")
        || rest == "www.github.com"
        || rest.starts_with("www.github.com/")
}
```

## 11. Rendering the line

With all data gathered (and the optional payload log written, section 12), `main` walks the active segment names in the user's order. Each arm calls a pure `render_*_segment` function that returns `Option<String>`: `None` hides the segment, and unknown names are ignored, so a typo in the config cannot break the line:

```bash
sed -n '391,415p' src/main.rs; echo '    ...'; sed -n '536,545p' src/main.rs
```

```output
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
                    session_nano,
                    spend_spike,
                    &config.session_cost,
                    config.icon_set,
                    &palette,
                ) {
                    rendered_segments.push(s);
                }
            }
    ...
            }
            _ => {}
        }
    }

    let output = render_segments(&rendered_segments, config.style, &palette);
    println!("{output}");

    state::prune_if_due(&state::base_dir(), std::time::SystemTime::now());
}
```

A segment renderer takes its data, its own config section, the icon set and the palette. `tokens` is typical: it formats counts compactly (`1.2k`, `120k`, `1.5M`), and turns red with an alert icon above a threshold:

```bash
sed -n '8,23p;46,72p' src/segments/tokens.rs
```

```output
pub fn format_tokens(n: Option<u64>) -> String {
    let count = match n {
        Some(v) if v > 0 => v,
        _ => return "0".to_string(),
    };

    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 10_000 {
        format!("{:.0}k", count as f64 / 1_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}
    let is_alert = curr_tokens > config.alert_threshold;
    let (alert_icon, curr_styled) = if is_alert {
        (
            config.alert_icon.as_str(),
            format!("{}{}{}", palette.tokens_alert, tok_curr_str, r),
        )
    } else {
        (
            "",
            format!("{}{}{}", palette.tokens_normal, tok_curr_str, r),
        )
    };

    let max_styled = format!("{}{}{}", d, tok_max_str, r);
    let pct_styled = if config.show_percentage {
        pct.map(|p| format!(" ({}{}%{})", d, p, r))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let icon = crate::icons::tokens_icon(icon_set, config.prefix.as_deref());

    Some(format!(
        "{}{}{} {}{}/{}{}",
        lbl, icon, r, alert_icon, curr_styled, max_styled, pct_styled
    ))
```

Money is the one place where the formatting is subtle, so it is shared in `src/segments/spend_format.rs`. Copilot bills in nano AIU (1 AI Credit = 1e9 nano AIU = USD 0.01). A non-zero amount that would round to `$0.00` shows as `<$0.01`, and the `alert_above_usd` check compares the *displayed* precision so the alert never contradicts the number on screen:

```bash
sed -n '22,46p' src/segments/spend_format.rs
```

```output
/// `usd` as text: `currency_symbol`, then the amount with `decimal_places`
/// decimals, e.g. `$12.30`. An amount above zero that would show only zeros
/// reads as less than the smallest step shown, `<$0.01`, so money that was
/// spent never reads as `$0.00`.
pub fn usd_to_text(usd: f64, currency_symbol: &str, decimal_places: usize) -> String {
    let amount = format!("{usd:.decimal_places$}");
    // Judged on the text, which is what is shown: how Rust rounds an exact
    // tie, such as $0.50 with no decimals, differs from `f64::round`.
    if usd > 0.0 && amount == format!("{:.*}", decimal_places, 0.0) {
        let smallest_step = 10f64.powi(-(decimal_places as i32));
        format!("<{currency_symbol}{smallest_step:.decimal_places$}")
    } else {
        format!("{currency_symbol}{amount}")
    }
}

/// Whether `usd` is strictly above `limit`, compared at the precision it is
/// shown with, so the alert never contradicts the number on screen and float
/// noise (0.57 computing to 0.5700000000000001) cannot trip it. No limit set
/// means never.
pub fn exceeds(usd: f64, decimal_places: usize, limit: Option<f64>) -> bool {
    let scale = 10f64.powi(decimal_places as i32);
    let shown_usd = (usd * scale).round() / scale;
    limit.is_some_and(|limit| shown_usd > limit)
}
```

Labels come from `src/icons.rs`: each segment has a plain, Nerd Font and emoji label, and a per-segment `prefix` in the config overrides them. Colours come from `src/theme.rs`, where a `Palette` is a struct of ANSI escape strings per theme. The `plain` palette is all empty strings, which is why the demos above have no escapes. The default `colorblind` theme swaps green/red for blue/orange:

```bash
sed -n '96,117p' src/theme.rs
```

```output
            _ /* "colorblind" or any other */ => Self {
                reset: "\x1b[0m",
                dim: "\x1b[90m",
                label: "\x1b[90m",
                sep: "\x1b[90m  │  \x1b[0m",
                spend: "\x1b[94m", // Bright blue
                tokens_normal: "\x1b[97m", // Bright white
                tokens_alert: "\x1b[1;31m", // Bold red
                badge: "\x1b[93m", // Bright yellow
                pr: "\x1b[93m",    // Bright yellow
                // Blue/orange instead of green/red, like the trend arrows.
                pr_approved: "\x1b[94m", // Bright blue
                pr_changes_requested: "\x1b[38;5;208m", // Orange
                pr_draft: "\x1b[90m", // Grey
                // Blue/orange instead of green/red, distinguishable with
                // red-green color blindness; the arrow carries the meaning too.
                trend_up: "\x1b[94m",          // Bright blue
                trend_down: "\x1b[38;5;208m",  // Orange
                // Blue/orange instead of green/red, like the trend arrows.
                lines_added: "\x1b[94m",         // Bright blue
                lines_removed: "\x1b[38;5;208m", // Orange
            },
```

Finally `src/renderer.rs` joins the rendered segments according to the Style:

```bash
sed -n '4,31p' src/renderer.rs
```

```output
pub fn render_segments(segments: &[String], style: Style, palette: &Palette) -> String {
    if segments.is_empty() {
        return String::new();
    }

    match style {
        Style::Minimal => segments.join(palette.sep),
        Style::Plain => segments.join("  |  "),
        Style::Powerline => {
            // Powerline arrow separator between segments
            let sep = format!("{}  {}", palette.dim, palette.reset);
            segments.join(&sep)
        }
        Style::Capsule => {
            // Rounded capsule style for each segment
            segments
                .iter()
                .map(|s| {
                    format!(
                        "{}{}{} {}{}",
                        palette.dim, palette.reset, s, palette.dim, palette.reset
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}
```

The same payload in all four styles with emoji labels and the `github` theme. A `perl` filter rewrites the ESC byte as `\e` so the colour codes are visible (`\e[92m` is bright green, `\e[0m` reset); the separators between segments are Powerline font glyphs:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
P='{"context_window":{"current_context_tokens":42000,"displayed_context_limit":200000,"current_context_used_percentage":21},"ai_used":{"total_nano_aiu":123000000000}}'
mkdir -p "$HOME/.copilot" && printf 'segments = ["tokens", "session_cost"]\n' > "$HOME/.copilot/powerline.toml"
for style in plain minimal powerline capsule; do
  printf '%-10s ' "$style"; echo "$P" | $B --style $style --icon-set emoji --theme github | perl -pe 's/\e/\\e/g'
done

```

```output
plain      \e[90m🪙\e[0m \e[97m42k\e[0m/\e[90m200k\e[0m (\e[90m21%\e[0m)  |  \e[90m💰\e[0m \e[92m$1.23\e[0m
minimal    \e[90m🪙\e[0m \e[97m42k\e[0m/\e[90m200k\e[0m (\e[90m21%\e[0m)\e[90m  │  \e[0m\e[90m💰\e[0m \e[92m$1.23\e[0m
powerline  \e[90m🪙\e[0m \e[97m42k\e[0m/\e[90m200k\e[0m (\e[90m21%\e[0m)\e[90m  \e[0m\e[90m💰\e[0m \e[92m$1.23\e[0m
capsule    \e[90m\e[0m\e[90m🪙\e[0m \e[97m42k\e[0m/\e[90m200k\e[0m (\e[90m21%\e[0m) \e[90m\e[0m \e[90m\e[0m\e[90m💰\e[0m \e[92m$1.23\e[0m \e[90m\e[0m
```

## 12. The opt-in payload log

To tell "Copilot sent stale data" apart from "the terminal didn't repaint", setting `COPILOT_POWERLINE_LOG` to a file path appends one line per Refresh. By rule (`AGENTS.md`, rule 6) it never records paths or prompt content: the session id goes through the same `session_hash` as the state file names. Here the timestamp is masked so the output stays reproducible:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
export COPILOT_POWERLINE_LOG="$HOME/refresh.log"
echo '{"session_id":"secret-session-id","context_window":{"total_tokens":4200},"ai_used":{"total_nano_aiu":7000000000}}' | $B >/dev/null
sed -E 's/^[0-9T:-]+Z/<time>/; s/session=[0-9a-f]{16}/session=<hash>/' "$COPILOT_POWERLINE_LOG"

```

```output
<time> session=<hash> total_tokens=4200 nano_aiu=7000000000 idle_seconds=0
```

## 13. The `report` subcommand: the Cache Cost Report

The second half of the binary looks backwards instead of at the live session. `copilot-powerline report` reads every usage row in Copilot's database (read-only, through the same `src/db.rs`) and asks: how much did each model and each session spend, what would it have cost without the Prompt Cache (the **No-Cache Price**), and how much was wasted on **Prefix Losses**, Steps that re-paid for context the previous Step had cached. `src/cache_report/mod.rs` assembles the sections:

```bash
sed -n '40,68p' src/cache_report/mod.rs
```

```output
/// The report on the Steps of the last `days` days before `now_secs` (Unix
/// seconds), or of all history when `days` is 0, read from the database at
/// `db_path`. It lists the `top` most expensive Sessions. Returns the text to
/// print, or the error to report.
pub fn run(db_path: &Path, days: u32, top: usize, now_secs: u64) -> Result<String, Failure> {
    check_exists(db_path)?;
    let window = Window::new(days, now_secs);
    let rows = db::read_usage_rows(db_path, window.since.as_deref())?;
    if rows.is_empty() {
        return Ok(format!("No usage rows found for {}.\n", window.label));
    }
    let steps = steps::price_steps(&rows)?;
    let sessions = db::read_sessions(db_path)?;
    // Each table ends with a newline, so one more separates the sections by
    // a blank line.
    let mut report = format!(
        "Report window: {} | {}\n\n{}\n{}\n{}",
        window.label,
        step_count(rows.len()),
        by_model::render(&by_model::breakdown(&steps)),
        by_session::render(&by_session::breakdown(&steps), top, &sessions),
        by_step_gap::render(&by_step_gap::breakdown(&steps))
    );
    if let Some(section) = one_hour_writes::render(&one_hour_writes::breakdown(&steps), &sessions) {
        report.push('\n');
        report.push_str(&section);
    }
    Ok(report)
}
```

All the analysis happens in `steps::price_steps`, which walks the rows in order and compares each Step with the previous Step of the **same session, agent and model** (a sub-agent or a model switch has its own cache):

```bash
sed -n '77,121p' src/cache_report/steps.rs
```

```output
/// Prices `rows`, given in the order they were recorded. A Step is compared
/// with the previous Step of the same Session, agent and model.
pub fn price_steps(rows: &[UsageRow]) -> Result<Vec<PricedStep>, String> {
    let mut previous_steps: HashMap<(&str, &str, &str), PreviousStep> = HashMap::new();
    let mut steps = Vec::with_capacity(rows.len());
    for row in rows {
        let details = TokenDetails::parse(row)?;
        let agent = row
            .agent_id
            .as_deref()
            .filter(|agent| !agent.is_empty())
            .unwrap_or("main");
        let created_ms = row
            .created_at
            .as_deref()
            .and_then(utc::timestamp_ms)
            .and_then(|ms| i64::try_from(ms).ok());
        let previous = previous_steps.insert(
            (&row.session_id, agent, &row.model),
            PreviousStep {
                prompt_tokens: details.prompt_tokens(),
                created_ms,
            },
        );
        // The previous Step, when the Step passes every Prefix Loss condition
        // but the one on its cache read.
        let comparable_previous = previous
            .filter(|_| row.initiator.as_deref() != Some(COMPACTION))
            .filter(|previous| details.compares_with(previous.prompt_tokens));
        let prefix_loss_cost_usd = comparable_previous
            .and_then(|previous| details.prefix_loss_cost_usd(previous.prompt_tokens));
        let step_gap = match previous {
            None => StepGap::Start,
            Some(previous) => match (created_ms, previous.created_ms) {
                (Some(ms), Some(previous_ms)) => StepGap::Ms(ms - previous_ms),
                _ => StepGap::Unknown,
            },
        };
        let counted_step_gap_ms = match step_gap {
            StepGap::Ms(ms) => comparable_previous.map(|_| ms),
            StepGap::Start | StepGap::Unknown => None,
        };
        steps.push(details.priced(row, prefix_loss_cost_usd, step_gap, counted_step_gap_ms));
    }
    Ok(steps)
```

A Step is a Prefix Loss when both prompts hold at least 10k tokens, it is not a deliberate compaction, and it read less than half of the previous prompt from the cache. Its cost is the lost prefix priced at whatever rate it was actually re-paid at (1-hour cache write, 5-minute cache write, or plain input), minus the cache-read rate it should have paid:

```bash
sed -n '238,267p' src/cache_report/steps.rs
```

```output

    /// Whether this Step and the Step before it, which sent
    /// `previous_prompt` tokens, both sent enough to tell a Prefix Loss.
    fn compares_with(&self, previous_prompt: i64) -> bool {
        previous_prompt >= PREFIX_LOSS_MIN_TOKENS && self.prompt_tokens() >= PREFIX_LOSS_MIN_TOKENS
    }

    /// The Prefix Loss Cost of this Step after a Step that sent
    /// `previous_prompt` tokens, or `None` when it kept its prefix. Only for
    /// a Step that [`compares_with`](Self::compares_with) that Step.
    fn prefix_loss_cost_usd(&self, previous_prompt: i64) -> Option<f64> {
        debug_assert!(self.compares_with(previous_prompt));
        let prompt = self.prompt_tokens();
        let cache_read = self.counts.cache_read;
        if cache_read as f64 >= PREFIX_LOSS_MAX_READ_SHARE * previous_prompt as f64 {
            return None;
        }
        let missed_prefix = (previous_prompt.min(prompt) - cache_read).max(0);
        // The lost prefix was paid at the rate of the tokens that can hold it
        // all, the 1-hour cache write first.
        let paid_rate = if self.counts.cache_write_1h >= missed_prefix {
            self.rates.cache_write_1h.unwrap_or(self.input_rate())
        } else if self.counts.cache_write >= missed_prefix {
            self.rates.cache_write.unwrap_or(self.input_rate())
        } else {
            self.input_rate()
        };
        let cache_read_rate = self.rates.cache_read.unwrap_or(0.0);
        Some(missed_prefix as f64 * (paid_rate - cache_read_rate).max(0.0) / NANO_AIU_PER_USD)
    }
```

The other modules only sum and print: `figures.rs` (the summed columns), `by_model.rs`, `by_session.rs`, `by_step_gap.rs` (Prefix Loss rate by the time between Steps, per Model Family), `one_hour_writes.rs` and `by_step.rs` (the per-session drill-down).

A demo on an invented database with two sessions. In `a1b2c3`, the third Step came 38 minutes after the second, long after Claude's 5-minute cache expired, so it rewrote 55k tokens instead of reading them:

```bash
db=$(mktemp -d)/session-store.db
td() { # input cache_read cache_write output, at Claude Sonnet list rates in nano AIU per token
  printf '[{"tokenType":"input","tokenCount":%s,"costPerBatch":300000,"batchSize":1},{"tokenType":"cache_read","tokenCount":%s,"costPerBatch":30000,"batchSize":1},{"tokenType":"cache_write","tokenCount":%s,"costPerBatch":375000,"batchSize":1},{"tokenType":"output","tokenCount":%s,"costPerBatch":1500000,"batchSize":1}]' "$@"
}
sqlite3 "$db" <<SQL
CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, repository TEXT, summary TEXT, created_at TEXT);
CREATE TABLE assistant_usage_events (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,
  turn_index INTEGER, agent_id TEXT, model TEXT NOT NULL, initiator TEXT, total_nano_aiu INTEGER,
  token_details_json TEXT, created_at TEXT);
INSERT INTO sessions VALUES ('a1b2c3', NULL, 'acme/shop', 'Fix checkout rounding', NULL),
                            ('d4e5f6', NULL, 'acme/docs', 'Rewrite install guide', NULL);
INSERT INTO assistant_usage_events (session_id, model, initiator, token_details_json, created_at) VALUES
  ('a1b2c3', 'claude-sonnet-4.5', 'user',  '$(td 1000      0 50000 2000)', '2026-11-02T10:00:00.000Z'),
  ('a1b2c3', 'claude-sonnet-4.5', 'agent', '$(td 2000  50000  2000 1500)', '2026-11-02T10:02:00.000Z'),
  ('a1b2c3', 'claude-sonnet-4.5', 'user',  '$(td 1000      0 55000 1000)', '2026-11-02T10:40:00.000Z'),
  ('d4e5f6', 'claude-sonnet-4.5', 'user',  '$(td 1000      0 30000  800)', '2026-11-03T09:00:00.000Z'),
  ('d4e5f6', 'claude-sonnet-4.5', 'agent', '$(td  500  30000  1000  900)', '2026-11-03T09:01:00.000Z');
SQL
B=$PWD/target/release/copilot-powerline
$B report --db "$db" --days 0
echo "================ drill-down:"
$B report --db "$db" --session a1 --all-steps
```

```output
Report window: all history | 5 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-sonnet-4.5    |     5 | 35.8% |    0.02 |    0.52 |    0.02 |    0.09 |     0.65 |      0.76 |     0.11 |      1 |    0.19
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |     5 | 35.8% |    0.02 |    0.52 |    0.02 |    0.09 |     0.65 |      0.76 |     0.11 |      1 |    0.19

=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
----------------------------------------------------------------------------------------------------------------------------------------------------------------
a1b2c3   | 2026-11-02 | acme/shop              | claude-sonnet-4.5  |     3 | 31.1% |    0.41 |   0.01 |   0.07 |    0.50 |     0.55 |      1 |   0.19 | Fix checkout rounding
d4e5f6   | 2026-11-03 | acme/docs              | claude-sonnet-4.5  |     2 | 48.0% |    0.12 |   0.01 |   0.03 |    0.16 |     0.21 |      0 |   0.00 | Rewrite install guide

=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
--------------------------------------------------------------------------------------------------------
Claude 5m  |   0.0% (0/2)          | -                     | 100.0% (1/1)          | -
Claude 1h  | -                     | -                     | -                     | -
OpenAI     | -                     | -                     | -                     | -
Gemini     | -                     | -                     | -                     | -
================ drill-down:
Report window: session prefix 'a1' | 3 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-sonnet-4.5    |     3 | 31.1% |    0.01 |    0.40 |    0.01 |    0.07 |     0.50 |      0.55 |     0.05 |      1 |    0.19
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |     3 | 31.1% |    0.01 |    0.40 |    0.01 |    0.07 |     0.50 |      0.55 |     0.05 |      1 |    0.19

=== STEP-BY-STEP BREAKDOWN ===

Session a1b2c3 (acme/shop): Fix checkout rounding
Actual=$0.50 | NoCache=$0.55 | Saved=$0.05 | Losses=1 | Loss=$0.19
  #  1 10:00:00Z | gap   start | claude-sonnet-4.5  | prompt= 51,000 rd=      0 wr= 50,000 in= 1,000 out=2,000 | $0.221
  #  2 10:02:00Z | gap    2.0m | claude-sonnet-4.5  | prompt= 54,000 rd= 50,000 wr=  2,000 in= 2,000 out=1,500 | $0.051
  #  3 10:40:00Z | gap   38.0m | claude-sonnet-4.5  | prompt= 56,000 rd=      0 wr= 55,000 in= 1,000 out=1,000 | $0.224 << LOSS
```

Reading the drill-down: Step 2 read the 50k prefix Step 1 wrote; Step 3, after a 38-minute Step Gap, read nothing and wrote 55k again. The `Loss$` of $0.19 is the 54k lost prefix priced at the cache-write rate minus the cache-read rate. Section 3 of the full report turns such cases into a rate per Step Gap bucket, which is how you learn whether a 5-minute or 1-hour cache would pay off for your habits.

## 14. How it stays correct

The tests mirror the architecture. Pure `assess`/`render` functions get unit tests inside each module, and everything `main` wires together is covered by `tests/*_wiring.rs`, which run the built binary against a throwaway `HOME` exactly like the demos in this document:

```bash
echo "unit tests in src/:      $(grep -r '#\[test\]' src | wc -l | tr -d ' ')"
echo "tests in tests/*.rs:     $(grep -h '#\[test\]' tests/*.rs | wc -l | tr -d ' ')"
ls tests/*_wiring.rs

```

```output
unit tests in src/:      488
tests in tests/*.rs:     131
tests/branch_size_wiring.rs
tests/cache_expiry_wiring.rs
tests/cache_wiring.rs
tests/config_db_wiring.rs
tests/cycle_usage_wiring.rs
tests/flash_wiring.rs
tests/fusion_wiring.rs
tests/init_wiring.rs
tests/month_spend_wiring.rs
tests/payload_log_wiring.rs
tests/pr_wiring.rs
tests/prune_wiring.rs
tests/report_wiring.rs
tests/tool_overhead_wiring.rs
```

`tests/repo_rules.rs` turns rules from `AGENTS.md` into tests, for example that SQLite stays bundled so the binary has no system library dependency:

```bash
grep -n -A3 '^fn \|#\[test\]' tests/repo_rules.rs | head -20
```

```output
4:#[test]
5:fn rusqlite_keeps_sqlite_bundled() {
6-    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
7-        .expect("Cargo.toml must be readable");
8-    let manifest: toml::Value = toml::from_str(&manifest).expect("Cargo.toml must be valid TOML");
--
21:#[test]
22:fn rust_version_matches_pinned_toolchain() {
23-    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
24-        .expect("Cargo.toml must be readable");
25-    let manifest: toml::Value = toml::from_str(&manifest).expect("Cargo.toml must be valid TOML");
--
49:#[test]
50:fn report_sections_do_not_import_from_each_other() {
51-    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cache_report");
52-    let mod_rs = std::fs::read_to_string(dir.join("mod.rs")).expect("mod.rs must be readable");
53-    let sections = section_modules(&mod_rs);
--
84:#[test]
85:fn section_modules_are_the_declared_modules_that_sections_do_not_share() {
```

Beyond `cargo test`, `scripts/check` runs the CI gates locally (rustfmt, clippy with warnings as errors, tests), `scripts/mutants-diff` runs mutation testing on the lines a branch changed, and `scripts/compare-cache-report` checks the report against an independent Python reference implementation in `tests/fixtures/`.

## Recap: one Refresh, start to finish

1. `Cli::parse`; a `--fetch-*` flag means this process is a background worker, `report` means the Cache Cost Report.
2. Load `~/.copilot/powerline.toml` (never failing), apply CLI overrides, pick the full or compact list (`mode` file).
3. Parse stdin into `CopilotInput`, defaulting anything missing or malformed.
4. For each *visible* segment only, gather data: read `.git/HEAD` and worker caches (maybe spawn a throttled detached worker), query SQLite through a 60-second snapshot, update the idle, cache-trend and spend snapshots, fold new Event Log bytes into the session `Summary`.
5. Optionally append a privacy-safe line to the payload log.
6. Render each segment in order, `None` meaning hidden, join them with the Style's separators and the Theme's colours, print one line.
7. Prune state files at most once a day, and exit.
