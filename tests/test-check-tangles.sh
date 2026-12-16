#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
script="$root/scripts/check-tangles"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fake_tg="$work/tangleguard"
cat >"$fake_tg" <<EOF
#!/usr/bin/env bash
pwd -P >"$work/cwd"
printf '%s\n' "\$*" >"$work/args"
exit "\${FAKE_EXIT:-0}"
EOF
chmod +x "$fake_tg"

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

# Runs `validate --ci` from the repository root, even when invoked elsewhere.
(cd "$work" && TANGLEGUARD="$fake_tg" bash "$script") ||
  fail "expected success when tangleguard exits 0"
[ "$(cat "$work/cwd")" = "$root" ] ||
  fail "expected repo root cwd ($root), got: $(cat "$work/cwd")"
[ "$(cat "$work/args")" = "validate --ci" ] ||
  fail "unexpected arguments: $(cat "$work/args")"

# Forwards extra flags after `validate --ci`.
(cd "$work" && TANGLEGUARD="$fake_tg" bash "$script" --pretty) ||
  fail "expected success when forwarding extra arguments"
[ "$(cat "$work/args")" = "validate --ci --pretty" ] ||
  fail "expected forwarded arguments, got: $(cat "$work/args")"

# Fails with tangleguard's exit code when a circular dependency is reported.
status=0
(cd "$work" && FAKE_EXIT=1 TANGLEGUARD="$fake_tg" bash "$script") || status=$?
[ "$status" -eq 1 ] ||
  fail "expected exit code 1 when tangleguard fails, got: $status"

# Fails with install instructions on stderr when tangleguard is missing.
if (cd "$work" && TANGLEGUARD="$work/missing-tangleguard" bash "$script" 2>"$work/stderr"); then
  fail "expected failure when tangleguard is missing"
fi
grep -q 'tangleguard.com' "$work/stderr" ||
  fail "expected install URL on stderr, got: $(cat "$work/stderr")"

echo "PASS: tangle check script"
