//! Runs `copilot-powerline report` against a throwaway `HOME` and invented
//! usage rows. `main` routes the subcommand, so unit tests cannot see it.
#![cfg(unix)]

mod common;

use common::Sandbox;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::Output;

#[test]
fn test_report_prints_the_breakdown_by_model_and_the_most_expensive_sessions() {
    let sandbox = Sandbox::new();

    assert_eq!(
        report_of_fixture(&sandbox, &[]),
        format!(
            "{EXPECTED_BY_MODEL}\n{EXPECTED_BY_SESSION}\n{EXPECTED_BY_STEP_GAP}\n{EXPECTED_ONE_HOUR_WRITES}"
        )
    );
}

#[test]
fn test_report_lists_the_most_expensive_sessions_asked_for() {
    let sandbox = Sandbox::new();

    assert_eq!(
        report_of_fixture(&sandbox, &["--top", "2"]),
        format!(
            "{EXPECTED_BY_MODEL}\n{EXPECTED_TOP_2}\n{EXPECTED_BY_STEP_GAP}\n{EXPECTED_ONE_HOUR_WRITES}"
        )
    );
}

#[test]
fn test_report_prints_the_prefix_loss_rate_by_step_gap_of_every_family_and_bucket() {
    let sandbox = Sandbox::new();
    let db = step_gap_fixture_db(&sandbox);

    let report = report_of(&sandbox, &db, &[]);

    assert_eq!(step_gap_section(&report), EXPECTED_STEP_GAP_FIXTURE_TABLE);
}

#[test]
fn test_report_without_one_hour_cache_writes_leaves_their_section_out() {
    let sandbox = Sandbox::new();
    let db = sandbox.home().join("no-1h.db");
    db_with_step_at(&db, "2026-11-01T10:00:00.000Z");

    let report = report_of(&sandbox, &db, &[]);

    assert!(report.contains("=== 3."), "{report}");
    assert!(!report.contains("=== 4."), "{report}");
    assert!(
        report.ends_with("| -\n") && !report.ends_with("\n\n"),
        "the report ends with the last row of section 3: {report}"
    );
}

#[test]
fn test_report_reads_the_default_database() {
    let sandbox = Sandbox::new();
    let db = sandbox.copilot_dir().join("session-store.db");
    db_with_step_at(&db, "2026-11-01T10:00:00.000Z");

    let output = sandbox.run(&["report", "--days", "0"]);

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stdout(&output).starts_with("Report window: all history | 1 steps\n"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_report_covers_the_last_30_days_by_default() {
    let sandbox = Sandbox::new();
    let db = sandbox.home().join("window.db");
    let conn = db_with_step_at(&db, "2000-01-01T00:00:00.000Z");
    let recent = conn
        .query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-1 day')",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap();
    insert_step(&conn, &recent);

    let output = sandbox.run(&["report", "--db", db.to_str().unwrap()]);

    assert!(output.status.success(), "{}", stderr(&output));
    let first_line = stdout(&output).lines().next().unwrap().to_string();
    assert!(
        first_line.starts_with("Report window: last 30 days (since ")
            && first_line.ends_with("Z) | 1 steps"),
        "{first_line}"
    );
}

#[test]
fn test_report_without_a_database_fails() {
    let sandbox = Sandbox::new();

    let output = sandbox.run(&["report"]);

    assert_eq!(output.status.code(), Some(1));
    let expected = format!(
        "Database not found: {}\n",
        sandbox.copilot_dir().join("session-store.db").display()
    );
    assert_eq!(stderr(&output), expected);
    assert_eq!(stdout(&output), "");
}

#[test]
fn test_report_without_matching_rows_says_so() {
    let sandbox = Sandbox::new();
    let db = sandbox.home().join("empty.db");
    db_with_step_at(&db, "2000-01-01T00:00:00.000Z");

    let recent = sandbox.run(&["report", "--days", "7", "--db", db.to_str().unwrap()]);

    assert!(recent.status.success(), "{}", stderr(&recent));
    assert!(
        stdout(&recent).starts_with("No usage rows found for last 7 days (since "),
        "{}",
        stdout(&recent)
    );
}

#[test]
fn test_report_skips_rows_without_token_details() {
    let sandbox = Sandbox::new();
    let db = sandbox.home().join("no-details.db");
    let conn = create_usage_db(&db);
    conn.execute(
        "INSERT INTO assistant_usage_events (session_id, model, total_nano_aiu, created_at)
         VALUES ('s1', 'm', 5, '2026-11-01T10:00:00.000Z')",
        [],
    )
    .unwrap();

    let output = sandbox.run(&["report", "--days", "0", "--db", db.to_str().unwrap()]);

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "No usage rows found for all history.\n");
}

#[test]
fn test_report_rejects_status_line_flags() {
    let sandbox = Sandbox::new();

    for args in [
        &["--init", "report"][..],
        &["--toggle", "report"],
        &["--style", "plain", "report"],
        &["report", "--style", "plain"],
    ] {
        let output = sandbox.run(args);

        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(stdout(&output), "", "{args:?}");
        assert!(
            stderr(&output).starts_with("error:"),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    assert!(!sandbox.copilot_dir().join("powerline.toml").exists());
}

#[test]
fn test_report_of_a_session_lists_the_steps_worth_a_look() {
    let sandbox = Sandbox::new();
    let db = session_fixture_db(&sandbox);

    let report = report_of(&sandbox, &db, &["--session", "d1"]);

    assert_eq!(
        report,
        format!("{EXPECTED_SESSION_BY_MODEL}\n{EXPECTED_SESSION_STEPS}")
    );
}

#[test]
fn test_report_of_a_session_lists_every_step_when_asked_for_all() {
    let sandbox = Sandbox::new();
    let db = session_fixture_db(&sandbox);

    let report = report_of(&sandbox, &db, &["--session", "d1", "--all-steps"]);

    assert_eq!(
        report,
        format!("{EXPECTED_SESSION_BY_MODEL}\n{EXPECTED_SESSION_ALL_STEPS}")
    );
}

#[test]
fn test_report_of_a_session_ignores_the_days_and_the_top() {
    let sandbox = Sandbox::new();
    let db = session_fixture_db(&sandbox);

    let output = sandbox.run(&[
        "report",
        "--days",
        "1",
        "--top",
        "1",
        "--session",
        "d1",
        "--db",
        db.to_str().unwrap(),
    ]);

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!("{EXPECTED_SESSION_BY_MODEL}\n{EXPECTED_SESSION_STEPS}")
    );
}

#[test]
fn test_report_of_an_ambiguous_session_prefix_lists_the_matches_and_exits_2() {
    let sandbox = Sandbox::new();
    let db = session_fixture_db(&sandbox);

    let output = sandbox.run(&["report", "--session", "d", "--db", db.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stderr(&output),
        "\
Session prefix 'd' matches 2 Sessions; give a longer prefix:
  d1-alpha (invented-org/drill-down): Invented drill-down summary
  d2-beta (beta-dir): \n"
    );
}

#[test]
fn test_report_of_a_session_prefix_that_matches_nothing_says_so() {
    let sandbox = Sandbox::new();
    let db = session_fixture_db(&sandbox);

    let report = report_of(&sandbox, &db, &["--session", "zz"]);

    assert_eq!(report, "No usage rows found for session prefix 'zz'.\n");
}

#[test]
fn test_report_of_a_session_matches_the_prefix_literally() {
    let sandbox = Sandbox::new();
    let db = sandbox.home().join("wildcards.db");
    let conn = create_usage_db(&db);
    for session in ["a%b-1", "a_c-2", "abc-3"] {
        conn.execute(
            "INSERT INTO assistant_usage_events (session_id, model, token_details_json, created_at)
             VALUES (?1, 'm', ?2, '2026-11-01T10:00:00.000Z')",
            (
                session,
                r#"[{"batchSize":1,"costPerBatch":1,"tokenCount":1,"tokenType":"input"}]"#,
            ),
        )
        .unwrap();
    }

    for (prefix, session) in [("a%", "a%b-1"), ("a_", "a_c-2"), ("ab", "abc-3")] {
        let report = report_of(&sandbox, &db, &["--session", prefix]);

        assert!(
            report.starts_with(&format!(
                "Report window: session prefix '{prefix}' | 1 steps\n"
            )),
            "{prefix}: {report}"
        );
        assert!(
            report.contains(&format!("\nSession {session} (unknown): \n")),
            "{prefix}: {report}"
        );
    }
}

#[test]
fn test_report_of_a_session_without_a_database_fails() {
    let sandbox = Sandbox::new();

    let output = sandbox.run(&["report", "--session", "d1"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("Database not found: "),
        "{}",
        stderr(&output)
    );
}

#[test]
fn test_report_lists_all_steps_only_of_a_session() {
    let sandbox = Sandbox::new();

    let output = sandbox.run(&["report", "--all-steps"]);

    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).starts_with("error:"), "{}", stderr(&output));
}

/// Not a test of the report: copies the three fixture databases into the
/// directory named by `COPILOT_POWERLINE_EXPORT_FIXTURES`, so that
/// `scripts/compare-cache-report --fixture` can run the reference script on
/// them. Skipped by `cargo test` unless asked for with `--ignored`. The
/// Session of `session_fixture_db` to compare is `d1`.
#[test]
#[ignore = "run by scripts/compare-cache-report --fixture"]
fn export_fixture_dbs() {
    let dir = PathBuf::from(
        std::env::var_os("COPILOT_POWERLINE_EXPORT_FIXTURES").expect(
            "COPILOT_POWERLINE_EXPORT_FIXTURES names the directory to copy the databases to",
        ),
    );
    let sandbox = Sandbox::new();

    std::fs::copy(fixture_db(&sandbox), dir.join("sessions.db")).unwrap();
    std::fs::copy(step_gap_fixture_db(&sandbox), dir.join("step-gaps.db")).unwrap();
    std::fs::copy(session_fixture_db(&sandbox), dir.join("session.db")).unwrap();
}

// Helpers.

/// What the reference script `copilot_cache_report.py --days 0`, attached
/// to #204, prints as section 1 for `fixture_db`, in the glossary's words:
/// `steps` and `Steps` for `model calls` and `Calls`, and `NoCache$`,
/// `Losses` and `Loss$` for `0%Cache$`, `Misses` and `Miss+$`.
const EXPECTED_BY_MODEL: &str = "\
Report window: all history | 19 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-large         |     8 | 21.0% |    0.64 |    1.27 |    0.04 |    0.22 |     2.17 |      2.17 |     0.01 |      3 |    0.73
gpt-medium           |     3 | 22.9% |    0.15 |    0.00 |    0.00 |    0.04 |     0.20 |      0.24 |     0.04 |      1 |    0.05
gemini-small         |     5 | 28.0% |    0.20 |    0.00 |    0.02 |    0.03 |     0.14 |      0.31 |     0.16 |      2 |    0.04
invented-large-v2    |     2 |  0.0% |    0.06 |    0.00 |    0.00 |    0.03 |     0.08 |      0.08 |     0.00 |      1 |    0.03
tiny                 |     1 |  0.0% |    0.01 |    0.00 |    0.00 |    0.00 |     0.01 |      0.01 |     0.00 |      0 |    0.00
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |    19 | 21.8% |    1.06 |    1.27 |    0.07 |    0.32 |     2.60 |      2.81 |     0.21 |      7 |    0.85
";

/// What the reference script prints as section 2 for `fixture_db`, in the
/// glossary's words: `Steps` for `Calls`, and `NoCache$`, `Losses` and
/// `Loss$` for `0%C$`, `Miss` and `Miss+$`. The No-Cache Price and Prefix
/// Loss columns are three characters wider, the length the new words need.
/// A Session without a summary ends its row with the separator's space.
const EXPECTED_BY_SESSION: &str = "\
=== 2. TOP 15 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
----------------------------------------------------------------------------------------------------------------------------------------------------------------
s1       | 2026-11-01 | invented-org/invented- | claude-large       |     8 | 21.0% |    1.91 |   0.04 |   0.22 |    2.17 |     2.17 |      3 |   0.73 | Invented summary of the first Session, long enough
s2       | 2026-11-02 | invented-app           | gemini-small+1     |     8 | 24.8% |    0.35 |   0.02 |   0.07 |    0.34 |     0.54 |      3 |   0.09 |\x20
c3d4e5f6 | 2026-11-03 | unknown                | invented-large-+1  |     3 |  0.0% |    0.07 |   0.00 |   0.03 |    0.09 |     0.09 |      1 |   0.03 |\x20
";

/// What the reference script prints as section 2 with `--top 2`.
const EXPECTED_TOP_2: &str = "\
=== 2. TOP 2 MOST EXPENSIVE SESSIONS ===
Session  | Date       | Repo                   | Model              | Steps |  Hit% |  In+Wr$ |  Read$ |   Out$ | Actual$ | NoCache$ | Losses |  Loss$ | Summary
----------------------------------------------------------------------------------------------------------------------------------------------------------------
s1       | 2026-11-01 | invented-org/invented- | claude-large       |     8 | 21.0% |    1.91 |   0.04 |   0.22 |    2.17 |     2.17 |      3 |   0.73 | Invented summary of the first Session, long enough
s2       | 2026-11-02 | invented-app           | gemini-small+1     |     8 | 24.8% |    0.35 |   0.02 |   0.07 |    0.34 |     0.54 |      3 |   0.09 |\x20
";

/// What the reference script prints as section 3 for `fixture_db`, in the
/// glossary's words: `PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K
/// TOKENS)` for `PREFIX-MISS RATE BY IDLE GAP (>=10K CONTEXT, <50% PREFIX
/// RETAINED)`, and `<bucket> (losses/steps)` for `<bucket> (miss/tot)`. Each
/// bucket column is three characters wider, the length the new header needs,
/// and the last one is not padded.
const EXPECTED_BY_STEP_GAP: &str = "\
=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
--------------------------------------------------------------------------------------------------------
Claude 5m  |  33.3% (1/3)          | 100.0% (1/1)          | -                     | -
Claude 1h  | 100.0% (1/1)          | -                     | -                     | -
OpenAI     |   0.0% (0/1)          | 100.0% (1/1)          | -                     | -
Gemini     |  66.7% (2/3)          | -                     | -                     | -
";

/// What the reference script prints as section 4 for `fixture_db`, in the
/// glossary's words: `SESSIONS WITH cache_write_1h` without `(2.0x WRITE
/// RATE)`, and `steps` for `calls`. The Session id is padded to 8
/// characters, as in section 2. Only one of the Steps of `s1` wrote 1-hour
/// entries.
const EXPECTED_ONE_HOUR_WRITES: &str = "\
=== 4. SESSIONS WITH cache_write_1h ===
s1       | invented-org/invented-re | models=claude-large | steps=1 | tokens=40,000 | cost=$0.40 | Invented summary of the first Session, long enough
";

/// What the reference script prints as section 3 for `step_gap_fixture_db`, in
/// the words of `EXPECTED_BY_STEP_GAP`.
const EXPECTED_STEP_GAP_FIXTURE_TABLE: &str = "\
=== 3. PREFIX LOSS RATE BY STEP GAP (PROMPTS OF >=10K TOKENS) ===
Family     | 0-5m (losses/steps)   | 5-30m (losses/steps)  | 30-60m (losses/steps) | >60m (losses/steps)
--------------------------------------------------------------------------------------------------------
Claude 5m  |  66.7% (4/6)          |  60.0% (3/5)          |  50.0% (1/2)          |   0.0% (0/1)
Claude 1h  |  50.0% (2/4)          | -                     | -                     | 100.0% (1/1)
OpenAI     |   6.2% (1/16)         |  50.0% (1/2)          | -                     | -
Gemini     |  66.7% (2/3)          |  18.8% (3/16)         | -                     | 100.0% (1/1)
";

/// What the reference script `copilot_cache_report.py --session d1` prints
/// for `session_fixture_db` up to its drill-down, in the glossary's words.
const EXPECTED_SESSION_BY_MODEL: &str = "\
Report window: session prefix 'd1' | 11 steps

=== 1. BREAKDOWN BY MODEL ===
Model                | Steps |  Hit% |  Input$ |  Write$ |   Read$ |    Out$ |  Actual$ |  NoCache$ |   Saved$ | Losses |   Loss$
---------------------------------------------------------------------------------------------------------------------------------
claude-large         |    10 | 64.8% |    0.09 |    0.71 |    0.10 |    0.15 |     1.45 |      1.67 |     0.22 |      1 |    0.31
gpt-medium           |     1 |  0.0% |    0.01 |    0.00 |    0.00 |    0.01 |     0.02 |      0.02 |     0.00 |      0 |    0.00
---------------------------------------------------------------------------------------------------------------------------------
TOTAL                |    11 | 62.3% |    0.11 |    0.71 |    0.10 |    0.16 |     1.47 |      1.69 |     0.22 |      1 |    0.31
";

/// The reference script's drill-down for `--session d1`, in the glossary's
/// words: STEP-BY-STEP for TURN-BY-TURN, `NoCache`, `Losses` and `Loss` for
/// `0%-cache`, `Misses` and `Extra miss cost`, and `<< LOSS` for `<< MISS`.
const EXPECTED_SESSION_STEPS: &str = "\
=== STEP-BY-STEP BREAKDOWN ===

Session d1-alpha (invented-org/drill-down): Invented drill-down summary
Actual=$1.47 | NoCache=$1.69 | Saved=$0.22 | Losses=1 | Loss=$0.31
  #  1 09:00:00Z | gap   start | claude-large       | prompt= 32,000 rd=      0 wr= 30,000 in= 2,000 out=  500 | $0.210
  #  4 09:06:00Z | gap    5.0m | claude-large       | prompt= 33,100 rd= 33,000 wr=      0 in=   100 out=  300 | $0.025
  #  6 09:11:30Z | gap   10.0m | claude-large       | prompt= 18,600 rd= 15,500 wr=  3,000 in=   100 out=  200 | $0.040
  #  7 09:12:00Z | gap    1.0m | claude-large       | prompt= 41,200 rd=  1,000 wr= 40,000 in=   200 out=  300 | $0.090 << LOSS
  #  8 09:12:30Z | gap    0.5m | claude-large       | prompt= 41,300 rd= 41,200 wr=      0 in=   100 out=  900 | $0.400
";

/// The same with `--all-turns`.
const EXPECTED_SESSION_ALL_STEPS: &str = "\
=== STEP-BY-STEP BREAKDOWN ===

Session d1-alpha (invented-org/drill-down): Invented drill-down summary
Actual=$1.47 | NoCache=$1.69 | Saved=$0.22 | Losses=1 | Loss=$0.31
  #  1 09:00:00Z | gap   start | claude-large       | prompt= 32,000 rd=      0 wr= 30,000 in= 2,000 out=  500 | $0.210
  #  2 09:01:00Z | gap    1.0m | claude-large       | prompt= 33,100 rd= 32,000 wr=  1,000 in=   100 out=  400 | $0.033
  #  3 09:01:30Z | gap   start | claude-large       | prompt= 15,500 rd=      0 wr= 15,000 in=   500 out=  200 | $0.101
  #  4 09:06:00Z | gap    5.0m | claude-large       | prompt= 33,100 rd= 33,000 wr=      0 in=   100 out=  300 | $0.025
  #  5 09:10:59Z | gap    5.0m | claude-large       | prompt= 33,200 rd= 33,100 wr=      0 in=   100 out=  300 | $0.025
  #  6 09:11:30Z | gap   10.0m | claude-large       | prompt= 18,600 rd= 15,500 wr=  3,000 in=   100 out=  200 | $0.040
  #  7 09:12:00Z | gap    1.0m | claude-large       | prompt= 41,200 rd=  1,000 wr= 40,000 in=   200 out=  300 | $0.090 << LOSS
  #  8 09:12:30Z | gap    0.5m | claude-large       | prompt= 41,300 rd= 41,200 wr=      0 in=   100 out=  900 | $0.400
  #  9 09:13:00Z | gap    0.5m | claude-large       | prompt= 41,400 rd= 41,300 wr=      0 in=   100 out=  900 | $0.400
  # 10 09:13:30Z | gap    0.5m | claude-large       | prompt= 15,000 rd=      0 wr=      0 in=15,000 out=2,000 | $0.125
  # 11 09:14:00Z | gap   start | gpt-medium         | prompt= 12,000 rd=      0 wr=      0 in=12,000 out=  700 | $0.022
";

/// Rates in nano AIU per million tokens, as Copilot records them.
const LARGE: Rates = Rates {
    input: 500_000_000_000,
    cache_read: 50_000_000_000,
    cache_write: 625_000_000_000,
    cache_write_1h: 1_000_000_000_000,
    output: 2_500_000_000_000,
};
const MEDIUM: Rates = Rates {
    input: 125_000_000_000,
    cache_read: 12_500_000_000,
    cache_write: 0,
    cache_write_1h: 0,
    output: 1_000_000_000_000,
};
const SMALL: Rates = Rates {
    input: 300_000_000_000,
    cache_read: 75_000_000_000,
    cache_write: 0,
    cache_write_1h: 0,
    output: 2_500_000_000_000,
};

struct Rates {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    cache_write_1h: u64,
    output: u64,
}

impl Rates {
    fn of(&self, token_type: &str) -> u64 {
        match token_type {
            "input" => self.input,
            "cache_read" => self.cache_read,
            "cache_write" => self.cache_write,
            "cache_write_1h" => self.cache_write_1h,
            _ => self.output,
        }
    }

    /// Token details for `counts`, each priced at these rates.
    fn tokens(&self, counts: &[(&'static str, u64)]) -> Vec<(&'static str, u64, u64)> {
        counts
            .iter()
            .map(|&(token_type, count)| (token_type, count, self.of(token_type)))
            .collect()
    }
}

/// A database of invented Steps over three Sessions, five models and a
/// sub-agent, with Prefix Losses paid at each of the three rates. The first
/// Session has a repository, the second only a working directory, and the
/// third no `sessions` row.
fn fixture_db(sandbox: &Sandbox) -> PathBuf {
    let path = sandbox.home().join("fixture.db");
    let conn = create_usage_db(&path);
    let large = "claude-large";
    let medium = "gpt-medium";
    let small = "gemini-small";
    let steps = [
        Step {
            created_at: "2026-11-01T10:00:00.000Z",
            session: "s1",
            agent: None,
            model: large,
            initiator: "user",
            total: Some(42_500_000_000),
            tokens: LARGE.tokens(&[("input", 2_000), ("cache_write", 60_000), ("output", 1_500)]),
        },
        Step {
            created_at: "2026-11-01T10:01:00.000Z",
            session: "s1",
            agent: None,
            model: large,
            initiator: "agent",
            total: Some(8_000_000_000),
            tokens: LARGE.tokens(&[
                ("input", 100),
                ("cache_read", 60_000),
                ("cache_write", 5_000),
                ("output", 800),
            ]),
        },
        // Prefix Loss paid at the cache_write rate.
        Step {
            created_at: "2026-11-01T10:30:00.000Z",
            session: "s1",
            agent: None,
            model: large,
            initiator: "user",
            total: None,
            tokens: LARGE.tokens(&[
                ("input", 50),
                ("cache_read", 1_000),
                ("cache_write", 70_000),
                ("output", 900),
            ]),
        },
        // A sub-agent's first Step, then a Prefix Loss paid at the cache_write_1h rate.
        Step {
            created_at: "2026-11-01T10:31:00.000Z",
            session: "s1",
            agent: Some("task-1"),
            model: large,
            initiator: "sub-agent",
            total: Some(16_250_000_000),
            tokens: LARGE.tokens(&[("input", 30_000), ("output", 500)]),
        },
        Step {
            created_at: "2026-11-01T10:32:00.000Z",
            session: "s1",
            agent: Some("task-1"),
            model: large,
            initiator: "sub-agent",
            total: None,
            tokens: LARGE.tokens(&[
                ("input", 10),
                ("cache_read", 0),
                ("cache_write_1h", 40_000),
                ("output", 700),
            ]),
        },
        // A compaction is never a Prefix Loss, but it is the next Step's previous prompt.
        Step {
            created_at: "2026-11-01T10:40:00.000Z",
            session: "s1",
            agent: None,
            model: large,
            initiator: "compaction",
            total: Some(50_000_000_000),
            tokens: LARGE.tokens(&[("input", 80_000), ("output", 4_000)]),
        },
        // Prefix Loss paid at the input rate.
        Step {
            created_at: "2026-11-01T10:41:00.000Z",
            session: "s1",
            agent: None,
            model: large,
            initiator: "user",
            total: Some(9_000_000_000),
            tokens: LARGE.tokens(&[
                ("input", 15_000),
                ("cache_read", 2_000),
                ("cache_write", 3_000),
                ("output", 300),
            ]),
        },
        Step {
            created_at: "2026-11-01T10:45:00.000Z",
            session: "s1",
            agent: Some(""),
            model: large,
            initiator: "agent",
            total: Some(3_100_000_000),
            tokens: LARGE.tokens(&[
                ("input", 500),
                ("cache_read", 19_000),
                ("cache_write", 2_000),
                ("output", 250),
            ]),
        },
        // Session s2: no billed totals, a Prefix Loss, then a Step reading exactly half.
        Step {
            created_at: "2026-11-02T09:00:00.000Z",
            session: "s2",
            agent: None,
            model: medium,
            initiator: "user",
            total: None,
            tokens: MEDIUM.tokens(&[("input", 50_000), ("output", 2_000)]),
        },
        Step {
            created_at: "2026-11-02T09:05:00.000Z",
            session: "s2",
            agent: None,
            model: medium,
            initiator: "agent",
            total: None,
            tokens: MEDIUM.tokens(&[("input", 45_000), ("cache_read", 9_000), ("output", 1_000)]),
        },
        Step {
            created_at: "2026-11-02T09:06:00.000Z",
            session: "s2",
            agent: None,
            model: medium,
            initiator: "agent",
            total: None,
            tokens: MEDIUM.tokens(&[("input", 26_000), ("cache_read", 27_000), ("output", 1_200)]),
        },
        // Prompts around the 10,000-token minimum.
        Step {
            created_at: "2026-11-02T09:10:00.000Z",
            session: "s2",
            agent: None,
            model: small,
            initiator: "user",
            total: Some(400_000_000),
            tokens: SMALL.tokens(&[("input", 9_999), ("output", 400)]),
        },
        Step {
            created_at: "2026-11-02T09:11:00.000Z",
            session: "s2",
            agent: None,
            model: small,
            initiator: "agent",
            total: Some(450_000_000),
            tokens: SMALL.tokens(&[("input", 12_000), ("cache_read", 0), ("output", 300)]),
        },
        Step {
            created_at: "2026-11-02T09:12:00.000Z",
            session: "s2",
            agent: None,
            model: small,
            initiator: "agent",
            total: Some(380_000_000),
            tokens: SMALL.tokens(&[("input", 10_000), ("cache_read", 0), ("output", 200)]),
        },
        // Two Steps recorded at the same time are read in id order.
        Step {
            created_at: "2026-11-02T09:13:00.000Z",
            session: "s2",
            agent: None,
            model: small,
            initiator: "agent",
            total: None,
            tokens: SMALL.tokens(&[("input", 30_000), ("cache_read", 1_000), ("output", 100)]),
        },
        Step {
            created_at: "2026-11-02T09:13:00.000Z",
            session: "s2",
            agent: None,
            model: small,
            initiator: "agent",
            total: None,
            tokens: SMALL.tokens(&[("input", 5_000), ("cache_read", 25_000), ("output", 100)]),
        },
        // Session c3d4e5f6-…: two models, the one with more Steps named first.
        // Its third Step is a Prefix Loss paid at the input rate.
        Step {
            created_at: "2026-11-03T08:00:00.000Z",
            session: "c3d4e5f6-0000-4000-8000-000000000003",
            agent: None,
            model: "invented-large-v2",
            initiator: "user",
            total: None,
            tokens: SMALL.tokens(&[("input", 10_000), ("output", 500)]),
        },
        Step {
            created_at: "2026-11-03T08:01:00.000Z",
            session: "c3d4e5f6-0000-4000-8000-000000000003",
            agent: None,
            model: "tiny",
            initiator: "agent",
            total: None,
            tokens: SMALL.tokens(&[("input", 2_000), ("output", 100)]),
        },
        Step {
            created_at: "2026-11-03T08:02:00.000Z",
            session: "c3d4e5f6-0000-4000-8000-000000000003",
            agent: None,
            model: "invented-large-v2",
            initiator: "agent",
            total: None,
            tokens: SMALL.tokens(&[("input", 10_000), ("output", 500)]),
        },
    ];
    for step in &steps {
        step.insert(&conn);
    }
    conn.execute(
        "INSERT INTO sessions (id, cwd, repository, summary) VALUES
            ('s1', '/work/demo', 'invented-org/invented-report',
             '  Invented summary of the first Session, long enough\nto be cut off at fifty characters\n'),
            ('s2', '/work/ada/invented-app/', NULL, NULL)",
        [],
    )
    .unwrap();
    path
}

/// The first instant of every Session in `step_gap_fixture_db`.
const STEP_GAP_FIXTURE_START: &str = "2026-11-04T08:00:00";

/// Uncached input tokens of a prompt too small to be compared.
const BELOW_MINIMUM: u64 = 9_999;

/// The prompt every `Shape` sends: twice the 10,000-token minimum.
const PROMPT: u64 = 20_000;

/// A database of invented Steps whose Step Gaps fall on and around the
/// bounds of every bucket, across the four families and the groups that
/// make the previous Step: sub-agents, compactions, prompts around the
/// minimum, and a model of no family.
fn step_gap_fixture_db(sandbox: &Sandbox) -> PathBuf {
    let path = sandbox.home().join("step-gap-fixture.db");
    let conn = create_usage_db(&path);
    let main_agent = |session, model, rates| Group {
        session,
        agent: None,
        model,
        rates,
    };
    let claude = |session| main_agent(session, "claude-large", &LARGE);

    // Step Gaps of 299, 300, 1,799, 1,800, 3,599 and 3,600 seconds, each the
    // other way round from the one before: lost, kept, lost, kept, lost, kept.
    insert_chain(
        &conn,
        &claude("g1"),
        &[
            lost(0),
            lost(299),
            kept(599),
            lost(2_398),
            kept(4_198),
            lost(7_797),
            kept(11_397),
        ],
    );
    // 1-hour cache writes, with a Step Gap of over an hour.
    insert_chain(
        &conn,
        &claude("g2"),
        &[lost_1h(0), lost_1h(10), kept_1h(20), lost_1h(3_720)],
    );
    // Only the Step's own cache writes decide its family.
    insert_chain(
        &conn,
        &claude("g3"),
        &[lost(0), lost_1h(60), lost(120), kept_1h(180)],
    );
    // The previous Step is the one of the same agent: the sub-agent's Steps
    // are 250 and 100 seconds from the main agent's, and 350 from their own.
    // A compaction is never counted, but starts the next Step Gap. An empty
    // agent id is the main agent.
    let sub_agent = Group {
        agent: Some("task-1"),
        ..claude("g4")
    };
    insert_chain(
        &conn,
        &claude("g4"),
        &[
            lost(0),
            lost(350),
            lost(1_100).initiator("compaction"),
            lost(1_130),
        ],
    );
    insert_chain(&conn, &sub_agent, &[lost(100), kept(450)]);
    insert_chain(
        &conn,
        &Group {
            agent: Some(""),
            ..claude("g4")
        },
        &[kept(1_160)],
    );
    // Prompts just under and at the minimum: only the last Step is counted.
    insert_chain(
        &conn,
        &claude("g5"),
        &[
            uncached(0, BELOW_MINIMUM),
            lost(60),
            uncached(120, BELOW_MINIMUM),
            uncached(180, 10_000),
            uncached(240, 10_000),
        ],
    );
    // A Step Gap of 299.999 seconds, then one of exactly 300.
    insert_chain(
        &conn,
        &claude("g8"),
        &[
            lost(0),
            kept(0).at_millis(299_999),
            lost(0).at_millis(599_999),
        ],
    );
    // Sixteen counted Steps with one Prefix Loss: 1/16 is 6.25%, a tie.
    let mut chain = vec![lost(0), lost(60)];
    chain.extend((2..=16).map(|step| kept(step * 60)));
    chain.extend([lost(1_360), kept(1_760)]);
    insert_chain(&conn, &main_agent("g6", "gpt-medium", &MEDIUM), &chain);
    // Sixteen counted Steps with three Prefix Losses: 3/16 is 18.75%.
    let mut chain = vec![lost(0)];
    chain.extend((1..=16).map(|step| {
        if [1, 5, 9].contains(&step) {
            lost(step * 600)
        } else {
            kept(step * 600)
        }
    }));
    chain.extend([lost(9_630), lost(9_660), kept(9_690), lost(16_890)]);
    insert_chain(&conn, &main_agent("g7", "gemini-small", &SMALL), &chain);
    // Counted by the rule, but a model of no family has no row.
    insert_chain(
        &conn,
        &main_agent("g9", "invented-large-v2", &SMALL),
        &[lost(0), lost(60), lost(120)],
    );
    path
}

/// The Steps of one Session, agent and model, whose previous Step is the one
/// before it in the group.
struct Group {
    session: &'static str,
    agent: Option<&'static str>,
    model: &'static str,
    rates: &'static Rates,
}

/// The tokens of a Step, all of them sending a prompt of `PROMPT` tokens
/// except `Uncached`.
enum Shape {
    /// Reads nothing from the Prompt Cache.
    Lost,
    /// Reads almost the whole prompt.
    Kept,
    /// Like `Lost`, with the prompt written as 1-hour cache writes.
    Lost1h,
    /// Like `Kept`, with some 1-hour cache writes.
    Kept1h,
    /// A prompt of the given tokens, all uncached.
    Uncached(u64),
}

impl Shape {
    fn tokens(&self) -> Vec<(&'static str, u64)> {
        match self {
            Self::Lost => vec![("input", PROMPT), ("output", 100)],
            Self::Kept => vec![("input", 100), ("cache_read", 19_900), ("output", 100)],
            Self::Lost1h => vec![("input", 10), ("cache_write_1h", 19_990), ("output", 100)],
            Self::Kept1h => vec![
                ("input", 100),
                ("cache_read", 19_800),
                ("cache_write_1h", 100),
                ("output", 100),
            ],
            Self::Uncached(tokens) => vec![("input", *tokens), ("output", 100)],
        }
    }
}

/// A Step recorded `at_ms` after `STEP_GAP_FIXTURE_START`.
struct Timed {
    at_ms: u64,
    initiator: &'static str,
    shape: Shape,
}

impl Timed {
    fn new(at_secs: u64, shape: Shape) -> Self {
        Self {
            at_ms: at_secs * 1_000,
            initiator: "agent",
            shape,
        }
    }

    fn at_millis(self, at_ms: u64) -> Self {
        Self { at_ms, ..self }
    }

    fn initiator(self, initiator: &'static str) -> Self {
        Self { initiator, ..self }
    }
}

fn lost(at_secs: u64) -> Timed {
    Timed::new(at_secs, Shape::Lost)
}

fn kept(at_secs: u64) -> Timed {
    Timed::new(at_secs, Shape::Kept)
}

fn lost_1h(at_secs: u64) -> Timed {
    Timed::new(at_secs, Shape::Lost1h)
}

fn kept_1h(at_secs: u64) -> Timed {
    Timed::new(at_secs, Shape::Kept1h)
}

fn uncached(at_secs: u64, tokens: u64) -> Timed {
    Timed::new(at_secs, Shape::Uncached(tokens))
}

fn insert_chain(conn: &Connection, group: &Group, steps: &[Timed]) {
    for timed in steps {
        let created_at: String = conn
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1, ?2)",
                (
                    STEP_GAP_FIXTURE_START,
                    format!(
                        "+{}.{:03} seconds",
                        timed.at_ms / 1_000,
                        timed.at_ms % 1_000
                    ),
                ),
                |row| row.get(0),
            )
            .unwrap();
        Step {
            created_at: &created_at,
            session: group.session,
            agent: group.agent,
            model: group.model,
            initiator: timed.initiator,
            total: None,
            tokens: group.rates.tokens(&timed.shape.tokens()),
        }
        .insert(conn);
    }
}

/// A database of two Sessions whose ids start with `d`. The Steps of the
/// first, `d1-alpha`, each meet one rule of the Step-by-Step breakdown, or
/// just miss it: the first Step, a Step Gap of exactly 5 minutes and one just
/// under, a cost of exactly $0.40 and one just under, a Prefix Loss, and a
/// sub-agent's Steps, which count in the Session's positions but form their
/// own group. The second Session, `d2-beta`, is recorded in between.
fn session_fixture_db(sandbox: &Sandbox) -> PathBuf {
    let path = sandbox.home().join("session-fixture.db");
    let conn = create_usage_db(&path);
    conn.execute_batch(
        "INSERT INTO sessions (id, cwd, repository, summary) VALUES
            ('d1-alpha', NULL, 'invented-org/drill-down', 'Invented drill-down summary'),
            ('d2-beta', '/invented/beta-dir', NULL, NULL);",
    )
    .unwrap();
    let large = "claude-large";
    let medium = "gpt-medium";
    let d1 = |created_at, agent, model, initiator, total, tokens| Step {
        created_at,
        session: "d1-alpha",
        agent,
        model,
        initiator,
        total,
        tokens,
    };
    let steps = [
        // 1: the first Step.
        d1(
            "2026-11-02T09:00:00.000Z",
            None,
            large,
            "user",
            None,
            LARGE.tokens(&[("input", 2_000), ("cache_write", 30_000), ("output", 500)]),
        ),
        // 2: a minute later, cheap, kept its prefix.
        d1(
            "2026-11-02T09:01:00.000Z",
            None,
            large,
            "agent",
            None,
            LARGE.tokens(&[
                ("input", 100),
                ("cache_read", 32_000),
                ("cache_write", 1_000),
                ("output", 400),
            ]),
        ),
        // 3: the sub-agent's first Step starts its group.
        d1(
            "2026-11-02T09:01:30.000Z",
            Some("task-1"),
            large,
            "agent",
            None,
            LARGE.tokens(&[("input", 500), ("cache_write", 15_000), ("output", 200)]),
        ),
        // 4: a Step Gap of exactly 5 minutes after Step 2.
        d1(
            "2026-11-02T09:06:00.000Z",
            None,
            large,
            "user",
            None,
            LARGE.tokens(&[("input", 100), ("cache_read", 33_000), ("output", 300)]),
        ),
        // 5: a Step Gap just under 5 minutes.
        d1(
            "2026-11-02T09:10:59.999Z",
            None,
            large,
            "user",
            None,
            LARGE.tokens(&[("input", 100), ("cache_read", 33_100), ("output", 300)]),
        ),
        // 6: the sub-agent again, 10 minutes after its first Step, with
        // both kinds of cache write.
        d1(
            "2026-11-02T09:11:30.000Z",
            Some("task-1"),
            large,
            "agent",
            None,
            LARGE.tokens(&[
                ("input", 100),
                ("cache_read", 15_500),
                ("cache_write", 1_000),
                ("cache_write_1h", 2_000),
                ("output", 200),
            ]),
        ),
        // 7: a Prefix Loss, cheap and soon after Step 5.
        d1(
            "2026-11-02T09:12:00.000Z",
            None,
            large,
            "user",
            Some(9_000_000_000),
            LARGE.tokens(&[
                ("input", 200),
                ("cache_read", 1_000),
                ("cache_write_1h", 40_000),
                ("output", 300),
            ]),
        ),
        // 8: billed exactly $0.40.
        d1(
            "2026-11-02T09:12:30.000Z",
            None,
            large,
            "agent",
            Some(40_000_000_000),
            LARGE.tokens(&[("input", 100), ("cache_read", 41_200), ("output", 900)]),
        ),
        // 9: billed just under $0.40.
        d1(
            "2026-11-02T09:13:00.000Z",
            None,
            large,
            "agent",
            Some(39_999_999_999),
            LARGE.tokens(&[("input", 100), ("cache_read", 41_300), ("output", 900)]),
        ),
        // 10: a compaction sends a smaller prompt and is never a Prefix Loss.
        d1(
            "2026-11-02T09:13:30.000Z",
            None,
            large,
            "compaction",
            None,
            LARGE.tokens(&[("input", 15_000), ("output", 2_000)]),
        ),
        // 11: the first Step on another model starts its group.
        d1(
            "2026-11-02T09:14:00.000Z",
            None,
            medium,
            "user",
            None,
            MEDIUM.tokens(&[("input", 12_000), ("output", 700)]),
        ),
    ];
    for step in &steps {
        step.insert(&conn);
    }
    for created_at in ["2026-11-02T09:05:00.000Z", "2026-11-02T09:20:00.000Z"] {
        Step {
            created_at,
            session: "d2-beta",
            agent: None,
            model: medium,
            initiator: "user",
            total: Some(70_000_000_000),
            tokens: MEDIUM.tokens(&[("input", 20_000), ("output", 100)]),
        }
        .insert(&conn);
    }
    path
}

/// The third section of `report`: from its title to the blank line before the
/// next section, or to the end.
fn step_gap_section(report: &str) -> &str {
    let section = &report[report.find("=== 3.").expect("a third section")..];
    section
        .find("\n\n=== ")
        .map_or(section, |end| &section[..=end])
}

/// What `report --days 0` prints for a fresh `fixture_db`, run with `args`,
/// once it succeeded.
fn report_of_fixture(sandbox: &Sandbox, args: &[&str]) -> String {
    report_of(sandbox, &fixture_db(sandbox), args)
}

/// What `report --days 0` prints for the database `db`, run with `args`,
/// once it succeeded.
fn report_of(sandbox: &Sandbox, db: &Path, args: &[&str]) -> String {
    let mut command = vec!["report", "--days", "0"];
    command.extend_from_slice(args);
    command.extend(["--db", db.to_str().unwrap()]);
    let output = sandbox.run(&command);

    assert!(output.status.success(), "{}", stderr(&output));
    stdout(&output)
}

/// Creates the tables the report reads, with the columns of Copilot's own
/// schema that it uses.
fn create_usage_db(path: &Path) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (
            id TEXT PRIMARY KEY,
            cwd TEXT,
            repository TEXT,
            summary TEXT,
            created_at TEXT
        );
        CREATE TABLE assistant_usage_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            turn_index INTEGER,
            agent_id TEXT,
            model TEXT NOT NULL,
            initiator TEXT,
            total_nano_aiu INTEGER,
            token_details_json TEXT,
            created_at TEXT
        );",
    )
    .unwrap();
    conn
}

/// One invented Step: its token details list `(tokenType, tokenCount,
/// costPerBatch)` per million tokens.
struct Step<'a> {
    created_at: &'a str,
    session: &'static str,
    agent: Option<&'static str>,
    model: &'static str,
    initiator: &'static str,
    total: Option<i64>,
    tokens: Vec<(&'static str, u64, u64)>,
}

impl Step<'_> {
    fn insert(&self, conn: &Connection) {
        let details: Vec<serde_json::Value> = self
            .tokens
            .iter()
            .map(|&(token_type, count, cost)| {
                serde_json::json!({
                    "batchSize": 1_000_000,
                    "costPerBatch": cost,
                    "tokenCount": count,
                    "tokenType": token_type,
                })
            })
            .collect();
        conn.execute(
            "INSERT INTO assistant_usage_events
                (session_id, agent_id, model, initiator, total_nano_aiu, token_details_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            (
                self.session,
                self.agent,
                self.model,
                self.initiator,
                self.total,
                serde_json::Value::Array(details).to_string(),
                self.created_at,
            ),
        )
        .unwrap();
    }
}

/// A new database at `path` holding one Step, recorded at `created_at`.
fn db_with_step_at(path: &Path, created_at: &str) -> Connection {
    let conn = create_usage_db(path);
    insert_step(&conn, created_at);
    conn
}

/// Inserts a Step of one input token recorded at `created_at`.
fn insert_step(conn: &Connection, created_at: &str) {
    conn.execute(
        "INSERT INTO assistant_usage_events (session_id, model, token_details_json, created_at)
         VALUES ('s1', 'm', ?1, ?2)",
        (
            r#"[{"batchSize":1,"costPerBatch":1,"tokenCount":1,"tokenType":"input"}]"#,
            created_at,
        ),
    )
    .unwrap();
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
