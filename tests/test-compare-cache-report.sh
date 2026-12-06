#!/usr/bin/env bash
# Runs scripts/compare-cache-report against stubs of `uv` (the reference
# script and the comparer's interpreter) and `cargo` (the fixture export), so
# each case controls both outputs. The tests come first and the helpers and
# sample output below them; the last line runs everything.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/scripts/compare-cache-report"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

test_identical_tables_with_renamed_headers_match() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  run_compare --days 30
  assert_succeeds
  assert_output_has 'OK: 1,234 steps'
  assert_output_has 'section 1: 3 rows x 12 columns'
  assert_output_has 'section 2: 2 rows x 14 columns'
  assert_output_has 'section 3: 4 rows x 5 columns'
}

test_the_window_cutoff_time_is_ignored() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/since 2026-11-06T10:00:00Z/since 2026-11-06T10:00:07Z/' >"$work/report.txt"

  run_compare
  assert_succeeds
}

test_a_section_the_report_lacks_is_listed_as_not_compared() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  run_compare
  assert_succeeds
  assert_output_has 'not compared: section 4 (SESSIONS WITH cache_write_1h (2.0x WRITE RATE))'
}

test_a_cell_that_differs_fails_and_names_the_cell() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/| 91.5% |/| 91.6% |/' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'section 1, row claude-opus-4.6, column Hit%: reference 91.5%, report 91.6%'
}

test_a_renamed_header_that_differs_fails() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/NoCache\$ |   Saved/Cache$ |   Saved/' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'section 1, header'
}

test_a_section_cut_from_the_report_fails() {
  reference_output >"$work/reference.txt"
  report_output | awk '/^=== 3\./ { skip = 1 } !skip' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'report has no section 3'
  assert_output_has 'cargo clean -p copilot-powerline'
}

test_a_section_the_script_does_not_know_fails() {
  reference_output >"$work/reference.txt"
  { report_output; printf '\n=== 9. SOMETHING NEW ===\nA | B\n'; } >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'report has section 9 (SOMETHING NEW), which the script does not compare'
}

test_a_row_the_report_lacks_fails() {
  reference_output >"$work/reference.txt"
  report_output | grep -v '^gpt-5-mini ' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'section 1: reference has 3 rows, report has 2'
}

test_a_different_step_count_fails() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/1,234 steps/1,235 steps/' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'steps in the window: reference 1,234, report 1,235'
}

test_a_different_window_fails() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/last 30 days/last 7 days/' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'window: reference last 30 days, report last 7 days'
}

test_empty_outputs_fail() {
  : >"$work/reference.txt"
  : >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'nothing to compare'
}

test_a_report_without_rows_fails() {
  reference_output >"$work/reference.txt"
  echo 'No usage rows found for all history.' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'report output has no window line'
}

test_a_difference_in_repo_or_summary_fails_without_printing_them() {
  reference_output >"$work/reference.txt"
  report_output | sed -e 's/acme\/widgets  /acme\/secrets  /' -e 's/add docs/add secret docs/' >"$work/report.txt"

  run_compare
  assert_fails
  assert_output_has 'section 2, row 1a2b3c4d, column Repo: differs (values not shown)'
  assert_output_has 'section 2, row 5e6f7a8b, column Summary: differs (values not shown)'
  assert_output_lacks 'secret'
  assert_output_lacks 'acme/widgets'
}

test_the_reference_is_the_script_committed_under_tests_fixtures() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  run_compare
  assert_succeeds
  assert_reference_script "$root/tests/fixtures/copilot_cache_report.py"
}

test_a_failing_reference_fails() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  REFERENCE_STATUS=3 run_compare
  assert_fails
  assert_output_has 'the reference script failed'
}

test_a_failing_report_fails() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  REPORT_STATUS=1 run_compare
  assert_fails
  assert_output_has 'copilot-powerline report failed'
}

test_both_tools_get_the_same_flags_and_database() {
  reference_output | sed 's/TOP 15/TOP 3/' >"$work/reference.txt"
  report_output | sed 's/TOP 15/TOP 3/' >"$work/report.txt"
  touch "$work/some.db"

  run_compare --days 7 --top 3 --db "$work/some.db"

  assert_succeeds
  assert_calls "reference --days 7 --top 3 --db $work/some.db
report report --days 7 --top 3 --db $work/some.db"
}

test_flags_that_are_not_given_are_left_to_the_tools_defaults() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  run_compare
  assert_succeeds
  assert_calls "reference --db $work/profile/.copilot/session-store.db
report report --db $work/profile/.copilot/session-store.db"
}

test_a_missing_database_fails_before_running_a_tool() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  run_compare --db "$work/missing.db"
  assert_fails
  assert_output_has "Database not found: $work/missing.db"
  assert_calls ''
}

test_fixture_mode_compares_every_exported_database_over_all_history() {
  reference_output | sed 's/TOP 15/TOP 4/' >"$work/reference.txt"
  report_output | sed 's/TOP 15/TOP 4/' >"$work/report.txt"

  run_compare --fixture --top 4
  assert_succeeds
  assert_output_has 'fixture one.db: OK'
  assert_output_has 'fixture two.db: OK'
  assert_calls "cargo test --quiet --test report_wiring export_fixture_dbs -- --ignored
reference --days 0 --top 4 --db FIXTURES/one.db
report report --days 0 --top 4 --db FIXTURES/one.db
reference --days 0 --top 4 --db FIXTURES/two.db
report report --days 0 --top 4 --db FIXTURES/two.db"
}

test_fixture_mode_checks_every_database_even_after_a_difference() {
  reference_output >"$work/reference.txt"
  report_output | sed 's/1,234 steps/9 steps/' >"$work/report.txt"

  run_compare --fixture
  assert_fails
  assert_output_has 'fixture one.db: DIFFERENT'
  assert_output_has 'fixture two.db: DIFFERENT'
}

test_fixture_mode_fails_when_the_export_wrote_no_database() {
  reference_output >"$work/reference.txt"
  report_output >"$work/report.txt"

  EXPORT_WRITES_NOTHING=1 run_compare --fixture
  assert_fails
  assert_output_has 'the export test wrote no database'
  assert_calls "cargo test --quiet --test report_wiring export_fixture_dbs -- --ignored"
}

test_fixture_mode_cannot_be_combined_with_a_database_or_a_window() {
  run_compare --fixture --db "$work/some.db"
  assert_fails
  assert_output_has '--fixture and --db cannot be combined'

  run_compare --fixture --days 7
  assert_fails
  assert_output_has '--fixture always compares all history'
}

test_a_flag_that_is_not_known_or_a_value_that_is_not_a_number_is_a_usage_error() {
  run_compare --nope
  assert_fails
  assert_output_has 'usage:'

  run_compare --days seven
  assert_fails
  assert_output_has 'usage:'

  run_compare --top
  assert_fails
  assert_output_has 'usage:'
}

# Helpers.

# Runs the script with the stubs first on PATH. The reference and the report
# print the files reference.txt and report.txt, then exit with
# REFERENCE_STATUS and REPORT_STATUS. $output and $status keep the result.
run_compare() {
  local stubs="$work/stubs"
  mkdir -p "$stubs" "$work/tmp" "$work/profile/.copilot"
  : >"$work/calls.log"
  write_uv_stub "$stubs/uv"
  write_report_stub "$stubs/report"
  write_cargo_stub "$stubs/cargo"
  touch "$work/profile/.copilot/session-store.db"
  set +e
  output="$(
    HOME="$work/profile" \
      TMPDIR="$work/tmp" \
      PATH="$stubs:$PATH" \
      CALL_LOG="$work/calls.log" \
      REFERENCE_SCRIPT_LOG="$work/reference-script.log" \
      REFERENCE_FILE="$work/reference.txt" \
      REPORT_FILE="$work/report.txt" \
      REFERENCE_STATUS="${REFERENCE_STATUS:-0}" \
      REPORT_STATUS="${REPORT_STATUS:-0}" \
      EXPORT_WRITES_NOTHING="${EXPORT_WRITES_NOTHING:-}" \
      bash "$script" --bin "$stubs/report" "$@" 2>&1
  )"
  status=$?
  set -e
}

assert_succeeds() {
  if [ "$status" -ne 0 ]; then
    fail "expected exit 0, got $status"
  fi
}

assert_fails() {
  if [ "$status" -eq 0 ]; then
    fail "expected a non-zero exit"
  fi
}

assert_output_has() {
  if ! grep -qF -e "$1" <<<"$output"; then
    fail "expected the output to contain: $1"
  fi
}

assert_output_lacks() {
  if grep -qF -e "$1" <<<"$output"; then
    fail "expected the output not to contain: $1"
  fi
}

# The path of the reference script that `uv run --script` was given.
assert_reference_script() {
  local actual
  actual="$(cat "$work/reference-script.log")"
  if [ "$actual" != "$1" ]; then
    fail "the reference script was $actual, expected $1"
  fi
}

# The tool calls the stubs saw, with the fixture directory shown as FIXTURES.
assert_calls() {
  local actual
  actual="$(sed -E "s#$work/tmp/[^/]+/fixtures#FIXTURES#g" "$work/calls.log")"
  if [ "$actual" != "$1" ]; then
    fail "unexpected tool calls:
$actual
expected:
$1"
  fi
}

fail() {
  echo "FAIL (${current_test:-?}): $1" >&2
  echo "--- exit $status, output:" >&2
  echo "$output" >&2
  exit 1
}

# `uv run --script <reference> <args>` stands in for the reference script.
# `uv run --no-project --quiet python -I - <args>` runs the comparer with the
# real python3.
write_uv_stub() {
  cat >"$1" <<'EOF'
#!/usr/bin/env bash
if [ "$1 $2" = "run --script" ]; then
  echo "$3" >"$REFERENCE_SCRIPT_LOG"
  shift 3
  echo "reference $*" >>"$CALL_LOG"
  cat "$REFERENCE_FILE"
  exit "$REFERENCE_STATUS"
fi
shift
while [ "$1" != python ]; do shift; done
shift
exec python3 "$@"
EOF
  chmod +x "$1"
}

write_report_stub() {
  cat >"$1" <<'EOF'
#!/usr/bin/env bash
echo "report $*" >>"$CALL_LOG"
cat "$REPORT_FILE"
exit "$REPORT_STATUS"
EOF
  chmod +x "$1"
}

# `cargo test ... export_fixture_dbs` writes two databases to the directory
# named by COPILOT_POWERLINE_EXPORT_FIXTURES, unless told to write nothing.
write_cargo_stub() {
  cat >"$1" <<'EOF'
#!/usr/bin/env bash
echo "cargo $*" >>"$CALL_LOG"
if [ -z "$EXPORT_WRITES_NOTHING" ]; then
  touch "$COPILOT_POWERLINE_EXPORT_FIXTURES/one.db" "$COPILOT_POWERLINE_EXPORT_FIXTURES/two.db"
fi
EOF
  chmod +x "$1"
}

# What the reference script prints (section 4 is not in the report yet).
reference_output() {
  cat <<'EOF'
Report window: last 30 days (since 2026-11-06T10:00:00Z) | 1,234 model calls

=== 1. BREAKDOWN BY MODEL ===
Model                | Calls |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  0%Cache$ |   Saved$ | Misses |  Miss+$
-------------------------------------------------------------------------------------------------------------------------------
claude-opus-4.6      |  1000 | 91.5% |    1.00 |    2.00 |    3.00 |    4.00 |    10.00 |     50.00 |    40.00 |      7 |    1.50
gpt-5-mini           |   234 | 50.0% |    0.10 |    0.00 |    0.20 |    0.30 |     0.60 |      0.90 |     0.30 |      0 |    0.00
-------------------------------------------------------------------------------------------------------------------------------
TOTAL                |  1234 | 88.0% |    1.10 |    2.00 |    3.20 |    4.30 |    10.60 |     50.90 |    40.30 |      7 |    1.50

=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Calls |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ |    0%C$ | Miss | Miss+$ | Summary
------------------------------------------------------------------------------------------------------------------------------------------------------------
1a2b3c4d | 2026-11-20 | acme/widgets           | claude-opus-4.6    |   900 | 92.0% |    2.50 |   2.90 |   3.50 |    8.90 |   40.00 |    5 |   1.00 | fix the | pipe bug
5e6f7a8b | 2026-11-25 | acme/gadgets           | gpt-5-mini         |   234 | 50.0% |    0.10 |   0.20 |   0.30 |    0.60 |    0.90 |    0 |   0.00 | add docs

=== 3. PREFIX-MISS RATE BY IDLE GAP (>=10K CONTEXT, <50% PREFIX RETAINED) ===
Family     | 0-5m (miss/tot)    | 5-30m (miss/tot)   | 30-60m (miss/tot)  | >60m (miss/tot)
--------------------------------------------------------------------------------------------
Claude 5m  |   1.0% (2/200)     |  20.0% (3/15)      | -                  | -
Claude 1h  | -                  | -                  | -                  | -
OpenAI     |   0.0% (0/50)      | -                  | -                  | -
Gemini     | -                  | -                  | -                  | -

=== 4. SESSIONS WITH cache_write_1h (2.0x WRITE RATE) ===
1a2b3c4d | acme/widgets             | models=claude-opus-4.6 | calls=3 | tokens=1,000 | cost=$0.50 | fix the | pipe bug
EOF
}

# What `copilot-powerline report` prints for the same rows.
report_output() {
  cat <<'EOF'
Report window: last 30 days (since 2026-11-06T10:00:00Z) | 1,234 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
-------------------------------------------------------------------------------------------------------------------------------
claude-opus-4.6      |  1000 | 91.5% |    1.00 |    2.00 |    3.00 |    4.00 |    10.00 |     50.00 |    40.00 |      7 |    1.50
gpt-5-mini           |   234 | 50.0% |    0.10 |    0.00 |    0.20 |    0.30 |     0.60 |      0.90 |     0.30 |      0 |    0.00
-------------------------------------------------------------------------------------------------------------------------------
TOTAL                |  1234 | 88.0% |    1.10 |    2.00 |    3.20 |    4.30 |    10.60 |     50.90 |    40.30 |      7 |    1.50

=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
------------------------------------------------------------------------------------------------------------------------------------------------------------
1a2b3c4d | 2026-11-20 | acme/widgets           | claude-opus-4.6    |   900 | 92.0% |    2.50 |   2.90 |   3.50 |    8.90 |    40.00 |      5 |   1.00 | fix the | pipe bug
5e6f7a8b | 2026-11-25 | acme/gadgets           | gpt-5-mini         |   234 | 50.0% |    0.10 |   0.20 |   0.30 |    0.60 |     0.90 |      0 |   0.00 | add docs

=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
-------------------------------------------------------------------------------------------------------
Claude 5m  |   1.0% (2/200)       |  20.0% (3/15)         | -                     | -
Claude 1h  | -                    | -                     | -                     | -
OpenAI     |   0.0% (0/50)        | -                     | -                     | -
Gemini     | -                    | -                     | -                     | -
EOF
}

run_tests() {
  local name
  for name in $(declare -F | awk '$3 ~ /^test_/ { print $3 }'); do
    current_test="$name"
    "$name"
  done
  echo "PASS: compare-cache-report"
}

run_tests
