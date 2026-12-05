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

run_check() {
  PATH="$stub_dir:$PATH" CALL_LOG="$log" FAIL_ON="${1:-}" bash "$check_script" >/dev/null 2>&1
}

: >"$log"
if ! run_check; then
  echo "FAIL: scripts/check should pass when every cargo call succeeds" >&2
  exit 1
fi
expected=$'cargo fmt --all --check\ncargo clippy --all-targets -- -D warnings\ncargo test -q'
if [ "$(cat "$log")" != "$expected" ]; then
  echo "FAIL: unexpected cargo calls:" >&2
  cat "$log" >&2
  exit 1
fi

: >"$log"
if run_check clippy; then
  echo "FAIL: scripts/check should fail when clippy fails" >&2
  exit 1
fi
if grep -q 'cargo test' "$log"; then
  echo "FAIL: tests should not run after clippy fails" >&2
  exit 1
fi

echo "PASS: local check script"
