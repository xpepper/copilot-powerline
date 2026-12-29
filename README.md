# copilot-powerline

[![CI](https://github.com/xpepper/copilot-powerline/actions/workflows/ci.yml/badge.svg)](https://github.com/xpepper/copilot-powerline/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/copilot-powerline.svg)](https://crates.io/crates/copilot-powerline)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

> **A fast, beautiful status line for GitHub Copilot CLI.**
>
> Keep context usage, session and monthly spend, prompt-cache efficiency, reasoning tokens, and total session activity visible while you work. `copilot-powerline` is a native Copilot CLI `statusLine` command: a small Rust executable with bundled SQLite that reads the data Copilot already provides.

## Install and connect it to Copilot CLI

Install a prebuilt binary (macOS and Linux, no Rust toolchain needed):

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/xpepper/copilot-powerline/releases/latest/download/copilot-powerline-installer.sh | sh
```

Or with Homebrew:

```bash
brew install xpepper/tap/copilot-powerline
```

Or install from crates.io:

```bash
cargo install copilot-powerline
```

Then add it to `~/.copilot/settings.json`:

```json
{
  "statusLine": {
    "type": "command",
    "command": "copilot-powerline",
    "refreshInterval": 30
  }
}
```

Keep `refreshInterval`: without it Copilot CLI only refreshes the status line on events, so the long-break reminder (`cache_expiry`) cannot appear while you are away.

If the install directory is not on your `PATH`, use the full path as the command: `~/.local/bin/copilot-powerline` for the installer, or `~/.cargo/bin/copilot-powerline` for Cargo. Run `copilot-powerline --init` at any time to create the default configuration at `~/.copilot/powerline.toml`.

Out of the box the status line uses text labels (`Tokens:`, `Session:`, ...). For the glyphs shown below, set `icon_set = "nerd"` in that file (it needs a [Nerd Font](https://www.nerdfonts.com/)), or `"emoji"`.

## See it in action

![Animated Copilot CLI status line updating context usage, session and monthly spend, cache rate, reasoning tokens, and total tokens](assets/copilot-powerline-demo.gif)

<details>
<summary>View a static status-line preview</summary>

![Copilot CLI status line showing context usage, session and monthly spend, cache rate, reasoning tokens, and total tokens](assets/copilot-powerline-statusline.png)
</details>

```text
󰮚 🔥 145k/400k (36%)  │  󰄬 $8.64  │  󰠠 $281.66  │  󰘸 95%  │  󰚩 6.2k  │  󰓅 4.5M
```

Text preview: a Copilot CLI status line showing a context warning, current-session and month-to-date spend, prompt-cache hit rate, reasoning tokens, and total session tokens.

Choose the presentation that fits your terminal:

```text
# style = "minimal", icon_set = "nerd"
󰮚 89k/400k (22%)  │  󰄬 $2.20  │  󰠠 $273.88  │  󰘸 80%  │  󰚩 4.2k  │  󰓅 175k

# style = "powerline", icon_set = "nerd"
󰮚 89k/400k (22%)  󰄬 $2.20  󰠠 $273.88  󰘸 80%  󰚩 4.2k  󰓅 175k

# style = "capsule", icon_set = "nerd"
󰮚 89k/400k (22%)  󰄬 $2.20  󰠠 $273.88  󰘸 80%  󰚩 4.2k  󰓅 175k 

# style = "plain", icon_set = "plain"
Tokens: 89k/400k (22%)  |  Session: $2.20  |  Month: $273.88  |  Cache: 80%  |  Think: 4.2k  |  Total: 175k
```

## Why copilot-powerline?

- **Stay in flow.** See context pressure before it becomes disruptive, with configurable warnings and a choice of compact layouts.
- **Understand usage.** Follow session spend, month-to-date spend, cache hits, reasoning tokens, and total token volume in the terminal.
- **Make it yours.** Select `minimal`, `powerline`, `capsule`, or `plain` layouts; `nerd`, `emoji`, or text icons; and a built-in color theme.
- **Keep it lightweight.** A compiled Rust executable runs as Copilot refreshes the native status line and queries Copilot's local session database read-only.

Inspired by [`claude-powerline`](https://github.com/Owloops/claude-powerline).

---

## Features

- **Context Window Monitoring**: Real-time context tracking with percentage and warning alert threshold (`>100k`).
- **Prompt Cache Tracking**: Real-time cache hit rate (or token count), automatically hidden when zero.
- **Long-Break Reminder**: Once the prompt cache that Copilot reported for the last step has expired, shows how long the session has been idle and that the cache is cold, so the next step re-reads the whole context at full price (e.g. `6m · cache cold`).
- **Reasoning Tokens**: Tracks the thinking tokens spent by reasoning models, or models with extended thinking enabled.
- **Total Session Tokens**: Displays total accumulated token volume across all turns and compactions.
- **Spend Tracking**: Real-time session spend and month-to-date aggregation from Copilot's local SQLite database.
- **Spend Alerts** *(opt-in)*: Flag the session, month, or cycle total once it goes above a limit you set (`alert_above_usd`), and steps that cost much more per token than the session average (`spike_alert`).
- **GitHub Cycle Usage** *(optional, experimental)*: Shows the AI credits GitHub counts for your current billing cycle across every Copilot surface (IDE, github.com, CLI), fetched with the `gh` CLI in the background. Opt in by adding `cycle_cost` to `segments`.
- **Pull Request Reference** *(optional)*: Shows the current branch's pull request as a clickable link, tinted by its review state, or by its own color once merged, and optionally followed by its unresolved review threads (e.g. `PR #50 · changes requested · 3 unresolved`), via the `gh` CLI. Disabled from the default segment list; opt in by adding `pr` to `segments`.
- **Branch Size** *(optional)*: Shows how big the current branch is compared with the remote default branch, plus the changes not committed yet (e.g. `+420 -80 · 12 files vs main · +35 -2 uncommitted`), so a pull request built over several sessions does not grow too big to review unnoticed. Measured with `git` in the background. Opt in by adding `branch_size` to `segments`.
- **Active Model** *(optional)*: Shows the model in use and, with `auto`, which model the router picked (e.g. `Auto → Claude Opus 4.5`). Opt in by adding `model` to `segments`.
- **Fusion Routing** *(optional)*: Shows Fusion's execution pattern, observed models and roles, handoffs, and completion state. Opt in by adding `fusion` to `segments`.
- **Cache Cost Report**: `copilot-powerline report` looks back over past sessions, shows per model what prompt caching saved and what its Prefix Losses cost, lists the most expensive sessions, and shows how often a Prefix Loss follows a short or a long Step Gap. It can also walk through one session step by step (see [Cache Cost Report](#cache-cost-report)).
- **claude-powerline Bridge** *(experimental)*: Draws the status line with [`claude-powerline`](https://github.com/Owloops/claude-powerline), to bring as much of its look and feel as possible to Copilot CLI, including its boxed panel and its visual editor. Still being tested (see [claude-powerline bridge](#claude-powerline-bridge-experimental)).
- **Compact Mode**: Switch to a shorter segment list and back with `copilot-powerline --toggle`, without restarting Copilot (see [Compact mode](#compact-mode)).
- **Configurable AIC Display**: Toggle whether AI Credits (`... AIC`) appear alongside dollar amounts.
- **Multiple Styles & Icon Sets**: Choose from `minimal`, `powerline`, `capsule`, or `plain`, with `nerd`, `emoji`, or `plain` icons.
- **Themes**: Built-in `colorblind` (default), `github`, `nord`, `tokyo-night`, and `plain` palettes. Can follow the `theme` in your Copilot CLI settings (see [Configuration](#configuration-copilotpowerlinetoml)).
- **Bundled SQLite**: SQLite and JSON parsing ship with the executable; no status-line service is required.

---

## Installation and compatibility

### Prebuilt binaries

Each [GitHub Release](https://github.com/xpepper/copilot-powerline/releases) ships binaries for macOS (Apple Silicon and Intel) and Linux (x86_64 and arm64, glibc 2.39 or newer), with SHA-256 checksums. The shell installer from the [quick start](#install-and-connect-it-to-copilot-cli) picks the right one and installs it to `~/.local/bin`, adding that directory to your `PATH` if needed.

Homebrew (macOS or Linux) installs the same binaries from the [xpepper/homebrew-tap](https://github.com/xpepper/homebrew-tap) tap.

If you use [cargo-binstall](https://github.com/cargo-bins/cargo-binstall), it downloads the same binaries instead of compiling:

```bash
cargo binstall copilot-powerline
```

If you manage tools with [mise](https://mise.jdx.dev/), install the release binary directly from GitHub:

```bash
mise use -g github:xpepper/copilot-powerline
```

For the status-line command, use the real binary path printed by `mise which copilot-powerline` rather than the mise shim: the shim starts `mise` on every refresh, roughly doubling run time. That path includes the version, so update `~/.copilot/settings.json` after upgrading. mise may hide a release for a while after it is published; if it reports no matching versions, pin one explicitly (for example `github:xpepper/copilot-powerline@0.8.0`).

### Install with Nix

The flake builds from source on Linux (x86_64 and arm64) and macOS (Apple Silicon):

```bash
nix run github:xpepper/copilot-powerline -- --version   # try it
nix profile install github:xpepper/copilot-powerline    # install it
```

If flakes are not enabled, add `--extra-experimental-features 'nix-command flakes'` after `nix`. For NixOS or home-manager, add the repository as a flake input and use `packages.<system>.default`.

The package does not include `gh`, which the optional `pr` and `cycle_cost` segments need: install it separately.

### Install with Cargo

`cargo install copilot-powerline` compiles the crate from crates.io. It requires a current stable Rust toolchain with Cargo.

However you install it, the executable runs locally during Copilot CLI status-line refreshes and never makes network requests itself. The only exceptions are the optional `pr` and `cycle_cost` segments, which run `gh` in a detached background process, never inline in the refresh. The optional `branch_size` segment runs local `git` commands the same way.

### Verified environments and terminal support

CI tests and builds release binaries on GitHub Actions' current macOS and Ubuntu runner images. Windows is not currently verified in CI and has no prebuilt binary; use `cargo install` there at your own risk.

The default `plain` icon set uses text labels (`Tokens:`, `Session:`, ...) and works in any terminal. The `nerd` icon set used in the screenshots requires a [Nerd Font](https://www.nerdfonts.com/); `emoji` needs only emoji support.

### Build from source

For local development or unreleased changes:

```bash
git clone https://github.com/xpepper/copilot-powerline.git
cd copilot-powerline
cargo install --path .
```

---

## Status Line Legend & Segments

| Segment | Icon (`nerd`) | Icon (`emoji`) | Text (`plain`) | Example Value | Description |
|---|:---:|:---:|---|---|---|
| `tokens` | `󰮚` | `🪙` | `Tokens:` | `89k/400k (22%)` / `🔥 145k/400k (36%)` | **Context Window**: Active context tokens vs model limit (and percentage used). Above the configured alert threshold (default `>100k`), adds `🔥` (`alert_icon`) after the icon and shows the token count in the alert color. |
| `session_cost` | `󰄬` | `💰` | `Session:` | `$8.64` / `💸 $9.10` / `📈 $9.10` | **Current Session Cost**: Real-time spend accumulated in the active session in USD (optional AIC credit display). Spend above zero that would round to zero reads as less than the smallest amount that can be shown, `<$0.01` with the default two decimals, instead of `$0.00`. With `alert_above_usd` set *(opt-in)*, shows `💸` and the alert color once the session costs more than that limit. With `spike_alert = true` *(opt-in)*, shows `📈` and the alert color when the latest step cost much more per token than the session average, a hint of expensive model routing or a cache miss on a large context. Both icons appear when both apply. |
| `month_cost` | `󰠠` | `📅` | `Month:` | `$281.66` / `💸 $312.40` | **Month-to-Date Cost**: Total cumulative monthly spend across all sessions, queried directly from Copilot's `~/.copilot/session-store.db`. The current session updates live; other sessions' spend is re-read at most once a minute. Spend above zero that would round to zero reads as less than the smallest amount that can be shown, `<$0.01` with the default two decimals, instead of `$0.00`. With `alert_above_usd` set *(opt-in)*, shows `💸` and the alert color once the month costs more than that limit. |
| `cycle_cost` | `󰊤` | `🐙` | `Cycle:` | `$159.48` / `💸 $159.48` | **GitHub Cycle Usage** *(optional, not in the default `segments` list)*: The AI credits GitHub counts for your current billing cycle, in USD at list price (1 credit = $0.01), across every Copilot surface, not just this CLI. With a per-user budget, it shows the part of the budget used. Read from GitHub's internal `/copilot_internal/user` API, refreshed every `cache_ttl_seconds` (default 300). Requires an authenticated `gh` CLI; hidden until the first fetch completes, and after the cycle resets until the next fetch. When a fetch fails, it keeps showing the last value. Spend above zero that would round to zero reads as less than the smallest amount that can be shown, `<$0.01` with the default two decimals, instead of `$0.00`. With `alert_above_usd` set *(opt-in)*, shows `💸` and the alert color once the cycle costs more than that limit. |
| `cache` | `󰘸` | `⚡` | `Cache:` | `95% ↓` / `94% ↑ · miss 133k` | **Prompt Cache Hit Rate**: Percentage of prompt tokens served from cache (or raw token count). Shows `↑` (green, or blue in `colorblind`) when the tokens added since the previous refresh hit the cache clearly more than the session average, and `↓` (red, or orange in `colorblind`) when they hit it clearly less. The arrow stays until the next step. After a step that sent at least `miss_min_tokens` (default 50k, and never fewer than one) input tokens not read from the cache, such as the first step after the cache expired, adds `· miss 133k` in the `↓` color for `miss_visible_seconds` (default 300), so the miss stays visible after the next well-cached call; `show_last_miss = false` turns it off. Automatically hidden when 0. |
| `cache_expiry` | `󰔟` | `⏳` | `Idle:` | `6m · cache cold` | **Long-Break Reminder**: Appears once the prompt cache of the latest main-agent step has expired, at the time Copilot CLI reports with that step in the session's event log (`cacheExpiresAt`): about 5 minutes for Claude, 60 minutes when Claude bills a 1-hour cache write, and 30 minutes for GPT-6.x. The next step then re-reads the whole context at full price. Sub-agent steps do not count. Stays quiet when the step reports no expiry (Gemini, which caches implicitly) and when there is no event log. Goes away with the next model call. `idle_seconds` is deprecated: it is still accepted but has no effect. Hidden below `min_tokens` (default 50k). With `show_tokens = true` *(opt-in)*, adds the context size (`· 92k context`). Needs `refreshInterval` in Copilot CLI's `statusLine` settings. |
| `reasoning` | `󰚩` | `🧠` | `Think:` | `6.2k` | **Reasoning Tokens**: Cumulative thinking tokens used by reasoning models in the session. Automatically hidden when 0. |
| `total_tokens` | `󰓅` | `📊` | `Total:` | `4.5M` | **Total Session Tokens**: Total cumulative token throughput (input + output + cached) exchanged across all turns and compactions in the session. |
| `model` | `󰘚` | `🤖` | `Model:` | `Auto → Claude Opus 4.5` | **Active Model** *(optional, not in the default `segments` list)*: The model Copilot is using. With `auto`, shows which model the router picked, so a switch to a pricier model is visible. |
| `fusion` | `󰘚` | `🔀` | `Fusion:` | `critique: draft=claude-opus-5.5 (observed)` | **Fusion Routing** *(optional, not in the default lists)*: The latest Fusion execution pattern (`single`, `cascade`, `critique`), observed models by phase, handoffs, and completed Turn outcome. Read locally from the Event Log; no network calls. See [Fusion telemetry](#fusion-telemetry) for the meaning and limits of each state. |
| `pr` | `` | `🔀` | `PR` | `PR #50 · changes requested · 3 unresolved` | **Pull Request Reference** *(optional, not in the default `segments` list)*: The current branch's pull request, as a clickable hyperlink. For an open pull request, the number is tinted by its review state: green for `approved` (blue in `colorblind`), red for `changes requested` (orange in `colorblind`), grey for `draft`, and the segment color when there is no deciding review. Set `show_review_state = true` under `[pr]` to also spell the state out after the number (`approved`, `draft` or `changes requested`); the `plain` theme has no colors, so it always spells it out. With `show_unresolved = true` (opt-in) it adds the number of unresolved review threads, outdated ones included, in the alert color; nothing is added when no thread is unresolved. A merged pull request has its own color: purple, or cyan in `colorblind`, with `merged` spelled out under the same rules. A pull request closed without being merged is grey like a draft, so it always says `closed` (`PR #50 · closed`). Neither shows a review state or unresolved threads. Lookups require an authenticated `gh` CLI. The segment is hidden when `gh` is not installed, or until a lookup succeeds and finds a pull request for the branch. Once a pull request is cached, any failed lookup (including lost authentication or a response reporting no pull request) keeps showing the last known pull request (including its state, review state and unresolved thread count) until a later lookup succeeds. |
| `branch_size` | none | none | none | `+420 -80 · 12 files vs main · +35 -2 uncommitted` | **Branch Size** *(optional, not in the default `segments` list)*: Lines added and removed, and files changed, by the current branch's commits since its merge base with `origin/<default>`, so it matches the pull request's size: commits merged into the default branch after the branch started do not count. Staged and unstaged changes to tracked files follow as `uncommitted`; untracked files do not count, and a binary file counts as a file with no lines. The default branch is `default_branch` under `[branch_size]` if set, otherwise `origin/HEAD` (`git remote set-head origin --auto` sets it). Measured in the background and refreshed every `cache_ttl_seconds` (default 60), so it can trail your edits by that long. Hidden until the first measurement completes, and when the branch is the default branch, HEAD is detached, nothing changed, the directory is not a git repository, `git` is not installed, or `origin/<default>` does not exist. In both the committed and uncommitted parts, the `+` count is green (blue in `colorblind`) and the `-` count is red (orange in `colorblind`); the `plain` theme has no colors. To be warned when a branch grows too big, set `alert_above_lines` under `[branch_size]` *(opt-in)*. When the added and removed lines, committed and uncommitted together, go above that number, the segment starts with `alert_icon` (default `🐘 `) and the counts keep their colors. For example, with `alert_above_lines = 500`, `+420 -80 · 12 files vs main · +35 -2 uncommitted` counts as 537 lines, so it shows as `🐘 +420 -80 · 12 files vs main · +35 -2 uncommitted`. |
| `tool_overhead` | `󱁤` | `🧰` | `Tools:` | `68k (34%)` | **Tool Overhead** *(optional, not in the default `segments` list)*: The tokens Copilot CLI reports for the tool definitions it sends in each request, and their share of the context window. Only definitions sent in full count: in checks on Copilot CLI 1.0.98 the value was the same for Claude and GPT-6 Luna sessions however many MCP tools were listed (they appear to be loaded on demand), but grew with each MCP tool on Gemini. So it shows what every request pays for tools, not the size of your MCP setup; `/context` in Copilot CLI shows that. Tools Copilot loads on demand after a search add to the prompt but not to this value. It can also differ slightly from `/context`'s totals. Read from the latest main-agent step in the session's event log (`events.jsonl`, an internal Copilot CLI file), so it shows nothing until the session has made a model call, and nothing on sessions started with Copilot CLI 1.0.93 or earlier. Always shows by default; set `min_tokens` (for example `30000`, where the median session uses about 9k) to show it only at or above a size. |
| `flash` | `󰉁` | `💥` | `Flash:` | `wrote 159k · $0.40 · idle 8m` / `compacted 164k → 51k` | **Cost Flash** *(optional, not in the default `segments` list)*: Appears for `visible_seconds` (default 90) after a main-agent step that sent at least `min_tokens` (default 20k) input tokens not read from the prompt cache, then goes away. Shows `wrote` (tokens were written to the cache) or `re-read` (nothing was, as on Gemini), their price at GitHub's rates without output (`<$0.01` when it would round to zero), and the likely cause when there is one: `compaction`, `model switch`, `idle` (the cache had expired; not available on Gemini) or `tools changed`. Large new content, such as a huge tool output, counts too, with no cause. After a compaction it shows the context size before and after. With several events in the window, a miss beats a compaction and the most expensive miss wins. Read from the session's event log (`events.jsonl`, an internal Copilot CLI file): sessions started with Copilot CLI 1.0.93 or earlier show compactions only. The first step of a session never counts. The previous step stays known once a refresh has read it, however much output is read after it over several refreshes. It is unknown when it lies more than 4 MB back on the first read of a session, or before more than 4 MB that arrived between two refreshes (see [Event log reads](#event-log-reads-tool_overhead-flash-and-fusion)); a step then counts only when a compaction read since explains it. The segment disappears at the first refresh after the window, so it can stay up to one `refreshInterval` longer. If `cache` is listed too, `show_last_miss = false` avoids showing a miss twice. |

### Fusion telemetry

Add `"fusion"` to `segments` (and `compact_segments` if wanted). `[fusion]` accepts `enabled` (default `true`) and `prefix`, like the other segments. Defaults remain unchanged.

The segment distinguishes evidence from plans:

- `cascade (planned)`: a routing decision exists, but no model execution has been observed. Configured reviewers and fallbacks are not listed as models used.
- `critique: draft=..., critic=... (observed)`: Usage Records or completed phases identify models that ran. This is not a live-phase indicator.
- `auto: selected=gpt-6-luna (planned)`: Auto routing selected a model. After a Usage Record confirms execution, this becomes `auto: model=gpt-6-luna (observed)`. Auto routing does not report phase roles.
- `cascade: primary=..., handoff=... (handoff)`: Fusion requested a handoff, not proof the target model ran.
- `cascade: primary=..., repair=..., final=... (completed, escalated)`: the Turn finished, with its final source model and a recorded handoff. Other reported outcomes are shown as reported.

The display describes the latest routing decision, including after completion. A new decision, model change, or non-Fusion Step clears the previous evidence; sub-agent events are ignored. The routing stays known once a refresh has read its decision, however much is logged after it over several refreshes. A decision more than 4 MB back on the first read of a session, or before more than 4 MB that arrived between two refreshes (see [Event log reads](#event-log-reads-tool_overhead-flash-and-fusion)), is unknown until a later Usage Record carries it. Missing or unsupported telemetry hides quietly. This is an internal CLI format, verified against 1.0.105, not a stable public API.

[Fusion has no Context Window of its own](https://docs.github.com/en/copilot/concepts/models/copilot-fusion). Each model has its own limit; the `tokens` segment retains the conservative limit Copilot CLI reports for Fusion's model pool. Its occupancy is not the sum of tokens spent across models or phases.

---

## Configuration (`~/.copilot/powerline.toml`)

`copilot-powerline` is configured via a simple TOML file. Every key is optional; these are the top-level defaults:

```toml
style = "minimal"      # Options: "minimal", "powerline", "capsule", "plain"
icon_set = "plain"     # Options: "plain" (text labels), "nerd" (needs a Nerd Font), "emoji"
theme = "colorblind"   # Options: "colorblind", "github", "nord", "tokyo-night", "plain"
mode = "full"          # "full" shows `segments`, "compact" shows `compact_segments`
compact_segments = ["tokens", "session_cost", "month_cost", "cache_expiry"]
segments = [
    "tokens",
    "session_cost",
    "month_cost",
    "cache",
    "reasoning",
    "total_tokens",
    "cache_expiry",
    # "model",      # Opt-in: the active model (and where `auto` routed)
    # "fusion",     # Opt-in: Fusion pattern, observed models/roles and outcome
    # "pr",         # Opt-in: the current branch's PR (requires the `gh` CLI)
    # "cycle_cost", # Opt-in: GitHub's billing-cycle usage (requires the `gh` CLI)
    # "tool_overhead", # Opt-in: size of the tool definitions sent with every request
    # "flash",      # Opt-in: what a large cache miss or a compaction just did
    # "branch_size", # Opt-in: the branch's size vs the remote default branch (requires `git`)
]
```

Each segment also has its own section (`[tokens]`, `[session_cost]`, `[cache_expiry]`, ...) for options such as alert thresholds, spend limits, decimal places, and cache lifetimes. [`examples/powerline.toml`](examples/powerline.toml) is a complete, annotated real-world setup that lists every option with its default; a test keeps it in sync with the options the binary reads.

The spend segments show at most 11 decimals, the value of one nano AIU: a larger `decimal_places` counts as 11.

If `powerline.toml` cannot be read or parsed (for example a value of the wrong type), the whole file is ignored and the built-in defaults are used, with no warning. If the status line looks like defaults, check the file against [`examples/powerline.toml`](examples/powerline.toml).

Every segment section also accepts `prefix`, which replaces the segment's icon or text label in any icon set (for example `prefix = "Ctx:"` under `[tokens]`).

While `theme` is `colorblind` (the default), the status line reads `theme` from Copilot CLI's `~/.copilot/settings.json` and uses it when it names one of the palettes above; Copilot's `default` theme maps to `github`, and any other value (such as `auto`) keeps `colorblind`. Because of this, `theme = "colorblind"` cannot force the colorblind palette while Copilot's theme is `default`; pass `--theme colorblind` in the status-line command instead.

If your `powerline.toml` sets `segments` or `compact_segments`, segments added in later releases (such as `cache_expiry`) only show once you add them to those lists.

A name in `segments` or `compact_segments` that matches no segment, such as a typo, is skipped, and the rest of the config still applies. `copilot-powerline doctor` lists these names.

Upgrading from 0.8.0 or earlier: `[cache_expiry]` no longer reads `ttl_seconds` or `hint`, and ignores them if set. The reminder now waits `idle_seconds` (default 1800), and the `/clear` hint is gone. An old `ttl_seconds` is not carried over, because it was the cache lifetime (300) and would bring back the 5-minute warning.

### Compact mode

Cache hit rate, reasoning and total tokens are useful when diagnosing a session but noisy during normal work. Switch to the shorter `compact_segments` list and back at any time:

```bash
copilot-powerline --toggle   # prints "copilot-powerline: compact mode" or "... full mode"
```

From inside Copilot CLI, run it as a shell command: `!copilot-powerline --toggle`. The change shows up on the next status line refresh, with no restart. The toggle is stored in your user cache directory and is cleared when you toggle back to the `mode` set in `powerline.toml`.

### GitHub lookups (`pr` and `cycle_cost`)

The `pr` segment shells out to `gh pr view` for the current branch, then to `gh api graphql` to count an open pull request's unresolved review threads (only with `show_unresolved = true`), since `gh pr view` does not report review threads. Both calls share the 10-second limit and require an authenticated `gh` CLI to succeed. To avoid blocking the status line on a network call, lookups are cached to disk and refreshed by a throttled, detached background process. The segment is hidden when `gh` is not installed, or until a lookup succeeds and finds a pull request for the branch; merged and closed pull requests stay visible, without review state or unresolved threads. A merge shows up at the first refresh after the next lookup. Once a pull request is cached, any failed `gh pr view` lookup (including timeouts, lost authentication, or a response reporting no pull request) keeps showing the last known pull request (including its state, review state and unresolved thread count) until a later lookup succeeds, with no maximum staleness expiry. If `gh pr view` succeeds for an open pull request and `gh api graphql` fails, it keeps the previous unresolved thread count for that pull request.

The `cycle_cost` segment works the same way with `gh api /copilot_internal/user`, which takes about a second per call; the background `gh` call is killed after 10 seconds, as is the `pr` one. If `COPILOT_GITHUB_TOKEN` is set, it is passed to `gh` as `GH_TOKEN`, so the token is picked in the same order Copilot CLI uses. The endpoint is internal and undocumented, so GitHub may change it without notice; when the response lacks the fields the segment needs, it keeps the last known value, or stays hidden if there is none, rather than showing a wrong number. `month_cost` and `cycle_cost` measure different things: `month_cost` estimates this CLI's spend from local data, while `cycle_cost` is GitHub's own counter for all your Copilot usage.

Background refreshes for `pr`, `cycle_cost`, and `branch_size` are throttled to at most once every 15 seconds per cache file, even when `cache_ttl_seconds` is set below 15.

### Branch size lookups (`branch_size`)

The `branch_size` segment follows the same pattern with `git` instead of `gh`, including the 15-second minimum refresh interval when `cache_ttl_seconds` is lower. The status line reads a size cached per repository and branch; a stale or missing cache starts a throttled, detached background process that runs `git diff --numstat` against the merge base with `origin/<default>`, then against `HEAD` for the uncommitted part. Those `git` calls share the 10-second limit. Nothing is fetched from the network: it compares with `origin/<default>` as your last `git fetch` left it. After changing `default_branch`, the old comparison shows until the cache expires.

### Event log reads (`tool_overhead`, `flash` and `fusion`)

The `tool_overhead`, `flash` and `fusion` segments read the session's event log (`events.jsonl`), an internal Copilot CLI file that the payload's `transcript_path` points to. The log grows to several megabytes in a long session, so no refresh reads more than its last 4 MB. The first refresh that reads a session reads those 4 MB and keeps a short summary of them in your user cache directory, as `events_<hash>.json`. Each later refresh reads only what was appended since. If more than 4 MB arrived since the previous refresh, nothing is known about what came before the last 4 MB, so the summary is dropped and the last 4 MB is read as on a first refresh. The same happens when the log has been rewritten or truncated. Like the other per-session files, the summary is deleted after 30 days without an update. Nothing is read while none of the three segments is shown. Without a `session_id` in the payload there is nothing to save the summary under, so every refresh reads the last 4 MB.

---

## Command Line Options

```bash
# Test with sample JSON from stdin
echo '{"context_window":{"current_context_tokens":0,"displayed_context_limit":200000,"current_context_used_percentage":0},"ai_used":{"total_nano_aiu":0}}' | copilot-powerline

# Override icon set on the fly (-i)
copilot-powerline --icon-set nerd
copilot-powerline --icon-set emoji
copilot-powerline --icon-set plain

# Override style on the fly (-s)
copilot-powerline --style capsule
copilot-powerline --style powerline
copilot-powerline --style minimal
copilot-powerline --style plain

# Override theme on the fly (-t)
copilot-powerline --theme nord
copilot-powerline --theme tokyo-night

# Use a custom configuration file (-c)
copilot-powerline --config /path/to/custom-powerline.toml

# Write the default configuration to ~/.copilot/powerline.toml (never overwrites an existing file)
copilot-powerline --init

# ...or to another path, combined with --config
copilot-powerline --init --config /path/to/custom-powerline.toml

# Switch between full and compact mode
copilot-powerline --toggle

# Print the Cache Cost Report for the last 30 days, the last 7, or all history
copilot-powerline report
copilot-powerline report --days 7
copilot-powerline report --days 0 --db /path/to/session-store.db

# List the 10 most expensive sessions instead of 15
copilot-powerline report --top 10

# Walk through one session step by step, or list every one of its steps
copilot-powerline report --session 7c1e9b42
copilot-powerline report --session 7c1e9b42 --all-steps

# Experimental: draw the status line with claude-powerline
copilot-powerline bridge
copilot-powerline bridge --config /path/to/claude-powerline.json

# Show all options, or the installed version
copilot-powerline --help
copilot-powerline --version
```

The overrides also work in the `command` of Copilot CLI's `statusLine` setting, for example `"command": "copilot-powerline --style capsule"`.

### Cache Cost Report

`copilot-powerline report` prints the Cache Cost Report: a look back over your past sessions that breaks their spend down by how they used the prompt cache. It reads Copilot's session database, read-only, from `~/.copilot/session-store.db` (or the file given with `--db`), and covers the last 30 days unless you pass `--days N` (`--days 0` covers all history). After the breakdown by model, it lists the 15 most expensive sessions, or the number you pass with `--top N`, then shows the Prefix Loss rate by Step Gap, and ends with the sessions that wrote 1-hour cache entries, when any did.

```text
Report window: last 30 days (since 2026-11-05T09:12:44Z) | 1,284 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-sonnet-4.6    |  1101 | 91.2% |    0.41 |   12.80 |    9.73 |    8.02 |    30.96 |    103.45 |    72.49 |     14 |    3.10
gpt-5.2              |   183 | 74.5% |    1.06 |    0.00 |    0.31 |    1.20 |     2.57 |      5.18 |     2.61 |      2 |    0.22
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |  1284 | 90.6% |    1.47 |   12.80 |   10.04 |    9.22 |    33.53 |    108.63 |    75.10 |     16 |    3.32

=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
----------------------------------------------------------------------------------------------------------------------------------------------------------------
7c1e9b42 | 2026-11-24 | octocat/invented-app   | claude-sonnet-4.6  |   214 | 93.1% |    1.20 |   4.10 |   1.80 |    7.10 |    22.30 |      2 |   0.85 | Add payment retries and their tests
1f9c07e3 | 2026-11-19 | octocat/invented-app   | gpt-5.2+1          |    96 | 74.5% |    0.61 |   0.19 |   0.81 |    1.61 |     3.20 |      1 |   0.12 | Draft the migration guide

=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
--------------------------------------------------------------------------------------------------------
Claude 5m  |   0.5% (3/640)        |  83.3% (5/6)          | 100.0% (3/3)          | 100.0% (1/1)
Claude 1h  |   0.5% (1/205)        |   0.0% (0/7)          | -                     | 100.0% (1/1)
OpenAI     |   1.1% (1/92)         |  25.0% (1/4)          | -                     | -
Gemini     | -                     | -                     | -                     | -

=== 4. SESSIONS WITH cache_write_1h ===
1f9c07e3 | octocat/invented-app     | models=claude-sonnet-4.6 | steps=12 | tokens=184,320 | cost=$1.11 | Draft the migration guide
```

Each row sums one model's steps, most expensive first:

- **Hit%**: the share of prompt tokens read from the prompt cache.
- **Input$**, **Write$**, **Read$** and **Out$**: the price of uncached input, cache writes (5-minute and 1-hour), cache reads and output, at the rates Copilot recorded for each step.
- **Actual$**: what the steps were billed.
- **NoCache$**: the No-Cache Price, what the steps would have cost with every prompt token paid at the input rate. **Saved$** is the No-Cache Price minus the actual price.
- **Losses**: the Prefix Losses, steps that read from the cache less than half of the prompt that the same agent sent to the same model in its previous step, when both prompts held at least 10,000 tokens. Compaction steps never count.
- **Loss$**: the Prefix Loss Cost, what those steps paid above the cache-read rate for the prefix they lost.

The second table lists the most expensive sessions, highest actual spend first:

- **Session**: the first eight characters of the session id.
- **Date**: the day of the session's first step in the window.
- **Repo**: the repository the session ran in. When Copilot recorded none, the last part of the session's working directory, or `unknown` when it recorded neither.
- **Model**: the model the session used for the most steps, followed by `+K` when it used K other models.
- **Steps**, **Hit%**, **Read$**, **Out$**, **Actual$**, **NoCache$**, **Losses** and **Loss$**: the same figures as in the first table, summed over the session's steps. **In+Wr$** is `Input$` plus `Write$`.
- **Summary**: Copilot's own summary of the session, on one line and cut to 50 characters.

The third table shows how often a Prefix Loss follows a short or a long Step Gap, the time from the start of one step to the start of the next step of the same agent on the same model. It lets you check the real cache lifetime of each provider against what it promises. It has one row per family and one column per Step Gap:

- **Family**: `Claude 5m` and `Claude 1h` for models whose name contains `claude` (`1h` when that step wrote 1-hour cache tokens), `OpenAI` for names that contain `gpt`, and `Gemini` for names that contain `gemini`. Steps of other models are left out.
- **Step Gap**: `0-5m` (under 5 minutes), `5-30m` (under 30 minutes), `30-60m` (under an hour) and `>60m`.
- **Cell**: the share of the counted steps that were Prefix Losses, then the number of Prefix Losses and of counted steps (`83.3% (5/6)`). A cell is `-` when no step was counted. A step is counted when it follows an earlier step of the same agent on the same model, is not a compaction, and both prompts held at least 10,000 tokens. A step with no readable time, or that follows one, has no Step Gap and is not counted. Whether it read less than half of the previous prompt from the cache decides if it is also a Prefix Loss.

The last section lists the sessions where Claude wrote 1-hour cache entries, which cost twice the input rate. It is left out when no step in the window wrote one. Each line is one session, highest 1-hour write cost first:

- The first eight characters of the session id, and its repository as in the second table, cut to 24 characters.
- **models**: the models that wrote 1-hour entries, in name order.
- **steps**, **tokens** and **cost**: how many of the session's steps wrote 1-hour entries, how many tokens they wrote, and what those tokens cost.
- The session's summary, as in the second table.

#### One session, step by step

`copilot-powerline report --session PREFIX` walks through the one session whose id starts with `PREFIX`, such as a value from the first column of the second table. It ignores `--days` and `--top`. When the prefix matches more than one session, it lists them with their repository and summary, and exits with status 2. When it matches none, it says so. It prints the window line and the breakdown by model of that session, then its steps:

```text
=== STEP-BY-STEP BREAKDOWN ===

Session 7c1e9b42-5d3a-4f0e-9b1c-2a7e8d4f6c10 (octocat/invented-app): Add payment retries and their tests
Actual=$7.10 | NoCache=$22.30 | Saved=$15.20 | Losses=2 | Loss=$0.85
  #  1 09:14:02Z | gap   start | claude-sonnet-4.6  | prompt= 31,870 rd=      0 wr= 29,950 in= 1,920 out=  612 | $0.131
  # 58 10:02:47Z | gap   12.4m | claude-sonnet-4.6  | prompt= 88,204 rd=  2,100 wr= 85,990 in=   114 out=  930 | $0.344 << LOSS
  # 97 10:31:15Z | gap    0.4m | claude-sonnet-4.6  | prompt=121,560 rd=119,800 wr=  1,640 in=   120 out=3,980 | $0.403
```

- The first line names the session, its repository and its summary. The second line holds the same totals as the TOTAL row of the first table.
- Each step line shows the step's position in the session, counting the steps of sub-agents too, and the time Copilot recorded it, in UTC.
- **gap**: the Step Gap in minutes. It is `start` on the first step of an agent on a model, and `?` when a time is unreadable.
- **prompt**, **rd**, **wr**, **in** and **out**: the prompt tokens, then the tokens read from the cache, written to it (5-minute and 1-hour writes together), sent uncached, and generated as output.
- The line ends with what the step was billed, and `<< LOSS` when the step is a Prefix Loss.

Without `--all-steps`, the list holds only the first step, every Prefix Loss, every step after a Step Gap of 5 minutes or more, and every step billed $0.40 or more.

---

## claude-powerline bridge (experimental)

> [!WARNING]
> This feature is experimental and I am still testing it. Its options, its behaviour and the figures it can show may change in any release, and it may be removed.

`copilot-powerline bridge` lets you bring as much as possible of the look and feel of [`claude-powerline`](https://github.com/Owloops/claude-powerline), a status line for Claude Code, to your Copilot CLI. It translates what Copilot CLI reports into what claude-powerline expects, and claude-powerline draws the status line: its themes, its styles, its boxed panel, and any design from its visual editor, [Powerline Studio](https://powerline.owloops.com/).

```text
╭ ✱ gpt 6.2 ──────────────────────────── ~/w/copilot-powerline ╮
│ ▪▪▪▪▪▪▪▪▪▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫▫  22%  89.0K/400.0K │
├──────────────────────────────────────────────────────────────┤
│ ⎇ main ✓                                  Cache:88%          │
│ § $2.20              ☉ $4.75 today        ◫ $61.20 month     │
╰────────────────────────────────────────────────── ◈ v1.0.129 ╯
```

To try it:

1. Install claude-powerline, which needs Node.js: `npm install -g @owloops/claude-powerline`. The bridge was tested with version 1.34.1.
2. Save a claude-powerline config as `~/.copilot/claude-powerline.json`. Start from [`examples/claude-powerline.json`](examples/claude-powerline.json), which draws the panel above, or design one in Powerline Studio and use its **Download** button. Without this file you get claude-powerline's default look. To keep the config elsewhere, pass its path with `--config`.
3. In `~/.copilot/settings.json`, set the `command` of `statusLine` to `copilot-powerline bridge`. To go back, set it to `copilot-powerline`.

The bridge reads none of `~/.copilot/powerline.toml`, and it leaves the claude-powerline setup you may have for Claude Code alone.

| claude-powerline segment | With the bridge |
|---|---|
| `directory`, `git`, `model`, `version`, `tmux`, `sessionId`, `env` | Work |
| `context` | Works. Set `autocompactBuffer` to `0` to get the percentage Copilot CLI shows. |
| `session` | Shows the cost only when `costSource` is `"official"`. Powerline Studio sets `"calculated"`, which shows `$0.00`. The token count stays at 0. |
| `today`, `month` | Work, across all sessions, read from Copilot's local database. Days and months follow your local time, while `month_cost` follows UTC, so the two can differ around the 1st. Amounts are at list price, like the rest of `copilot-powerline`. claude-powerline adds a percentage of its own default budgets, $50 a day and $500 a month: set `amount` under `budget` to yours, or to `0` to hide it, as the example does. |
| `metrics` | Shows durations and changed lines. The message count stays at 0 and the last response time is missing. |
| `block`, `weekly`, `cacheTimer`, `thinking`, `agent`, `outputStyle` | Stay empty: Copilot CLI does not report them, or the bridge does not translate them yet |

To show the prompt cache hit rate, add an `env` segment with `COPILOT_POWERLINE_CACHE_HIT_RATE` as its `variable`. The other segments of `copilot-powerline`, such as `cache_expiry`, `pr` or `fusion`, are not available.

Known limits:

- **Speed**: each refresh starts Node.js and takes about 100 ms, instead of less than 15 ms. A long history adds to that: about 200 ms with 140,000 recorded steps.
- **Sidebar**: Copilot CLI does not tell a status line command how wide its area is, so a wide panel wraps while the sidebar is open. The example config stays within 64 columns to leave room for it on a terminal of 110 columns or more.

- **Missing database**: `today` and `month` show `$0.00` until Copilot's local database can be read once. After that, they keep the last figures while it cannot be read.

If the config cannot be read, or claude-powerline is missing or fails, the status line says why. For anything else, run the command by hand with a sample payload (see [Command Line Options](#command-line-options)) and look at its error output. `COPILOT_POWERLINE_LOG` has no effect with the bridge.

## Troubleshooting

Run `copilot-powerline doctor` to check your config, Copilot CLI's status-line command and refresh interval, the local Session database, and GitHub CLI authentication. Use `copilot-powerline doctor --config FILE` to check a config file other than `~/.copilot/powerline.toml`. The command exits with status 1 if any check reports a problem. Warnings leave the exit status at 0: for example, `doctor` warns when the status-line command uses shell syntax or a wrapper script, because it never runs that command and so cannot confirm what it does.

- **Icons look like question marks or boxes?**
  Make sure your terminal font is a [Nerd Font](https://www.nerdfonts.com/) (such as *JetBrainsMono Nerd Font*, *Hack Nerd Font*, or *FiraCode Nerd Font*). Alternatively, switch to emoji icons by setting `icon_set = "emoji"` or plain text with `icon_set = "plain"` in `powerline.toml`.

- **A segment you listed never shows?**
  Run `copilot-powerline doctor`: it warns about each name in `segments` or `compact_segments` that matches no segment. A segment with a correct name can also hide because it has nothing to show (see [Status Line Legend & Segments](#status-line-legend--segments)).

- **Copilot shows a blank statusline?**
  Ensure `copilot-powerline` is in your `PATH` or use the full path in `~/.copilot/settings.json`: `~/.local/bin/copilot-powerline` (shell installer), `~/.cargo/bin/copilot-powerline` (Cargo), or the output of `which copilot-powerline`.

- **Status line shows old totals?**
  Set `COPILOT_POWERLINE_LOG` to a file path in the environment Copilot CLI starts in (for example `export COPILOT_POWERLINE_LOG=~/copilot-powerline.log`). Each refresh then appends one line: UTC time, a hash of the session id, `total_tokens`, `nano_aiu` and `idle_seconds` (`-` when the idle clock is not tracked: the `cache_expiry` segment is not enabled, or the payload has no session or token totals). Paths and prompt content are never logged. Compare the times with what you did: lines with moving totals mean the payload was fresh and the repaint was missed; lines with unchanged totals mean the payload itself was stale; no line at all means Copilot CLI did not run the command (or the log path is not writable, since write failures are ignored, so check that first). Off by default. The file is never truncated or rotated and grows by about 110 bytes per refresh (roughly 10 MB a day at one refresh per second), so unset the variable and delete the file when done.

---

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for local setup, verification commands, supported scope, and the pull-request workflow.

---

## License

MIT
