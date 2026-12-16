//! Runs the built binary against a throwaway `HOME` that is also a git repo,
//! to check the `pr` segment wiring end to end: a refresh with no cache must
//! spawn the `--fetch-pr-cache` worker, the worker must make the right `gh`
//! calls and cache what they return, and the next refresh must show it. The
//! unit tests in `src/github.rs` and `src/segments/pr.rs` cover parsing and
//! rendering, but cannot see what `main` passes to the worker.
//!
//! A fake `gh` on `PATH` stands in for the network calls and logs each one.
#![cfg(unix)]

mod common;

use common::{SESSION, SESSION_SPEND, Sandbox, payload};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

#[test]
fn test_shows_review_state_and_unresolved_threads_after_the_fetch() {
    let sandbox = Sandbox::new();
    sandbox.write_config(REVIEWS_ON);
    let gh = fake_gh(
        &sandbox,
        &pr_view("OPEN", "CHANGES_REQUESTED"),
        Some(THREADS),
    );

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · changes requested · 3 unresolved");
    let calls = gh.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0]
            .starts_with("pr view --json number,url,state,isDraft,reviewDecision,latestReviews"),
        "{calls:?}"
    );
    assert!(calls[1].starts_with("api graphql"), "{calls:?}");
    assert!(calls[1].contains("owner=org"), "{calls:?}");
    assert!(calls[1].contains("repo=repo"), "{calls:?}");
    assert!(calls[1].contains("number=50"), "{calls:?}");
}

#[test]
fn test_a_failed_thread_query_still_shows_the_review_state() {
    let sandbox = Sandbox::new();
    sandbox.write_config(REVIEWS_ON);
    let gh = fake_gh(&sandbox, &pr_view("OPEN", "CHANGES_REQUESTED"), None);

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · changes requested");
}

#[test]
fn test_a_merged_or_closed_pr_shows_its_state_and_skips_the_thread_query() {
    for (state, expected) in [("MERGED", "PR #50 · merged"), ("CLOSED", "PR #50 · closed")] {
        let sandbox = Sandbox::new();
        sandbox.write_config(REVIEWS_ON);
        let gh = fake_gh(&sandbox, &pr_view(state, "APPROVED"), Some(THREADS));

        let line = shown_after_fetch(&sandbox, &gh);

        assert_eq!(line, expected);
        assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
    }
}

#[test]
fn test_a_merge_replaces_the_cached_review_state_and_threads() {
    let (sandbox, gh, _) = cached_open_pr_ready_to_refetch();
    gh.set_pr_view(&pr_view("MERGED", "CHANGES_REQUESTED"));

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · merged");
}

#[test]
fn test_the_default_config_skips_the_thread_query() {
    let sandbox = Sandbox::new();
    sandbox.write_config("theme = \"plain\"\nsegments = [\"pr\"]\n");
    let gh = fake_gh(
        &sandbox,
        &pr_view("OPEN", "CHANGES_REQUESTED"),
        Some(THREADS),
    );

    let line = shown_after_fetch(&sandbox, &gh);

    // The plain theme has no colours, so the review state is spelled out.
    assert_eq!(line, "PR #50 · changes requested");
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

#[test]
fn test_the_review_state_alone_skips_the_thread_query() {
    let sandbox = Sandbox::new();
    sandbox
        .write_config("theme = \"plain\"\nsegments = [\"pr\"]\n\n[pr]\nshow_review_state = true\n");
    let gh = fake_gh(&sandbox, &pr_view("OPEN", "APPROVED"), Some(THREADS));

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · approved");
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
}

#[test]
fn test_without_gh_no_pr_worker_starts() {
    let sandbox = Sandbox::new();
    sandbox.write_config(REVIEWS_ON);
    fake_gh(&sandbox, &pr_view("OPEN", "APPROVED"), Some(THREADS));
    let no_gh = sandbox.home().join("empty-bin");
    fs::create_dir_all(&no_gh).unwrap();

    let line = sandbox.refresh_with_env(
        &payload(SESSION, SESSION_SPEND),
        &["--style", "plain", "--icon-set", "plain"],
        &[("PATH", &no_gh)],
    );

    assert_eq!(line, "");
    assert!(sandbox.state_files("pr_").is_empty());
}

#[test]
fn test_throttle_holds_for_full_window_even_with_zero_ttl() {
    let (sandbox, gh) = cached_open_pr_with_zero_ttl();

    let lock = cache_json_path(&sandbox).with_extension("lock");
    assert!(
        lock.exists(),
        "claim lock should stay on disk after the worker writes the cache"
    );
    let before = fs::metadata(&lock).unwrap();
    let calls_before = gh.calls().len();

    let line = refresh(&sandbox, &gh);

    assert_lock_untouched(&sandbox, before);
    assert_eq!(line, "PR #50 · changes requested · 3 unresolved");
    assert_eq!(
        gh.calls().len(),
        calls_before,
        "throttled refresh should not run gh again"
    );
}

#[test]
fn test_a_fresh_cache_is_not_fetched_again_once_the_throttle_lapses() {
    let (sandbox, gh) = cached_open_pr(REVIEWS_ON);
    sandbox.expire_worker_locks("pr_");
    let lock = cache_json_path(&sandbox).with_extension("lock");
    let before = fs::metadata(&lock).unwrap();
    let calls_before = gh.calls().len();

    let line = refresh(&sandbox, &gh);

    assert_lock_untouched(&sandbox, before);
    assert_eq!(line, "PR #50 · changes requested · 3 unresolved");
    assert_eq!(
        gh.calls().len(),
        calls_before,
        "a fresh cache was fetched again"
    );
}

#[test]
fn test_a_gh_spawn_failure_keeps_the_cached_pr_and_updates_timestamp() {
    let (sandbox, gh, original_ts) = cached_open_pr_ready_to_refetch();
    gh.make_unexecutable();

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · changes requested · 3 unresolved");
    assert!(cached_timestamp(&sandbox) >= original_ts);
}

#[test]
fn test_a_gh_exit_failure_keeps_the_cached_pr_and_updates_timestamp() {
    let (sandbox, gh, original_ts) = cached_open_pr_ready_to_refetch();
    let calls_before = gh.calls().len();
    gh.fail_pr_view();

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · changes requested · 3 unresolved");
    assert!(cached_timestamp(&sandbox) >= original_ts);
    assert_eq!(gh.calls().len(), calls_before + 1);
}

#[test]
fn test_a_graphql_failure_keeps_the_previous_unresolved_thread_count() {
    let (sandbox, gh, original_ts) = cached_open_pr_ready_to_refetch();
    gh.set_pr_view(&pr_view("OPEN", "APPROVED"));
    gh.fail_threads();

    let line = shown_after_fetch(&sandbox, &gh);

    assert_eq!(line, "PR #50 · approved · 3 unresolved");
    assert!(cached_timestamp(&sandbox) >= original_ts);
}

// Helpers.

const URL: &str = "https://github.com/org/repo/pull/50";

/// A config showing the pr segment with both review switches on, as they
/// are off by default.
const REVIEWS_ON: &str = "theme = \"plain\"\nsegments = [\"pr\"]\n\n[pr]\nshow_review_state = true\nshow_unresolved = true\n";

fn pr_view(state: &str, latest_review: &str) -> String {
    format!(
        r#"{{"number":50,"url":"{URL}","state":"{state}","isDraft":false,"reviewDecision":"","latestReviews":[{{"author":{{"login":"someone"}},"state":"{latest_review}"}}]}}"#
    )
}

/// Three unresolved threads, one of them outdated, and one resolved.
const THREADS: &str = r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"pageInfo":{"hasNextPage":false},"nodes":[{"isResolved":false,"isOutdated":false},{"isResolved":true,"isOutdated":false},{"isResolved":false,"isOutdated":true},{"isResolved":false,"isOutdated":false}]}}}}}"#;

struct FakeGh {
    bin: PathBuf,
    log: PathBuf,
    pr_view: PathBuf,
    threads: PathBuf,
}

impl FakeGh {
    /// The `gh` calls made so far, one line of arguments each.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn set_pr_view(&self, json: &str) {
        fs::write(&self.pr_view, json).unwrap();
    }

    fn fail_pr_view(&self) {
        let _ = fs::remove_file(&self.pr_view);
    }

    fn fail_threads(&self) {
        let _ = fs::remove_file(&self.threads);
    }

    fn make_unexecutable(&self) {
        fs::set_permissions(self.bin.join("gh"), fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// Makes `HOME` a repo on branch `feature` and puts a `gh` in a bin dir
/// under it that answers `gh pr view` with `pr_view` and `gh api graphql`
/// with `threads`, or fails that call when `threads` is `None`.
fn fake_gh(sandbox: &Sandbox, pr_view: &str, threads: Option<&str>) -> FakeGh {
    let home = sandbox.home();
    fs::create_dir_all(home.join(".git")).unwrap();
    fs::write(home.join(".git/HEAD"), "ref: refs/heads/feature\n").unwrap();

    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let pr_view_path = home.join("gh-pr-view.json");
    fs::write(&pr_view_path, pr_view).unwrap();
    let threads_path = home.join("gh-threads.json");
    if let Some(threads) = threads {
        fs::write(&threads_path, threads).unwrap();
    }
    let log = home.join("gh-calls.log");
    let gh = bin.join("gh");
    fs::write(
        &gh,
        format!(
            "#!/bin/sh\n\
             echo \"$*\" | /usr/bin/tr '\\n' ' ' >> '{log}'\n\
             echo >> '{log}'\n\
             case \"$1\" in\n\
             pr) [ -f '{pr_view}' ] && exec /bin/cat '{pr_view}' ;;\n\
             api) [ -f '{threads}' ] && exec /bin/cat '{threads}' ;;\n\
             esac\n\
             exit 1\n",
            log = log.display(),
            pr_view = pr_view_path.display(),
            threads = threads_path.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    FakeGh {
        bin,
        log,
        pr_view: pr_view_path,
        threads: threads_path,
    }
}

fn refresh(sandbox: &Sandbox, gh: &FakeGh) -> String {
    sandbox.refresh_with_env(
        &payload(SESSION, SESSION_SPEND),
        &["--style", "plain", "--icon-set", "plain"],
        &[("PATH", &gh.bin)],
    )
}

fn shown_after_fetch(sandbox: &Sandbox, gh: &FakeGh) -> String {
    refresh(sandbox, gh);
    sandbox.wait_for_worker("pr_", 1);
    refresh(sandbox, gh)
}

fn cache_json_path(sandbox: &Sandbox) -> PathBuf {
    sandbox
        .state_files("pr_")
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .expect("PR cache JSON should exist")
}

/// Asserts that the claim lock is still the same file with the same
/// modification time as when `before` was read: no refresh took the claim.
fn assert_lock_untouched(sandbox: &Sandbox, before: fs::Metadata) {
    let lock = cache_json_path(sandbox).with_extension("lock");
    let after = fs::metadata(&lock).unwrap();
    assert_eq!(after.ino(), before.ino(), "lock file was replaced");
    assert_eq!(
        after.modified().unwrap(),
        before.modified().unwrap(),
        "lock mtime changed"
    );
}

fn cached_timestamp(sandbox: &Sandbox) -> u64 {
    let raw = fs::read_to_string(cache_json_path(sandbox)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    value["timestamp"].as_u64().unwrap()
}

/// Caches an open PR with review state and Unresolved Threads under the TTL
/// of `config` and waits for the first background fetch to finish.
fn cached_open_pr(config: &str) -> (Sandbox, FakeGh) {
    let sandbox = Sandbox::new();
    sandbox.write_config(config);
    let gh = fake_gh(
        &sandbox,
        &pr_view("OPEN", "CHANGES_REQUESTED"),
        Some(THREADS),
    );
    refresh(&sandbox, &gh);
    sandbox.wait_for_worker("pr_", 1);
    (sandbox, gh)
}

/// The same with a 0 s TTL.
fn cached_open_pr_with_zero_ttl() -> (Sandbox, FakeGh) {
    cached_open_pr(&format!("{REVIEWS_ON}cache_ttl_seconds = 0\n"))
}

/// Caches an open PR with review state and Unresolved Threads under a 0 s TTL,
/// then prepares the cache for an immediate re-fetch by lowering its stored
/// `timestamp` (so an update is observable without sleeping) and expiring the
/// worker lock. Returns the sandbox, fake `gh`, and original cached timestamp.
fn cached_open_pr_ready_to_refetch() -> (Sandbox, FakeGh, u64) {
    let (sandbox, gh) = cached_open_pr_with_zero_ttl();
    assert_eq!(
        refresh(&sandbox, &gh),
        "PR #50 · changes requested · 3 unresolved"
    );

    let path = cache_json_path(&sandbox);
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let original_ts = value["timestamp"].as_u64().unwrap();
    assert!(original_ts > 1);
    value["timestamp"] = serde_json::json!(1);
    fs::write(&path, value.to_string()).unwrap();
    sandbox.expire_worker_locks("pr_");

    (sandbox, gh, original_ts)
}
