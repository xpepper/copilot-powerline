# Contributing to copilot-powerline

Thanks for improving `copilot-powerline`. This project is a Rust status line for GitHub Copilot CLI, so changes should stay focused, fast, and compatible with the data the CLI provides.

## Getting started

Install the current stable [Rust toolchain](https://www.rust-lang.org/tools/install), then clone the repository and run the test suite:

```bash
git clone https://github.com/xpepper/copilot-powerline.git
cd copilot-powerline
cargo test --verbose
```

The project is a single Cargo package. Source code is in `src/`, status-line segments are in `src/segments/`, and user documentation is in `README.md`.

### Agent skills

This repository pins the agent skills recommended for working on it in [`skills-lock.json`](skills-lock.json). If you contribute with an AI coding agent, restore them with:

```bash
npx skills install
```

The CLI installs each pinned skill under `.agents/skills/` and links the skill directory of each detected agent to it (`.claude/skills/` for Claude Code); both locations are gitignored, so the installed skills stay out of `git status`. To recommend another skill to contributors, add it with `npx skills add <owner>/<repo>` and commit the updated lock file.

## Before opening a pull request

Run the same checks that CI runs:

```bash
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --verbose
cargo build --release --verbose
```

CI also checks shell scripts and enforces the mechanical repository rules (portable paths and bundled SQLite). See [the CI workflow](.github/workflows/ci.yml) for the complete checks and commands.

Documentation-only changes do not need Rust checks, but please confirm Markdown renders correctly and that commands and claims match the current implementation.

### Nix flake

You do not need Nix installed to work on `flake.nix`: Docker is enough. To update `flake.lock` after changing the version in `rust-toolchain.toml`:

```bash
docker run --rm -v "$PWD:/work" -w /work nixos/nix \
  nix --extra-experimental-features 'nix-command flakes' flake update rust-overlay
```

To build the flake and run the result, replace `flake update rust-overlay` with `run . -- --version`. Nix only sees files that git tracks, so `git add` new ones first.

## Scope and design

Bug fixes, documentation improvements, and focused usability changes are welcome. For a new status-line segment, open an issue first and explain:

- the user problem it solves;
- which optional Copilot CLI input fields provide the data;
- how it stays lightweight in a status-line refresh; and
- the configuration, tests, and README updates it needs.

Segments must handle missing input gracefully. Database access must remain read-only and avoid blocking the status line. See the [architecture overview](docs/architecture.md) for the data flow, the [segment guide](docs/adding-a-segment.md) for implementation steps, and [AGENTS.md](AGENTS.md) for always-relevant engineering constraints.

## Pull-request workflow

`main` is protected and changes merge through pull requests. Create a focused branch from current `main`, link the related issue when applicable, and use the pull-request template to describe motivation, behavior, verification, and documentation impact.

Keep changes small and avoid unrelated refactors. Required CI checks must pass, and review conversations must be resolved before merging.

Maintainers should follow [RELEASING.md](RELEASING.md) when publishing a new version.

### Optional: AI-assisted review

Maintainers review pull requests with the [gem-pr-review](https://github.com/xpepper/pr-review-gemini) plugin for Copilot CLI. [`.github/gem-pr-review.md`](.github/gem-pr-review.md) holds this repository's review notes, which the plugin loads automatically: the hot-path rules, and which files are the source of truth for API shapes.

You do not need the plugin to contribute. The file is plain Markdown, so read it as a short checklist before opening a pull request; the CI checks above are the merge bar either way.

## Reporting issues

Use the bug-report template for reproducible problems and the feature-request template for proposals. Include only information needed to investigate; do not attach session databases, credentials, or other sensitive data.
