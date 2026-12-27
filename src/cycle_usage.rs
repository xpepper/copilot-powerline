//! GitHub's count of AI credits used in the current billing cycle, across
//! every Copilot surface (not just Copilot CLI).
//!
//! It comes from the internal `/copilot_internal/user` API, which takes about
//! a second, so it follows the `pr` segment's pattern: the status line only
//! reads a disk cache, and a stale cache triggers a throttled, detached
//! refresh (this binary re-invoked with `--fetch-cycle-usage`).

use crate::units::Aic;
use crate::utc;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CycleUsage {
    /// AI credits used so far this cycle (1 credit = USD 0.01).
    pub credits: Aic,
    /// When the cycle ends and the counter resets, in Unix seconds (UTC).
    pub resets_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CacheEntry {
    timestamp: u64,
    /// `None` when the last refresh failed, which hides the segment.
    usage: Option<CycleUsage>,
}

impl crate::worker::Timestamped for CacheEntry {
    fn cached_at(&self) -> u64 {
        self.timestamp
    }
}

/// Path of the global Cycle Spend cache file.
///
/// One file is shared across Sessions (not per Session or branch), so
/// state pruning leaves it alone.
pub fn cache_path() -> PathBuf {
    crate::state::base_dir().join("cycle_usage.json")
}

/// The current cycle's usage, if it is cached.
///
/// Never blocks on the network: a stale or missing cache calls
/// `spawn_refresh` (at most once per throttle window) and returns whatever
/// was cached. Usage cached for a cycle that has since ended is not returned.
pub fn get_cycle_usage(
    cache_path: &Path,
    ttl_seconds: u64,
    now: u64,
    spawn_refresh: impl FnOnce(&Path),
) -> Option<CycleUsage> {
    let entry: Option<CacheEntry> =
        crate::worker::read_cache_refreshing(cache_path, ttl_seconds, now, spawn_refresh);

    entry
        .and_then(|e| e.usage)
        .filter(|usage| now < usage.resets_at)
}

/// Re-invokes this binary as a detached `--fetch-cycle-usage` worker.
pub fn spawn_background_fetch(cache_path: &Path) {
    crate::worker::spawn_detached(&[OsStr::new("--fetch-cycle-usage"), cache_path.as_os_str()]);
}

/// Calls the API and writes the result to the cache.
///
/// This blocks on a network call, so it must only ever run in the detached
/// worker started by `spawn_background_fetch`, never on the hot path.
pub fn fetch_and_write_cycle_cache(cache_path: &Path) {
    let mut command = api_command(std::env::var_os("COPILOT_GITHUB_TOKEN"));
    let usage = crate::worker::output_with_timeout(&mut command, crate::worker::WORKER_TIMEOUT)
        .and_then(|out| parse_api_output(out.status.success(), &out.stdout));
    let entry = match usage {
        Some(usage) => entry_from(Some(usage), None, utc::now()),
        None => {
            let previous: Option<CacheEntry> = crate::worker::read_cache(cache_path);
            entry_from(None, previous.as_ref(), utc::now())
        }
    };
    crate::worker::write_cache(cache_path, &entry);
}

fn parse_api_output(succeeded: bool, stdout: &[u8]) -> Option<CycleUsage> {
    succeeded
        .then(|| std::str::from_utf8(stdout).ok())
        .flatten()
        .and_then(parse_user_response)
}

/// `gh api` for the Copilot user endpoint. gh picks its token from
/// `GH_TOKEN`, `GITHUB_TOKEN`, then its own login; Copilot CLI checks
/// `COPILOT_GITHUB_TOKEN` before those, so it is passed on as `GH_TOKEN`.
fn api_command(copilot_token: Option<OsString>) -> Command {
    let mut command = Command::new("gh");
    command.args(["api", "/copilot_internal/user"]);
    if let Some(token) = copilot_token.filter(|t| !t.is_empty()) {
        command.env("GH_TOKEN", token);
    }
    command
}

/// The cache entry a refresh produces. A failed refresh keeps the last known
/// usage (and backs off for a full TTL) instead of hiding the segment on a
/// transient error; usage from an ended cycle is dropped on read anyway.
fn entry_from(usage: Option<CycleUsage>, previous: Option<&CacheEntry>, now: u64) -> CacheEntry {
    CacheEntry {
        timestamp: now,
        usage: usage.or_else(|| previous.and_then(|p| p.usage.clone())),
    }
}

#[derive(Deserialize)]
struct UserResponse {
    quota_reset_date: Option<String>,
    quota_snapshots: Option<QuotaSnapshots>,
}

#[derive(Deserialize)]
struct QuotaSnapshots {
    premium_interactions: Option<PremiumSnapshot>,
}

#[derive(Deserialize)]
struct PremiumSnapshot {
    unlimited: Option<bool>,
    credits_used: Option<f64>,
    entitlement: Option<f64>,
    quota_remaining: Option<f64>,
}

impl PremiumSnapshot {
    /// With no per-user budget (`unlimited`), `credits_used` is the cycle
    /// total; with one, the used part of the budget is `entitlement -
    /// quota_remaining`, as VS Code computes it.
    fn credits(&self) -> Option<Aic> {
        match self.unlimited? {
            true => self.credits_used.map(Aic::new),
            false => {
                let entitlement = self.entitlement.filter(|e| *e > 0.0)?;
                Some(Aic::new((entitlement - self.quota_remaining?).max(0.0)))
            }
        }
    }
}

/// Reads the cycle usage from a `/copilot_internal/user` response, or `None`
/// when a field it needs is missing (never a guessed 0).
pub fn parse_user_response(json: &str) -> Option<CycleUsage> {
    let response: UserResponse = serde_json::from_str(json).ok()?;
    let reset_date = response.quota_reset_date?;
    // The cycle resets on the 1st of a month.
    if !reset_date.ends_with("-01") {
        return None;
    }
    Some(CycleUsage {
        credits: response.quota_snapshots?.premium_interactions?.credits()?,
        resets_at: utc::midnight(&reset_date)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unlimited_plan_reads_credits_used() {
        assert_eq!(
            parse_user_response(UNLIMITED),
            Some(CycleUsage {
                credits: Aic::new(15649.0),
                resets_at: 1_793_491_200, // 2026-11-01T00:00:00Z
            })
        );
    }

    #[test]
    fn test_reset_date_must_be_the_first_of_a_month() {
        for date in ["2026-11-15", "2026-10-31", "2026-11-02"] {
            let json = edited(UNLIMITED, |v| v["quota_reset_date"] = date.into());
            assert_eq!(parse_user_response(&json), None, "{date}");
        }
        let json = edited(UNLIMITED, |v| v["quota_reset_date"] = "2026-12-01".into());
        assert!(parse_user_response(&json).is_some());
    }

    #[test]
    fn test_per_user_budget_counts_entitlement_minus_remaining() {
        // The fixture's credits_used (99999) must be ignored.
        let usage = parse_user_response(BUDGET).unwrap();
        assert_eq!(usage.credits, Aic::new(2000.0));
    }

    #[test]
    fn test_per_user_budget_never_goes_negative() {
        let json = edited(BUDGET, |v| premium(v)["quota_remaining"] = 3500.into());
        assert_eq!(parse_user_response(&json).unwrap().credits, Aic::new(0.0));
    }

    #[test]
    fn test_per_user_budget_without_entitlement_gives_no_usage() {
        let json = edited(BUDGET, |v| premium(v)["entitlement"] = 0.into());
        assert_eq!(parse_user_response(&json), None);
    }

    #[test]
    fn test_missing_fields_give_no_usage() {
        type Edit = fn(&mut serde_json::Value);
        let cases: [(&str, Edit); 6] = [
            ("credits_used", |v| {
                premium(v).as_object_mut().unwrap().remove("credits_used");
            }),
            ("unlimited", |v| {
                premium(v).as_object_mut().unwrap().remove("unlimited");
            }),
            ("premium_interactions", |v| {
                v["quota_snapshots"]
                    .as_object_mut()
                    .unwrap()
                    .remove("premium_interactions");
            }),
            ("quota_reset_date", |v| {
                v.as_object_mut().unwrap().remove("quota_reset_date");
            }),
            ("malformed quota_reset_date", |v| {
                v["quota_reset_date"] = "next month".into();
            }),
            ("budget without quota_remaining", |v| {
                *premium(v) = serde_json::json!({"unlimited": false, "entitlement": 3000});
            }),
        ];
        for (name, edit) in cases {
            let json = edited(UNLIMITED, edit);
            assert_eq!(parse_user_response(&json), None, "{name}");
        }
        assert_eq!(parse_user_response("not json"), None);
    }

    #[test]
    fn test_fresh_cache_is_used_without_refreshing() {
        let path = cache_with(
            "fresh",
            Some(CacheEntry {
                timestamp: NOW - 10,
                usage: Some(usage()),
            }),
        );
        assert_eq!(get(&path, NOW), (Some(usage()), false));
    }

    #[test]
    fn test_stale_cache_is_shown_while_one_refresh_starts() {
        let path = cache_with(
            "stale",
            Some(CacheEntry {
                timestamp: NOW - TTL,
                usage: Some(usage()),
            }),
        );
        assert_eq!(get(&path, NOW), (Some(usage()), true));
        // Throttled: the next refresh within the window starts nothing.
        assert_eq!(get(&path, NOW + 1), (Some(usage()), false));
    }

    #[test]
    fn test_missing_cache_starts_a_refresh() {
        let path = cache_with("missing", None);
        assert_eq!(get(&path, NOW), (None, true));
    }

    #[test]
    fn test_usage_from_an_ended_cycle_is_hidden() {
        let path = cache_with(
            "ended",
            Some(CacheEntry {
                timestamp: NOW,
                usage: Some(usage()),
            }),
        );
        let reset = usage().resets_at;
        assert_eq!(get(&path, reset - 1).0, Some(usage()));
        assert_eq!(get(&path, reset).0, None);
    }

    #[test]
    fn test_api_command_calls_the_copilot_user_endpoint() {
        let command = api_command(None);
        assert_eq!(command.get_program(), "gh");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["api", "/copilot_internal/user"]);
        assert_eq!(command.get_envs().count(), 0);
    }

    #[test]
    fn test_api_command_passes_copilot_token_to_gh() {
        let command = api_command(Some("copilot-token".into()));
        let envs: Vec<_> = command.get_envs().collect();
        assert_eq!(
            envs,
            [("GH_TOKEN".as_ref(), Some("copilot-token".as_ref()))]
        );
    }

    #[test]
    fn test_api_output_requires_success_and_a_valid_response() {
        assert_eq!(parse_api_output(true, UNLIMITED.as_bytes()), Some(usage()));
        assert_eq!(parse_api_output(false, UNLIMITED.as_bytes()), None);
        assert_eq!(parse_api_output(true, b"{}"), None);
    }

    #[test]
    fn test_refresh_result_becomes_the_cache_entry() {
        let ok = entry_from(Some(usage()), None, NOW);
        assert_eq!(ok.timestamp, NOW);
        assert_eq!(ok.usage, Some(usage()));
        // Without a prior cache, a missing result writes None and hides the segment.
        let failed = entry_from(None, None, NOW);
        assert_eq!(failed.timestamp, NOW);
        assert_eq!(failed.usage, None);
    }

    #[test]
    fn test_failed_refresh_keeps_the_last_known_usage() {
        let previous = CacheEntry {
            timestamp: NOW - TTL,
            usage: Some(usage()),
        };
        let failed = entry_from(None, Some(&previous), NOW);
        assert_eq!(failed.timestamp, NOW);
        assert_eq!(failed.usage, Some(usage()));
    }

    #[test]
    fn test_successful_refresh_replaces_the_last_known_usage() {
        let previous = CacheEntry {
            timestamp: NOW - TTL,
            usage: Some(CycleUsage {
                credits: Aic::new(1.0),
                resets_at: 1_793_491_200,
            }),
        };
        let ok = entry_from(Some(usage()), Some(&previous), NOW);
        assert_eq!(ok.timestamp, NOW);
        assert_eq!(ok.usage, Some(usage()));
    }

    // Helpers.

    const UNLIMITED: &str = include_str!("../tests/fixtures/copilot-user-unlimited.json");
    const BUDGET: &str = include_str!("../tests/fixtures/copilot-user-budget.json");

    fn edited(json: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut value: serde_json::Value = serde_json::from_str(json).unwrap();
        edit(&mut value);
        value.to_string()
    }

    fn premium(value: &mut serde_json::Value) -> &mut serde_json::Value {
        &mut value["quota_snapshots"]["premium_interactions"]
    }

    const NOW: u64 = 1_790_000_000; // 2026-09-21, inside the cycle ending 2026-11-01
    const TTL: u64 = 300;

    fn usage() -> CycleUsage {
        CycleUsage {
            credits: Aic::new(15649.0),
            resets_at: 1_793_491_200,
        }
    }

    fn cache_with(label: &str, entry: Option<CacheEntry>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "copilot-powerline-cycle-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cycle_usage.json");
        if let Some(entry) = entry {
            std::fs::write(&path, serde_json::to_string(&entry).unwrap()).unwrap();
        }
        path
    }

    /// Calls `get_cycle_usage` and reports whether it asked for a refresh.
    fn get(path: &Path, now: u64) -> (Option<CycleUsage>, bool) {
        let mut spawned = false;
        let usage = get_cycle_usage(path, TTL, now, |_| spawned = true);
        (usage, spawned)
    }
}
