# Architecture Overview

`copilot-powerline` is a fast, modular, and customizable status line tool for GitHub Copilot CLI written in Rust.

## Data Flow

1. **Stdin Input**: GitHub Copilot CLI passes a JSON payload via standard input on statusline refreshes (containing `context_window`, `ai_used`, `session_id`, `model`, etc.). Copilot CLI spawns the command in the session's current working directory (following `/cwd` and session switches), so PR/git lookups use the process's own cwd. The payload's `cwd` and `workspace.current_dir` (1.0.90+) carry the same value and are not parsed.
2. **Configuration**: The tool loads `~/.copilot/powerline.toml` (or a path provided via `--config`), falling back to built-in defaults.
3. **Database Query**: Queries the local SQLite database (`~/.copilot/session-store.db`) to calculate month-to-date spend across previous sessions. The query scans the whole usage table, so it only runs when `month_cost` is visible, and its result is cached per session for 60 s (`src/month_spend.rs`).
4. **Background Lookups (optional)**: Segments that need external commands (`gh` or `git`) never block a Refresh. The hot path reads a disk cache and, when it is stale or missing, spawns a throttled, detached background worker: `pr` queries `gh pr view` and `gh api graphql` for the PR reference and unresolved threads (`--fetch-pr-cache`, `src/github.rs`), `cycle_cost` queries `gh api /copilot_internal/user` for Cycle Spend (`--fetch-cycle-usage`, `src/cycle_usage.rs`), and `branch_size` runs `git` to measure Branch Size (`--fetch-branch-size`, `src/branch_size.rs`).
5. **Cross-refresh State**: Every refresh is a fresh process, so anything compared across refreshes lives in small private files under the user cache dir (`src/state.rs`): the `--toggle` display mode override, per-session snapshots used to flag spend spikes, the cache hit trend and idle time (for the long-break reminder), and the cached month-to-date total of other sessions. Note that the payload's `current_usage` mirrors session totals, so per-step values must be derived from these snapshots.
6. **Payload Log (optional)**: When `COPILOT_POWERLINE_LOG` names a file, appends one line per refresh (time, hashed session id, totals, idle time) to diagnose stale displays (`src/payload_log.rs`).
7. **Segment Assembly**: Picks `segments` or `compact_segments` based on the display mode, then formats each through the segment dispatch `match` in [src/main.rs](../src/main.rs).
8. **Rendering**: The `renderer` applies the configured style (`minimal`, `powerline`, `capsule`, `plain`) and theme ANSI colors.
9. **Stdout Output**: Emits the single-line formatted status line to standard output.
