//! Small private files the status line keeps between invocations (PR lookups,
//! display mode, spend snapshots). Every refresh is a fresh process, so any
//! cross-refresh memory has to live on disk.

use serde::{Serialize, de::DeserializeOwned};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Kinds of per-session or per-branch files that pruning may delete. Anything
/// else in the state directory (the `mode` override, the prune marker) is
/// never touched. `session_file` and `branch_file` assert their kind is listed
/// here.
const PRUNABLE_KINDS: [&str; 7] = [
    "spend",
    "cache",
    "idle",
    "month",
    "pr",
    "branch_size",
    "events",
];

/// A session idle longer than this loses its snapshots; resuming it only
/// re-creates the baselines (idle time restarts from zero).
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Minimum time between two directory scans.
const PRUNE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

const PRUNE_MARKER: &str = "last_prune";

/// Base directory for state files. Prefers the user-private cache directory
/// (e.g. `~/.cache` on Linux, `~/Library/Caches` on macOS) over the shared
/// system temp dir, since the temp dir's predictable, world-writable path
/// would let another local user pre-create or race the state files.
pub fn base_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("copilot-powerline")
}

pub fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Writes `contents` to `path` with owner-only permissions, via a temp file
/// and rename so concurrent readers never see a partial write.
pub fn write_private_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }

    let tmp_path = path.with_extension(format!("tmp.{}", std::process::id()));
    {
        let mut file = File::create(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(contents)?;
        file.flush()?;
    }

    fs::rename(&tmp_path, path)
}

/// 16-hex-digit hash of a session id, so it can name a file or appear in a
/// log without exposing the id. Stable across refreshes of one build, not
/// guaranteed across Rust versions (state files are short-lived caches).
pub fn session_hash(session_id: &str) -> String {
    let mut hasher = DefaultHasher::new();
    session_id.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Path of a per-session state file, e.g. `spend_<hash>.json`. The session id
/// is hashed so arbitrary ids can never escape the state directory.
pub fn session_file(kind: &str, session_id: &str) -> PathBuf {
    debug_assert_prunable(kind);
    base_dir().join(format!("{kind}_{}.json", session_hash(session_id)))
}

fn debug_assert_prunable(kind: &str) {
    debug_assert!(
        PRUNABLE_KINDS.contains(&kind),
        "unknown state kind {kind:?}: add it to PRUNABLE_KINDS or it is never pruned"
    );
}

/// Path of a per-branch state file, e.g. `pr_<hash>.json`, keyed by the
/// repository root and the branch name.
pub fn branch_file(kind: &str, repo_dir: &Path, branch: &str) -> PathBuf {
    debug_assert_prunable(kind);
    let mut hasher = DefaultHasher::new();
    repo_dir.to_string_lossy().hash(&mut hasher);
    branch.hash(&mut hasher);
    base_dir().join(format!("{kind}_{:016x}.json", hasher.finish()))
}

/// Loads the snapshot at `path` (if readable), lets `assess` derive the next
/// one, and persists it only when it changed. Write failures are ignored: the
/// status line must render even when the cache dir is read-only.
pub fn update_snapshot<T>(path: &Path, assess: impl FnOnce(Option<T>) -> T) -> T
where
    T: Serialize + DeserializeOwned + PartialEq + Clone,
{
    let prev = fs::read_to_string(path)
        .ok()
        .and_then(|content| serde_json::from_str(&content).ok());
    let next = assess(prev.clone());

    if prev.as_ref() != Some(&next)
        && let Ok(json) = serde_json::to_string(&next)
    {
        let _ = write_private_atomic(path, json.as_bytes());
    }
    next
}

/// True only for names this tool generates: `<kind>_<16 lowercase hex>` plus
/// `.json`, `.lock`, `.lock.reclaim` or a leftover `.tmp.<pid>`. A bare prefix
/// is not enough, so unrelated files that happen to share a kind's name are
/// never deleted.
pub(crate) fn is_prunable_name(name: &str) -> bool {
    PRUNABLE_KINDS.iter().any(|kind| {
        name.strip_prefix(kind)
            .and_then(|rest| rest.strip_prefix('_'))
            .and_then(|rest| rest.split_at_checked(16))
            .is_some_and(|(hash, suffix)| {
                hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    && (matches!(suffix, ".json" | ".lock" | ".lock.reclaim")
                        || suffix.strip_prefix(".tmp.").is_some_and(|pid| {
                            !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
                        }))
            })
    })
}

/// Deletes per-session state files (and their `.lock`, `.lock.reclaim` or
/// leftover `.tmp.<pid>` siblings) last modified more than `MAX_AGE` ago.
/// Errors are ignored: a file that cannot be removed is simply tried again on
/// the next scan, and a racing writer at worst loses one baseline.
fn prune_stale(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_str().is_some_and(is_prunable_name) {
            continue;
        }
        let is_stale = entry
            .metadata()
            .ok()
            .filter(|metadata| metadata.is_file())
            .and_then(|metadata| metadata.modified().ok())
            .is_some_and(|modified| now.duration_since(modified).is_ok_and(|age| age > MAX_AGE));
        if is_stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Prunes `dir` about once per `PRUNE_INTERVAL`, tracked by the mtime of a
/// marker file, so the common case costs a single `stat`. Refreshes that
/// overlap at the moment the marker goes stale may each scan once; the scan
/// is idempotent, so that is cheaper than a lock needing stale-lock handling.
/// Only ever call it with the state directory.
pub fn prune_if_due(dir: &Path, now: SystemTime) {
    let marker = dir.join(PRUNE_MARKER);
    let recently_pruned = fs::metadata(&marker)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            now.duration_since(modified)
                .is_ok_and(|age| age < PRUNE_INTERVAL)
        });
    if recently_pruned {
        return;
    }

    // Stamp before scanning, and skip the scan when stamping fails, so an
    // unwritable directory is not rescanned on every refresh.
    if File::create(&marker)
        .and_then(|file| file.set_modified(now))
        .is_ok()
    {
        prune_stale(dir, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_lives_in_the_private_cache_dir_not_the_shared_temp_dir() {
        if let Some(cache_dir) = dirs::cache_dir() {
            let dir = base_dir();

            assert!(dir.starts_with(&cache_dir));
            assert!(!dir.starts_with(std::env::temp_dir()));
        }
    }

    #[test]
    fn test_session_file_is_private_and_per_session_and_kind() {
        let a = session_file("spend", "sess-a");
        assert!(a.starts_with(base_dir()));
        assert_eq!(a, session_file("spend", "sess-a"));
        assert_ne!(a, session_file("spend", "sess-b"));
        assert_ne!(a, session_file("cache", "sess-a"));
    }

    #[test]
    fn test_branch_file_is_private_and_per_repo_branch_and_kind() {
        let repo = Path::new("/some/repo");

        let a = branch_file("pr", repo, "feature-x");

        assert!(a.starts_with(base_dir()));
        assert_eq!(a, branch_file("pr", repo, "feature-x"));
        assert_ne!(a, branch_file("pr", repo, "feature-y"));
        assert_ne!(a, branch_file("pr", Path::new("/other/repo"), "feature-x"));
        assert_ne!(a, branch_file("spend", repo, "feature-x"));
    }

    #[test]
    fn test_prune_stale_removes_only_old_per_session_files() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let old = 31 * DAY;

        let removed: Vec<PathBuf> = [
            "spend_0123456789abcdef.json",
            "cache_0123456789abcdef.json",
            "idle_0123456789abcdef.json",
            "month_0123456789abcdef.json",
            "pr_0123456789abcdef.json",
            "pr_0123456789abcdef.lock",
            "pr_0123456789abcdef.lock.reclaim",
            "events_0123456789abcdef.json",
            "spend_0123456789abcdef.tmp.4242",
        ]
        .iter()
        .map(|name| touch(dir.path(), name, old, now))
        .collect();
        let recent = touch(dir.path(), "spend_fedcba9876543210.json", 29 * DAY, now);
        let mode = touch(dir.path(), "mode", old, now);
        let unrelated = touch(dir.path(), "notes.txt", old, now);
        let unseparated = touch(dir.path(), "spendthrift.json", old, now);

        prune_stale(dir.path(), now);

        assert!(removed.iter().all(|path| !path.exists()));
        assert!(recent.exists() && mode.exists() && unrelated.exists() && unseparated.exists());
    }

    #[test]
    fn test_prune_stale_keeps_old_files_with_an_allowed_prefix_but_another_shape() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();

        let kept: Vec<PathBuf> = [
            "spend_notes.txt",
            "cache_backup",
            "idle_0123456789abcdef.json.bak",
            "month_0123456789abcdef",
            "pr_0123456789abcdef.txt",
            "spend_0123.json",
            "cache_0123456789ABCDEF.json",
            "spend_0123456789abcdef0.json",
            "spend_0123456789abcdef.tmp.",
            "spend_0123456789abcdef.tmp.pid",
            "spend_0123456789abcdé.json",
        ]
        .iter()
        .map(|name| touch(dir.path(), name, 31 * DAY, now))
        .collect();

        prune_stale(dir.path(), now);

        for path in &kept {
            assert!(path.exists(), "{} was pruned", path.display());
        }
    }

    #[test]
    fn test_prune_stale_keeps_files_dated_in_the_future() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let path = dir.path().join("spend_0123456789abcdef.json");
        File::create(&path)
            .unwrap()
            .set_modified(now + 40 * DAY)
            .unwrap();

        prune_stale(dir.path(), now);

        assert!(path.exists());
    }

    #[test]
    fn test_prune_stale_keeps_a_file_exactly_max_age_old() {
        let dir = tempfile::tempdir().unwrap();
        let now = whole_second_now();
        let edge = touch(dir.path(), "spend_0123456789abcdef.json", MAX_AGE, now);

        prune_stale(dir.path(), now);

        assert!(edge.exists());
    }

    #[test]
    fn test_prune_stale_skips_directories_and_tolerates_a_missing_dir() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let subdir = dir.path().join("spend_0123456789abcdef.json");
        fs::create_dir(&subdir).unwrap();
        File::open(&subdir)
            .unwrap()
            .set_modified(now - 40 * DAY)
            .unwrap();

        prune_stale(dir.path(), now);
        prune_stale(&dir.path().join("missing"), now);

        assert!(subdir.is_dir());
    }

    #[test]
    fn test_prune_if_due_prunes_once_then_waits_for_the_interval() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let first = touch(dir.path(), "spend_aaaaaaaaaaaaaaaa.json", 31 * DAY, now);

        prune_if_due(dir.path(), now);
        assert!(!first.exists());
        assert!(dir.path().join(PRUNE_MARKER).exists());

        let second = touch(dir.path(), "spend_bbbbbbbbbbbbbbbb.json", 31 * DAY, now);
        prune_if_due(dir.path(), now + DAY / 2);
        assert!(second.exists());

        prune_if_due(dir.path(), now + DAY + DAY / 2);
        assert!(!second.exists());
    }

    #[test]
    fn test_prune_if_due_prunes_again_exactly_one_interval_later() {
        let dir = tempfile::tempdir().unwrap();
        let now = whole_second_now();
        touch(dir.path(), PRUNE_MARKER, PRUNE_INTERVAL, now);
        let old = touch(dir.path(), "spend_0123456789abcdef.json", 31 * DAY, now);

        prune_if_due(dir.path(), now);

        assert!(!old.exists());
    }

    #[test]
    fn test_prune_if_due_treats_a_future_marker_as_due_and_resets_it() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        touch(dir.path(), PRUNE_MARKER, Duration::ZERO, now + 10 * DAY);
        let old = touch(dir.path(), "cache_aaaaaaaaaaaaaaaa.json", 31 * DAY, now);

        prune_if_due(dir.path(), now);
        assert!(!old.exists());

        let next = touch(dir.path(), "cache_bbbbbbbbbbbbbbbb.json", 31 * DAY, now);
        prune_if_due(dir.path(), now + DAY / 2);
        assert!(next.exists());
    }

    #[test]
    fn test_prune_if_due_skips_the_scan_when_the_marker_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        fs::create_dir(dir.path().join(PRUNE_MARKER)).unwrap();
        let old = touch(dir.path(), "spend_aaaaaaaaaaaaaaaa.json", 31 * DAY, now);

        prune_if_due(dir.path(), now);
        prune_if_due(&dir.path().join("missing"), now);

        assert!(old.exists());
    }

    #[test]
    fn test_every_prunable_kind_produces_prunable_session_and_branch_files() {
        for kind in PRUNABLE_KINDS {
            for path in [
                session_file(kind, "s"),
                branch_file(kind, Path::new("repo"), "branch"),
            ] {
                let name = path.file_name().unwrap().to_string_lossy();
                assert!(is_prunable_name(&name), "{name} would never be pruned");
            }
        }
        assert!(!is_prunable_name(PRUNE_MARKER));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "unknown state kind")]
    fn test_session_file_rejects_a_kind_that_pruning_does_not_know() {
        session_file("brand_new", "sess-a");
    }

    // Helpers.

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// The current time on a whole second, so a modification time set from it
    /// is exact on filesystems that keep no sub-second part.
    fn whole_second_now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(crate::utc::now())
    }

    fn touch(dir: &Path, name: &str, age: Duration, now: SystemTime) -> PathBuf {
        let path = dir.join(name);
        let file = File::create(&path).unwrap();
        file.set_modified(now - age).unwrap();
        path
    }
}
