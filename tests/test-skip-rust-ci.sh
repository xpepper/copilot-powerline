#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check_script="$root/scripts/skip-rust-ci"

assert_skips_rust() {
  if ! printf '%s' "$1" | bash "$check_script"; then
    echo "FAIL: expected to skip the Rust jobs for: $1" >&2
    exit 1
  fi
}

assert_runs_rust() {
  if printf '%s' "$1" | bash "$check_script"; then
    echo "FAIL: expected to run the Rust jobs for: $1" >&2
    exit 1
  fi
}

assert_skips_rust $'README.md\n'
assert_skips_rust $'AGENTS.md\ndocs/agents/domain.md\n'
assert_skips_rust 'CONTRIBUTING.md'
# Markdown is safe at any depth, even where other nested files are not.
assert_skips_rust $'tests/fixtures/notes.md\n'

assert_skips_rust $'scripts/release.sh\n'
assert_skips_rust $'scripts/check\n'
# Scripts that CI jobs call get no exception.
assert_skips_rust $'scripts/check-tangles\n'
assert_skips_rust $'tests/test-release.sh\n'
assert_skips_rust $'tests/helpers.sh\n'
assert_skips_rust $'scripts/release.sh\ntests/test-release.sh\nRELEASING.md\n'
assert_skips_rust $'scripts/release.sh\ntests/test-release.sh\nRELEASING.md'

assert_runs_rust $'src/main.rs\n'
assert_runs_rust $'README.md\nsrc/main.rs\n'
assert_runs_rust $'.github/workflows/ci.yml\n'
assert_runs_rust $'notes.md.rs\n'
assert_runs_rust $'examples/powerline.toml\n'
assert_runs_rust $'Cargo.toml\n'
assert_runs_rust $'Cargo.lock\n'

# Other files are safe only directly under scripts/, or directly under tests/
# with a .sh extension.
assert_runs_rust $'scripts/sub/file\n'
assert_runs_rust $'scripts/sub/file.sh\n'
assert_runs_rust $'tests/repo_rules.rs\n'
assert_runs_rust $'tests/common/mod.rs\n'
assert_runs_rust $'tests/common/helpers.sh\n'
assert_runs_rust $'tests/fixtures/copilot-user-budget.json\n'
assert_runs_rust $'src/scripts/file\n'
assert_runs_rust $'src/tests/file.sh\n'
assert_runs_rust $'file.sh\n'

# One unsafe path is enough to run the Rust jobs, wherever it is in the list.
assert_runs_rust $'scripts/release.sh\nsrc/main.rs\n'
assert_runs_rust $'src/main.rs\nscripts/release.sh\n'
assert_runs_rust $'tests/test-release.sh\n.github/workflows/ci.yml\n'

# An empty list means the diff could not be computed, so run every check.
assert_runs_rust ''
assert_runs_rust $'\n'
assert_runs_rust $'  \n'

echo "PASS: Rust job skipping"
