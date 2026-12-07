# Architecture Overview

## Data Flow

1. **Stdin Input**: GitHub Copilot CLI passes a JSON payload via standard input on statusline refreshes (containing `context_window`, `ai_used`, `session_id`, `model`, etc.). Copilot CLI spawns the command in the session's current working directory (following `/cwd` and session switches), so PR/git lookups use the process's own cwd. The payload's `cwd` and `workspace.current_dir` (1.0.90+) carry the same value and are not parsed.
2. **Configuration**: The tool loads `~/.copilot/powerline.toml` (or a path provided via `--config`), falling back to built-in defaults.
3. **Database Query**: Queries the local SQLite database (`~/.copilot/session-store.db`) to calculate month-to-date spend across previous sessions. The query scans the whole usage table, so it only runs when `month_cost` is visible, and its result is cached per session for 60 s (`src/month_spend.rs`).
4. **Background Lookups (optional)**: Segments that need external commands or network calls (such as `gh` or `git`) never block a Refresh. The hot path reads a disk cache and, when it is stale or missing, spawns a throttled, detached background worker (this binary re-invoked with a hidden `--fetch-*` flag, using `src/worker.rs`) to update the cache for later Refreshes.
5. **Cross-refresh State**: Every Refresh is a fresh process, so anything kept across Refreshes lives in small private files under the user's cache directory (`src/state.rs`), including the `--toggle` Display Mode override and per-Session snapshots (the payload's `current_usage` mirrors Session totals, so per-Step deltas are derived from snapshots). Segments that need data missing from the stdin payload share one per-Session summary of Copilot's Event Log (`src/events.rs`) that folds only what was appended since the previous Refresh (bounded to a tail window on the first read or after a large jump).
6. **Payload Log (optional)**: When `COPILOT_POWERLINE_LOG` names a file, appends one line per refresh (time, hashed session id, totals, idle time) to diagnose stale displays (`src/payload_log.rs`). Follow the [payload logging rule](../AGENTS.md#3-non-negotiable-engineering-rules).
7. **Segment Assembly**: Picks `segments` or `compact_segments` based on the display mode, then formats each through the segment dispatch `match` in [src/main.rs](../src/main.rs).
8. **Rendering**: The `renderer` applies the configured style (`minimal`, `powerline`, `capsule`, `plain`) and theme ANSI colors.
9. **Stdout Output**: Emits the single-line formatted status line to standard output.
