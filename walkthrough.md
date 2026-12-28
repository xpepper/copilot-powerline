# copilot-powerline: a linear code walkthrough

*2026-12-16T18:45:00Z by Showboat 0.6.1*
<!-- showboat-id: eba64905-145a-4b96-a6e4-f8c86cab5d92 -->

This walkthrough follows `copilot-powerline` from top to bottom in the order that one status line **Refresh** executes it, then covers the detached background workers, the `report` and `doctor` subcommands, and the experimental `bridge` subcommand that share the same binary.

To stay accurate across normal refactors, the prose links to source files and symbol names instead of quoting line ranges or file counts. Every executable block below runs the release binary (`target/release/copilot-powerline`) against a throwaway `HOME`, so nothing touches your `~/.copilot` directory or cache directory. Re-run every demo with `uvx showboat verify walkthrough.md`.

## 1. The contract: JSON in, one line out

GitHub Copilot CLI runs the configured status line command on every Refresh (on an event or on its refresh timer). It pipes a JSON payload on stdin and paints whatever single line the command prints. Every Refresh starts a fresh process, so the program follows three constraints from [`AGENTS.md`](AGENTS.md):

- Finish well under 15 ms.
- Never block on the network or spawn `git` or `gh` inline.
- Survive any payload shape, including an empty one.

The source tree mirrors those responsibilities: modules for the entry point and shared helpers live directly under `src/`, one file per **Segment** lives under `src/segments/`, and the **Cache Cost Report** lives under `src/cache_report/`. Each module keeps its unit tests in a `mod tests` block at the bottom, and `tests/*_wiring.rs` run the compiled binary end to end.

Here is the contract in action. The demos use the `plain` Style, Icon Set, and Theme so the output contains no ANSI escape sequences, and each block creates a fresh `HOME`:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
echo '{"context_window":{"current_context_tokens":120000,"displayed_context_limit":200000,"current_context_used_percentage":60,"total_input_tokens":300000,"total_cache_read_tokens":240000,"total_output_tokens":9000,"total_reasoning_tokens":2100},"ai_used":{"total_nano_aiu":500000000000}}' \
  | $B --style plain --icon-set plain --theme plain
```

```output
Tokens: 🔥 120k/200k (60%)  |  Session: $5.00  |  Month: $5.00  |  Cache: 80%  |  Think: 2.1k  |  Total: 309k
```

Seven default Segments were active and six printed: `cache_expiry` hides itself unless the **Prompt Cache** is cold. Hiding by returning `None` is the norm for every Segment.

## 2. `main`: one binary, seven jobs

[`src/main.rs`](src/main.rs) declares every module; `main` parses the command line with `Cli::parse`, then chooses which job this process runs. The hidden `--fetch-*` worker flags come first, because detached workers re-invoke this same binary and must return before any status line work starts:

1. **Background workers**: `--fetch-pr-cache` ([`src/github.rs`](src/github.rs)), `--fetch-branch-size` ([`src/branch_size.rs`](src/branch_size.rs)), and `--fetch-cycle-usage` ([`src/cycle_usage.rs`](src/cycle_usage.rs)), covered in section 10.
2. **`doctor` subcommand**: checks setup in [`src/doctor.rs`](src/doctor.rs), covered in section 14.
3. **`report` subcommand**: prints the Cache Cost Report in [`src/cache_report/mod.rs`](src/cache_report/mod.rs), covered in section 13.
4. **`bridge` subcommand**: has claude-powerline draw the status line, in [`src/bridge.rs`](src/bridge.rs), covered in section 15.
5. **`--init`**: writes a default config via `init_config` in [`src/main.rs`](src/main.rs).
6. **`--toggle`**: switches the **Display Mode** via `mode::toggle` in [`src/mode.rs`](src/mode.rs).
7. **Render the status line**: the rest of `main`.

The flags live in [`src/cli.rs`](src/cli.rs) (`Cli`, `Command::Report`, `Command::Bridge`, and `Command::Doctor`). Each worker flag uses `#[arg(long, hide = true)]`, so `--help` lists only user-facing options, and `args_conflicts_with_subcommands = true` prevents a subcommand from silently ignoring status line flags. `Cli::renders_status_line` checks whether a parsed command renders the status line, which `doctor` reuses to inspect Copilot CLI's `statusLine.command`.

```bash
target/release/copilot-powerline --help
```

```output
Customizable statusline for GitHub Copilot CLI

Usage: copilot-powerline [OPTIONS]
       copilot-powerline <COMMAND>

Commands:
  report  Print the Cache Cost Report: spend by model and by Session, what the Prompt Cache saved against the No-Cache Price, the Prefix Loss Cost, and the Prefix Loss rate by Step Gap
  bridge  Experimental: render the status line with claude-powerline, which must be installed, for its look and feel in Copilot CLI
  doctor  Check the status-line setup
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

[`src/config.rs`](src/config.rs) defines `Config`: global presentation settings (`style`, `icon_set`, `theme`, `mode`), two Segment lists (`segments` for Full Mode and `compact_segments` for Compact Mode), and one sub-struct per Segment.

Every field carries `#[serde(default...)]`, so a partial TOML file is valid and a missing file behaves like an empty one. On the Refresh path, `Config::load_from_file_or_default` reads `~/.copilot/powerline.toml` (or `--config`) and falls back to `Config::default()` on any read or parse error, so a typo never leaves the user with a blank bar. `Config::load_from_file` keeps the `ConfigLoadError` intact so `doctor` can report unreadable or malformed files with a line number.

`--init` serializes `Config::default()` back to TOML. `init_config` in [`src/main.rs`](src/main.rs) opens the file with `create_new(true)`, which makes "never overwrite" atomic and refuses to follow a symlink planted at the target path:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
$B --init >/dev/null
$B --init 2>&1 | sed "s|$HOME|~|"
head -n 12 ~/.copilot/powerline.toml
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

Back in `main`, CLI flags override values from the config file (`--style`, `--icon-set`, and `--theme`). When the configured Theme is still the default `"colorblind"` and no `--theme` override was passed, `detect_copilot_theme` borrows the `theme` setting from `~/.copilot/settings.json`.

## 4. Display Mode and `--toggle`

Users switch between Full Mode and Compact Mode without editing the config file. Because each Refresh starts a fresh process, the override lives on disk. [`src/mode.rs`](src/mode.rs) keeps it as a one-word file in the state directory: `mode::effective` returns the override when present or the configured mode otherwise, and `mode::toggle` flips it and removes the file whenever the toggle lands back on the configured mode. That way, a stale override can never mask a later config edit.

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

Once `main` picks the active Segment list and Theme palette, it reads stdin. [`src/input.rs`](src/input.rs) models the JSON payload with `CopilotInput`, `ContextWindow`, `AiUsed`, and `ModelInfo`. Every field is optional or defaulted, and `CopilotInput::from_json` returns `CopilotInput::default()` on any parse error instead of panicking. Because Copilot's payload is not a documented API, missing, new, or `null` fields must all be harmless.

`ContextWindow::session_tokens` returns `total_tokens`, or `total_input_tokens` plus `total_output_tokens` when `total_tokens` is absent. A comment on `ContextWindow` notes why `current_usage` is not parsed: although it sounds per-**Step**, it mirrors **Session** totals. That is why the per-Step detectors in section 7 derive Step deltas from snapshots instead.

An empty payload, invalid JSON, and an unknown field all still render:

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

The rest of `main` runs in two phases. First it gathers every piece of data that the active Segments need; then a single loop formats each Segment in config order. Gathering is where disk reads, SQLite queries, and worker spawns happen, so each lookup runs only when its Segment will actually render.

[`src/segments/mod.rs`](src/segments/mod.rs) provides `segments::is_listed`, and individual Segment modules build guards on top of it (`pr::is_visible`, `month_cost::is_visible`, `cache_expiry::is_visible`, `cache::needs_snapshot`, and `session_cost::needs_spike_check`). Two gates save the most work:

- The **Month Spend** SQLite query runs only when `month_cost` is visible, and caches its result per Session for 60 seconds via `month_spend::other_sessions_nano`.
- Copilot's **Event Log** is read at most once per Refresh via `events::read`, and that single summary serves `tool_overhead`, `flash`, `cache_expiry`, and `fusion`.

All Unix timestamps in this pipeline come from `utc::now` in [`src/utc.rs`](src/utc.rs), which also parses UTC dates and ISO timestamps without a date crate.

## 7. Memory between Refreshes: `src/state.rs`

A process that lives for a few milliseconds has no in-memory history, yet several Segments must compare the current Refresh with the previous one. [`src/state.rs`](src/state.rs) centralizes every cross-Refresh file:

- `state::base_dir` chooses the user-private cache directory (`dirs::cache_dir()`, such as `~/.cache` on Linux or `~/Library/Caches` on macOS) rather than the world-writable system temporary directory.
- `state::write_private_atomic` creates files with mode `0600` via a temporary file and `rename`, so concurrent readers never see a partial write.
- `state::session_hash`, `state::session_file`, and `state::branch_file` hash arbitrary Session ids and branch names into 16 hex digits so they can never escape the state directory.

The core helper is `state::update_snapshot`: it reads the saved JSON snapshot, passes `Option<T>` to a pure `assess` function, and writes the new value back only when it changed. Write failures are ignored so a read-only cache directory degrades one Segment instead of breaking the line.

Four modules follow this pattern, keeping their decision logic pure and unit-testable without touching disk:

| Module | File pattern | What it derives |
|---|---|---|
| [`src/idle.rs`](src/idle.rs) | `idle_<hash>.json` | Seconds since the Session token counter last moved (**Idle Time**) |
| [`src/cache_trend.rs`](src/cache_trend.rs) | `cache_<hash>.json` | Latest Step's **Cache Hit Rate** against the Session average (**Cache Trend**), and the latest large **Cache Miss** |
| [`src/spend.rs`](src/spend.rs) | `spend_<hash>.json` | Whether the latest Step was a **Spend Spike** |
| [`src/month_spend.rs`](src/month_spend.rs) | `month_<hash>.json` | A 60-second cache of the Month Spend SQL query (section 8) |

`cache_trend::assess` shows how the snapshot math works. Because stdin holds cumulative counters, a Step is the difference between this Refresh and the saved snapshot. Identical counters return `prev` unchanged so timer Refreshes between Steps do not make the arrow flicker; counters that drop (such as a reused Session id) reset the baseline. Uncached tokens at or above `miss_min_tokens` record a `Miss`, and a Step hit rate more than 5 percentage points (`TREND_TOLERANCE_PCT`) above or below the prior Session average sets `Trend::Up` or `Trend::Down`.

Three Refreshes of one Session show these detectors together. The first sets the baselines. The second adds 100k input tokens with only 10k read from the Prompt Cache (a 10% hit rate against a 90% Session average) and spends $2.50 against a $1.00 average for a similar token count. The third repeats the same counters on a timer Refresh and keeps the signals on screen (`spike_alert` is opt-in, so the config enables it):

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

`📈` marks the Spend Spike, `↓` shows the Cache Trend, and `miss 90k` is the remembered Cache Miss (kept for `miss_visible_seconds`, 5 minutes by default, because the cumulative Cache Hit Rate would otherwise hide it).

To stop state files from growing without bound, the last line of `main` calls `state::prune_if_due`. In the common case it runs a single `stat` on the `last_prune` marker file; once a day (`PRUNE_INTERVAL`) it scans the state directory and deletes known `<kind>_<16 hex>` files untouched for 30 days (`MAX_AGE`). A test in [`src/main.rs`](src/main.rs) (`test_every_state_file_kind_is_prunable`) checks that every per-Session and per-branch file matches `PRUNABLE_KINDS` while global files (`mode` and `cycle_usage.json`) stay untouched.

## 8. Month Spend: read-only SQLite

**Session Spend** comes directly from stdin (`ai_used.total_nano_aiu`). Month Spend also needs every other Session from the current UTC calendar month, which lives in Copilot's SQLite database (`~/.copilot/session-store.db`).

`db::open_read_only` in [`src/db.rs`](src/db.rs) enforces rule 4 from `AGENTS.md`: it opens the database with `OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI` and a 500 ms `busy_timeout`, so a write lock held by Copilot never hangs the status line. `db::get_month_other_sessions_nano` sums `total_nano_aiu` across `assistant_usage_events` where `session_id != ?1` and `created_at` falls in the current UTC month, returning `0` if the database is missing or unreadable.

Because `assistant_usage_events` has no index on `created_at`, the query scans the whole table. `month_spend::assess` in [`src/month_spend.rs`](src/month_spend.rs) wraps it in a per-Session snapshot reused for 60 seconds (`TTL_SECS`). Other Sessions rarely change while you work in this one, and this Session's spend still updates live from stdin.

A demo with a hand-made database: $12 spent by another Session this month, $40 by a Session in 2000 (outside the month), and $5 in the current Session (excluded by id because stdin already counts it). Month Spend shows $12 + $5:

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

The stdin payload has Session totals, but nothing per Step: no timestamps, no per-Step model, no tool definition sizes, and no Prompt Cache expiry time. Copilot writes all of that to an internal, undocumented `events.jsonl` file inside the Session directory named by `transcript_path`. [`src/events.rs`](src/events.rs) reads it quietly: missing files or unexpected lines are skipped so the Segment that needed them simply hides.

The Event Log grows for the life of a Session and can reach many megabytes, so re-parsing it on every Refresh would blow the 15 ms budget. Instead, `events::read` persists a per-Session `Summary` with a schema `version`, the byte `offset` where the last Refresh stopped, and a `fingerprint` hash of the 256 bytes just before `offset`.

`update` trusts a saved `Summary` only when `offset` sits within the last `WINDOW` (4 MiB) and the fingerprint still matches; otherwise it starts fresh from the last 4 MiB, discards a cut-off first line, and leaves an unterminated last line for the next Refresh in case Copilot is mid-write. Because most lines are irrelevant and Copilot writes `"type"` as the first JSON field, `kind` checks the `{"type":"` byte prefix directly and falls back to `serde_json` only for unusual lines.

`Summary::fold` routes each complete line by type:

- `session.usage_record` updates the latest main-agent **Usage Record** (`usage`), pushes main-agent Steps into `recent` (`RecentEvents`), and feeds `fusion` (`FusionState`).
- `session.compaction_complete` pushes main-agent compactions into `recent`.
- **Fusion Routing** events advance `fusion`.

`RecentEvents` keeps events inside `flash.visible_seconds` plus the one Step just before that window, so a Cache Miss can always be compared with its predecessor.

### What the Event Log feeds

Four Segments share that single `Summary`:

- **`tool_overhead`**: reads `summary.usage.tool_tokens` to show **Tool Overhead** (the tokens that full tool definitions add to every Step).
- **`flash`**: `flash::current`, `miss_of`, and `cause_of` in [`src/flash.rs`](src/flash.rs) pick the recent Step with the highest spend among those with at least `min_tokens` uncached tokens (or else a compaction) and rank likely causes by certainty: a preceding compaction (`Cause::Compaction`), a model switch (`Cause::ModelSwitch`), a **Cold Cache** (`Cause::Idle`), or a changed tool set (`Cause::ToolsChanged`).
- **`cache_expiry`**: `render_cache_expiry_segment` in [`src/segments/cache_expiry.rs`](src/segments/cache_expiry.rs) renders the **Long-Break Reminder** once the `cacheExpiresAt` timestamp from the latest main-agent Step is in the past and the **Context Window** holds at least `min_tokens` (50k by default). Using Copilot's `cacheExpiresAt` avoids guessing from a fixed TTL across models.
- **`fusion`**: [`src/segments/fusion.rs`](src/segments/fusion.rs) renders the active **Fusion Routing** pattern and **Fusion Phases** when the Session runs `auto`, `hydrafusion`, or `hydrafusion-max`.

A demo Event Log with two main-agent Steps on the same model: the first ended ten minutes ago and its Prompt Cache expired five minutes ago; the second started eight seconds ago and rewrote 159k tokens. The line shows Tool Overhead and the **Flash** notice, and the saved offset matches the byte length of the log:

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

`wrote 160k` reflects the cache write, `$0.60` comes from the Usage Record's `tokenDetails`, and `idle 9m` is the time from the first Step's end to the second Step's start. Because the saved offset equals the log size, the next Refresh reads zero bytes unless Copilot appends new lines.

Here is the Long-Break Reminder after one Step whose Prompt Cache expired 100 seconds ago on a 120k Context Window:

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

Idle Time starts at `0s` because [`src/idle.rs`](src/idle.rs) measures time since this status line saw the Session token counter move, and this is the first Refresh. While Copilot refreshes on `statusLine.refreshInterval`, that figure grows while you are away.

## 10. Slow lookups: detached background workers

Three Segments need slow external commands: `pr` (`gh pr view` plus an optional GraphQL query), `cycle_cost` (`gh api /copilot_internal/user` for **Cycle Spend**), and `branch_size` (`git diff` for **Branch Size**). None of them may block a Refresh. All three share one pattern in [`src/worker.rs`](src/worker.rs): read a disk cache and, when it is missing or stale, launch this binary detached with a hidden `--fetch-*` flag to update the cache for a later Refresh.

First, the Refresh never spawns `git` just to find the repository root or current branch. `git::find_repo_root` and `git::read_head` in [`src/git.rs`](src/git.rs) walk up to `.git` (following `gitdir:` files for worktrees) and read `HEAD` directly.

On the hot path, `worker::read_cache_refreshing` returns whatever entry is on disk (fresh or stale) without waiting. When the entry is missing or older than `cache_ttl_seconds`, `refresh_if_stale` calls `worker::try_claim_spawn` to throttle spawns to at most one per cache file every 15 seconds (`THROTTLE_SECONDS`). The claim uses an atomic `create_new` `.lock` file judged by its modification time, plus a short-lived `.lock.reclaim` guard so two concurrent Refreshes cannot both delete and recreate a stale lock left by a crashed worker.

`worker::spawn_detached` re-invokes `std::env::current_exe()` with stdin, stdout, and stderr redirected to null so the background process never holds Copilot's pipe open. Inside the worker, `Deadline` and `worker::output_with_timeout` kill any external command that runs past `WORKER_TIMEOUT` (10 seconds). A compile-time assertion (`assert!(WORKER_TIMEOUT.as_secs() < THROTTLE_SECONDS)`) guarantees that a hung command is killed before the next worker can start.

Here is the full cycle with `branch_size` in a throwaway repository: a `feature` branch with one committed file (3 lines, the **Committed Part**) and one uncommitted edit (the **Uncommitted Part**). The first Refresh finds no disk cache, prints nothing for the Segment, and spawns the worker; one second later, the second Refresh reads the written cache:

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

The `.lock` file stays behind on purpose: its modification time holds the throttle for the rest of the 15-second window.

The PR worker in [`src/github.rs`](src/github.rs) (`fetch_and_write_pr_cache` and `parse_pr_view`) adds state handling and failure recovery on top of that pattern:

- `parse_pr_view` maps `gh pr view` output into `PullRequestInfo`, recording the **Pull Request State** (`PullRequestState::Open`, `Merged`, or `Closed`). Only an open pull request has a **Review State** (`Draft`, `Approved`, or `ChangesRequested`).
- When the pull request is open and `show_unresolved` is enabled, `fetch_unresolved_threads` runs a second `gh api graphql` query to count **Unresolved Threads** (up to one page of 100 threads, marking overflow with `more = true`).
- If `gh pr view` fails, `entry_from` keeps the last known cached pull request instead of hiding the Segment on a transient network error. If the GraphQL query fails for the same pull request URL, `known_threads` preserves the prior Unresolved Thread count rather than showing zero.

On the display side, `render_pr_segment` in [`src/segments/pr.rs`](src/segments/pr.rs) tints the pull request number using `state_label` (Pull Request State first, then Review State). It spells out the state word when `show_review_state` is on, when the Theme has no colours (`plain`), or when the pull request is closed (because closed shares grey with draft). Before splicing a cached URL into an OSC 8 terminal hyperlink escape, `is_safe_github_url` verifies that the URL starts with `https://github.com` or `https://www.github.com` and contains no control characters, defending against a tampered disk cache.

## 11. Rendering the line

After gathering data (and writing the optional payload log from section 12), `main` walks the active Segment names in config order and calls each pure `render_*_segment` function. A Segment that returns `None` is omitted, and unknown Segment names are ignored so a config typo cannot break the status line (`doctor` lists them; see section 14). After `render_segments` joins the visible Segments and prints one line, `main` calls `state::prune_if_due`.

[`src/segments/tokens.rs`](src/segments/tokens.rs) (`format_tokens` and `render_tokens_segment`) shows the typical renderer signature: data, the Segment's own config struct, the Icon Set, and the Theme palette. It formats token counts compactly (`1.2k`, `120k`, `1.5M`) and switches to the alert colour and icon above `alert_threshold`.

Each spend unit has its own type in [`src/units.rs`](src/units.rs): `NanoAiu`, `Aic` and `Usd`. A value gets its type where it is read (the payload, the config, Copilot's database and Event Log, GitHub), and changes unit only through a named conversion. The Cache Cost Report is the exception: it works in bare numbers. Copilot bills in `total_nano_aiu`, where `1e9` equals 1 **AI Credit** (USD 0.01 at list price). Money formatting is shared across Session Spend, Month Spend, and Cycle Spend in [`src/segments/spend_format.rs`](src/segments/spend_format.rs) and [`src/segments/spend_total.rs`](src/segments/spend_total.rs). `usd_to_text` prints a non-zero amount that would round to `$0.00` as `<$0.01`, and `exceeds` evaluates `alert_above_usd` at the displayed precision so a **Spend Alert** never contradicts the figure on screen. Both take a `DecimalPlaces`, which counts a `decimal_places` setting above 11 as 11.

Labels come from [`src/icons.rs`](src/icons.rs) (`plain`, `nerd`, and `emoji`, overridable with `prefix` on labelled Segments). Colours come from `Palette::for_theme` in [`src/theme.rs`](src/theme.rs), where each Theme is a struct of static ANSI escape strings. The `plain` palette uses empty strings for every colour escape (keeping only a plain `sep`), which keeps the demos readable. The default `colorblind` Theme replaces green and red with blue and orange, and uses bright cyan instead of purple for merged pull requests so they stay distinct from blue approved pull requests.

Finally, `render_segments` in [`src/renderer.rs`](src/renderer.rs) frames and joins the rendered Segments according to the **Style** (`minimal`, `plain`, `powerline`, or `capsule`). Here is the same payload in all four Styles with emoji labels and the `github` Theme, rewriting ESC bytes as `\e` so the ANSI codes stay visible:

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

To tell "Copilot sent stale counters" apart from "the terminal did not repaint", setting `COPILOT_POWERLINE_LOG` to a file path makes [`src/payload_log.rs`](src/payload_log.rs) (`path_from_env` and `append`) record one line per Refresh. By rule 6 in `AGENTS.md`, it never logs paths or prompt content: the Session id passes through `state::session_hash`, the same 16-hex-digit hash used for state filenames. Below, the timestamp and hash are masked so the output stays reproducible:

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

`copilot-powerline report` looks backwards across past Sessions rather than at the live one. `cache_report::run` and `cache_report::run_session` in [`src/cache_report/mod.rs`](src/cache_report/mod.rs) read usage rows and Session metadata through [`src/db.rs`](src/db.rs) (read-only) and break spend down by Prompt Cache usage: actual spend, **No-Cache Price**, savings, and **Prefix Loss Cost**.

The core analysis lives in [`src/cache_report/steps.rs`](src/cache_report/steps.rs) (`price_steps`, `TokenDetails::compares_with`, and `TokenDetails::prefix_loss_cost_usd`). `price_steps` walks rows in recorded order and compares each Step with the previous Step of the same Session, agent, and model (sub-agents and model switches have separate Prompt Caches). A Step counts as a **Prefix Loss** when:

- both prompts hold at least 10k tokens (`PREFIX_LOSS_MIN_TOKENS`),
- the Step is not a deliberate compaction, and
- it read less than half of the previous prompt from the Prompt Cache (`PREFIX_LOSS_MAX_READ_SHARE`).

`prefix_loss_cost_usd` prices the lost prefix at the rate that paid for it (1-hour cache write, 5-minute cache write, or plain input) minus the cache-read rate.

Three other shared modules under `src/cache_report/` (`figures.rs`, `session_groups.rs`, and `columns.rs`) sum figures, group Steps by Session, and format columns, while five independent section modules (`by_model.rs`, `by_session.rs`, `by_step_gap.rs` for Prefix Loss rate by **Step Gap** per **Model Family**, `one_hour_writes.rs`, and `by_step.rs` for the `--session` drill-down) render the tables without importing from one another.

A demo on an invented database with two Sessions: in `a1b2c3`, Step 3 arrives 38 minutes after Step 2, long after Claude's 5-minute Prompt Cache expired, so it rewrites 55k tokens instead of reading them:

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

Step 2 read the 50k prefix that Step 1 wrote; Step 3, after a 38-minute Step Gap, read nothing and wrote 55k tokens again. Its `Loss$` of $0.19 is the 54k lost prefix priced at the cache-write rate minus the cache-read rate. Section 3 of the Cache Cost Report aggregates those losses by Step Gap bucket and Model Family.

## 14. The `doctor` subcommand: checking setup

Because the Refresh path hides errors to avoid blanking the status line, [`src/doctor.rs`](src/doctor.rs) (`doctor::run`) gives users an explicit way to inspect their setup. It runs outside the Refresh path, prints one `ok`, `warning`, or `problem` line for each of four checks, and exits with status `1` if any check finds a `problem` (or `0` otherwise):

- **Config** (`check_config`): parses `~/.copilot/powerline.toml` (or `--config`) through `Config::load_from_file`. A missing default file is `ok` (built-in defaults apply); an unreadable or malformed file is a `problem` that reports the error and line number. In a file that loads, a name in `segments` or `compact_segments` that is not in `NAMES` ([`src/segments/known.rs`](src/segments/known.rs)) is a `warning` that lists each such name once.
- **Copilot CLI** (`check_settings`): reads `~/.copilot/settings.json` and checks both `statusLine.command` and `statusLine.refreshInterval`. To verify the command without executing it, `check_command` resolves direct invocations with `shlex` and parses their flags through `Cli::try_parse_from` and `Cli::renders_status_line`. Commands that rely on shell syntax get a `warning` rather than a false `problem`, and an unset `refreshInterval` gets a `warning`.
- **Database** (`check_database`): opens `~/.copilot/session-store.db` via `db::open_read_only` and queries `PRAGMA schema_version` to confirm that the file is a readable SQLite database without depending on Copilot's table layout.
- **`gh`** (`check_gh`): if `gh` is on `PATH`, runs `gh api user --silent` with `GH_PROMPT_DISABLED=1` under `worker::WORKER_TIMEOUT` to verify authentication for `pr` and `cycle_cost`. If `gh` is absent, it emits a `warning`.

Here is `doctor` on a throwaway `HOME` (clearing `PATH` with `env -u PATH` so the demo stays offline and deterministic across machines), first with a working setup and then after introducing a syntax error in `~/.copilot/powerline.toml`:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
mkdir -p "$HOME/.copilot"
printf '{"statusLine":{"type":"command","command":"%s","refreshInterval":30}}\n' "$B" > "$HOME/.copilot/settings.json"
sqlite3 "$HOME/.copilot/session-store.db" "CREATE TABLE t(x);"
env -u PATH "$B" doctor; echo "exit: $?"
echo "--- broken config:"
printf 'style = [broken\n' > "$HOME/.copilot/powerline.toml"
env -u PATH "$B" doctor; echo "exit: $?"
```

```output
ok Config: ~/.copilot/powerline.toml is missing, using built-in defaults
ok Copilot CLI: statusLine.command resolves to copilot-powerline (refreshInterval: 30s)
ok Database: session-store.db opens read-only
warning gh: not installed on PATH (needed by pr and cycle_cost)
exit: 0
--- broken config:
problem Config: cannot parse ~/.copilot/powerline.toml (unclosed array, expected `]` at line 1), using built-in defaults
ok Copilot CLI: statusLine.command resolves to copilot-powerline (refreshInterval: 30s)
ok Database: session-store.db opens read-only
warning gh: not installed on PATH (needed by pr and cycle_cost)
exit: 1
```

## 15. The `bridge` subcommand: drawing with claude-powerline (experimental)

`copilot-powerline bridge` is an experiment, still being tested, that brings as much as possible of the look and feel of claude-powerline to Copilot CLI. [`src/bridge.rs`](src/bridge.rs) (`bridge::run`) does not use the Segments, Styles or Themes above:

- `claude_payload` rewrites Copilot's payload into the shape that Claude Code sends.
- `export_usage` writes the **Usage Slots** from `db::read_recent_usage` as a Claude Code transcript, from which claude-powerline adds up today's and this month's spend.
- `draw` runs the installed `claude-powerline`, which prints the status line itself.

Copilot CLI shows only stdout, so the bridge prints the reason there when it cannot draw. When it can draw but cannot update the spend, the reason goes to stderr, for whoever runs the command by hand. With claude-powerline missing from `PATH`:

```bash
export HOME=$(mktemp -d); unset XDG_CACHE_HOME
B=$PWD/target/release/copilot-powerline
echo '{}' | env PATH=/usr/bin:/bin "$B" bridge 2>/dev/null
```

```output
copilot-powerline bridge: claude-powerline is not on PATH, install it with: npm install -g @owloops/claude-powerline
```

## 16. How it stays correct

The tests follow the same split as the code:

- Pure `assess`, `parse`, and `render` functions keep unit tests in a `mod tests` block inside each module.
- Everything `main` wires together is covered by `tests/*_wiring.rs` (sharing a throwaway-`HOME` fixture in [`tests/common/mod.rs`](tests/common/mod.rs)), which invoke the compiled binary just like the demos above.
- [`tests/repo_rules.rs`](tests/repo_rules.rs) turns engineering rules from `AGENTS.md` into automated tests: `rusqlite` keeps SQLite bundled, `Cargo.toml`'s `rust-version` matches `rust-toolchain.toml`, and sections under `src/cache_report/` do not import from each other.

Beyond `cargo test`, `scripts/check` runs the CI gates locally (rustfmt, clippy with warnings as errors, and tests), `scripts/mutants-diff` runs mutation testing on changed Rust lines, `scripts/compare-cache-report` checks the Cache Cost Report against an independent Python reference implementation in `tests/fixtures/`, and `scripts/check-machine-paths` blocks machine-specific paths in tracked files.

## Recap: one Refresh, start to finish

1. `Cli::parse`: a `--fetch-*` flag runs a detached background worker, `doctor` checks setup, `report` prints the Cache Cost Report, `bridge` hands over to claude-powerline, and `--init` writes a default config.
2. Load `~/.copilot/powerline.toml` (falling back to defaults on error), apply CLI overrides and any Copilot Theme fallback, and handle `--toggle` or resolve the Display Mode (`mode` override file).
3. Parse stdin into `CopilotInput`, defaulting anything missing or malformed.
4. For visible Segments only, gather data: read `.git/HEAD` and disk caches (spawning a throttled detached worker when stale), query SQLite through a 60-second snapshot, update Idle Time, Cache Trend, and Spend Spike snapshots, and fold newly appended Event Log bytes into the Session `Summary`.
5. Optionally append a privacy-safe line to `COPILOT_POWERLINE_LOG`.
6. Render each active Segment in order (`None` hides it), join them with the Style and Theme, and print one line.
7. Prune stale state files at most once a day, and exit.
