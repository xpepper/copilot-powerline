# Coding standards

Judgement calls the reviewer applies to every diff. Mechanical rules live in tooling (rustfmt, clippy, the tests, `scripts/`), not here.

## Domain words

Identifiers, comments and user-facing docs (README, `examples/powerline.toml`, help text) use the terms in [GLOSSARY.md](GLOSSARY.md). A word on a term's _Avoid_ list is a finding, e.g. "open threads" for Unresolved Threads.

A concept made a first-class type belongs to the domain model and has an entry in the glossary, e.g. **Nano AIU** for `NanoAiu`.

## Unit types

A type that stands for a unit keeps its field private, so a value changes unit only through a named conversion, e.g. `aic_to_usd`. The compiler enforces this only outside the module that defines the type, so the reviewer checks the code inside it.

## One setting, one name

A setting that crosses a boundary (config key, hidden worker flag, function parameter) keeps one name and one polarity end to end: `show_unresolved` in config stays `show_unresolved` in the worker and `--show-unresolved` on its command line.

## Comments describe the code

A comment states what the code does or why, in terms that stay true wherever the code runs. Observations about this repository's own PRs, history or data belong in the commit message.

## Repeated setup

A setup sequence that two or more tests repeat (write config, commit, refresh, assert) moves into a named helper on the fixture (e.g. `Repo::shown_with_config_after_commit` in `tests/branch_size_wiring.rs`). A test keeps inline only the steps that make it differ.

## Tests before helpers

A test file or `mod tests` lists its tests first, so a reader going top-down sees what is tested before how. Helpers (fixtures, consts, builders, custom asserts) go below the last test, after a `// Helpers.` comment; only `mod` and `use` lines stay above the tests (e.g. `tests/cache_expiry_wiring.rs`). Shared fixtures stay in `tests/common/mod.rs`.
