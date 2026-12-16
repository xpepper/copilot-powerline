#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check_script="$root/scripts/check"
stub_dir="$(mktemp -d)"
trap 'rm -rf "$stub_dir"' EXIT
log="$stub_dir/calls.log"
stderr_log="$stub_dir/stderr.log"

with_tg="$stub_dir/with-tg"
without_tg="$stub_dir/without-tg"
mkdir -p "$with_tg" "$without_tg"

# A cargo stub that records each call and fails on the subcommand named in FAIL_ON.
cat >"$stub_dir/cargo" <<'EOF'
#!/usr/bin/env bash
echo "cargo $*" >>"$CALL_LOG"
[ "$1" != "${FAIL_ON:-}" ]
EOF
chmod +x "$stub_dir/cargo"

# A tangleguard stub that records each call and fails when FAIL_ON=tangleguard.
cat >"$with_tg/tangleguard" <<'EOF'
#!/usr/bin/env bash
echo "tangleguard $*" >>"$CALL_LOG"
[ "${FAIL_ON:-}" != tangleguard ]
EOF
chmod +x "$with_tg/tangleguard"
ln -s "$stub_dir/cargo" "$with_tg/cargo"

# Minimal PATH containing cargo and the core tools scripts/check needs, but no tangleguard.
ln -s "$stub_dir/cargo" "$without_tg/cargo"
for tool in env bash dirname; do
  ln -s "$(command -v "$tool")" "$without_tg/$tool"
done

cargo_calls=$'cargo fmt --all --check\ncargo clippy --all-targets -- -D warnings\ncargo test -q'

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

run_check() {
  local test_path="$1"
  local fail_on="${2:-}"
  : >"$log"
  : >"$stderr_log"
  env -u TANGLEGUARD PATH="$test_path" CALL_LOG="$log" FAIL_ON="$fail_on" \
    bash "$check_script" >/dev/null 2>"$stderr_log"
}

assert_calls() {
  local expected="$1"
  local label="$2"
  if [ "$(cat "$log")" != "$expected" ]; then
    echo "FAIL: unexpected calls ($label):" >&2
    cat "$log" >&2
    exit 1
  fi
}

# Discovers tangleguard on PATH (with TANGLEGUARD unset) and runs it after cargo test.
run_check "$with_tg:$PATH" ||
  fail "scripts/check should pass when every check succeeds"
assert_calls "$cargo_calls"$'\ntangleguard validate --ci' "tangleguard on PATH"

# Fails when tangleguard reports a circular dependency.
if run_check "$with_tg:$PATH" tangleguard; then
  fail "scripts/check should fail when tangleguard finds a cycle"
fi

# Succeeds and prints a skip notice when tangleguard is absent from PATH.
run_check "$without_tg" ||
  fail "scripts/check should pass when tangleguard is not on PATH"
assert_calls "$cargo_calls" "tangleguard absent from PATH"
grep -qi 'tangleguard' "$stderr_log" ||
  fail "expected skip notice on stderr when tangleguard is absent from PATH"

# Stops at clippy without running tests or tangleguard.
if run_check "$with_tg:$PATH" clippy; then
  fail "scripts/check should fail when clippy fails"
fi
if grep -qE 'cargo test|tangleguard' "$log"; then
  fail "tests and tangleguard should not run after clippy fails"
fi

echo "PASS: local check script"
