# Subcommands for on-demand commands

Commands a person runs by hand, such as `report` (#198) and `doctor` (#148), are clap subcommands (`copilot-powerline report --days 30`), while running with no subcommand still renders the status line. Each command brings its own options (`--days`, `--top`, `--session`, `--db`), and as top-level flags they would sit next to `--style` and `--theme` in `--help` and only mean something in one mode. The existing `--init` and `--toggle` flags stay as they are, so no installed `statusLine.command` or habit breaks.

## Considered Options

- **Top-level flags (`--report`, `--doctor`)**, matching `--init` and `--toggle`: rejected because the per-command options would pile up at the top level with no grouping.
