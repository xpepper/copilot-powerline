#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check_script="$root/scripts/check"
stub_dir="$(mktemp -d)"
trap 'rm -rf "$stub_dir"' EXIT
log="$stub_dir/calls.log"

# A cargo stub that records each call and fails on the subcommand named in FAIL_ON.
cat >"$stub_dir/cargo" <<'EOF'
#!/usr/bin/env bash
echo "cargo $*" >>"$CALL_LOG"
[ "$1" != "${FAIL_ON:-}" ]
EOF
chmod +x "$stub_dir/cargo"

# A tangleguard stub that records each call and fails when FAIL_ON=tangleguard.
cat >"$stub_dir/tangleguard" <<'EOF'
#!/usr/bin/env bash
echo "tangleguard $*" >>"$CALL_LOG"
[ "${FAIL_ON:-}" != tangleguard ]
EOF
chmod +x "$stub_dir/tangleguard"

run_check() {
  PATH="$stub_dir:$PATH" CALL_LOG="$log" FAIL_ON="${1:-}" TANGLEGUARD="${2:-$stub_dir/tangleguard}" \
    bash "$check_script" >/dev/null 2>"$stub_dir/stderr"
}

: >"$log"
if ! run_check; then
  echo "FAIL: scripts/check should pass when every check succeeds" >&2
  exit 1
fi
expected=$'cargo fmt --all --check\ncargo clippy --all-targets -- -D warnings\ncargo test -q\ntangleguard validate --ci'
if [ "$(cat "$log")" != "$expected" ]; then
  echo "FAIL: unexpected calls when tangleguard is installed:" >&2
  cat "$log" >&2
  exit 1
fi

: >"$log"
if run_check tangleguard; then
  echo "FAIL: scripts/check should fail when tangleguard finds a cycle" >&2
  exit 1
fi

: >"$log"
if ! run_check "" "$stub_dir/missing-tangleguard"; then
  echo "FAIL: scripts/check should pass when tangleguard is not installed" >&2
  exit 1
fi
expected_without_tg=$'cargo fmt --all --check\ncargo clippy --all-targets -- -D warnings\ncargo test -q'
if [ "$(cat "$log")" != "$expected_without_tg" ]; then
  echo "FAIL: unexpected calls when tangleguard is missing:" >&2
  cat "$log" >&2
  exit 1
fi
if ! grep -qi 'tangleguard' "$stub_dir/stderr"; then
  echo "FAIL: expected skip notice on stderr when tangleguard is missing" >&2
  exit 1
fi

: >"$log"
if run_check clippy; then
  echo "FAIL: scripts/check should fail when clippy fails" >&2
  exit 1
fi
if grep -qE 'cargo test|tangleguard' "$log"; then
  echo "FAIL: tests and tangleguard should not run after clippy fails" >&2
  exit 1
fi

echo "PASS: local check script"
