# Experimental bridge to claude-powerline

`copilot-powerline bridge` gives users the possibility to bring as much as possible of the look and feel of [claude-powerline](https://github.com/Owloops/claude-powerline) to Copilot CLI: its boxed panel, its themes, and its visual editor, Powerline Studio. It translates Copilot's payload and usage into what Claude Code provides, and runs the installed `claude-powerline` to draw the status line. It is experimental and still being tested, so it may change or be removed in any release.

The editor previews and exports what claude-powerline's own renderer draws, so running that renderer is what makes its designs work unchanged.

## Consequences

- The bridge starts an external program (Node.js) on every Refresh and takes about 100 ms, or 200 ms with a long history. The rule against both in `AGENTS.md` still holds for the normal status line, which the bridge does not touch.
- It is a subcommand although Copilot CLI runs it, not a person. [ADR 0001](0001-subcommands-for-on-demand-commands.md) puts commands with their own options in subcommands, and here `--config` names a claude-powerline config, not a `powerline.toml`.
- Today's and this month's spend reach claude-powerline as a made-up Claude Code transcript, because it has no other way in. This depends on how claude-powerline reads transcripts and caches totals (checked with 1.34.1), which can change without notice. An interface for other data sources in claude-powerline would replace it.

## Considered Options

- **Port the panel to Rust**: rejected for now. It means about 3,500 lines of TypeScript, and following every upstream change to keep the editor's preview accurate.
- **Fork claude-powerline**: rejected, because of the work to keep a fork of an active project up to date.
- **A separate Node.js script**: rejected, because it would need its own SQLite dependency, installation and tests, which this binary already has.
