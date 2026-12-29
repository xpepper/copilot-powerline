use crate::units::NanoAiu;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn default_db_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".copilot").join("session-store.db"))
}

/// Opens Copilot's database read-only, waiting at most 500 ms for a lock
/// that Copilot holds while it writes.
pub fn open_read_only(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    Ok(conn)
}

pub fn get_month_other_sessions_nano(db_path: &Path, session_id: Option<&str>) -> NanoAiu {
    if !db_path.exists() {
        return NanoAiu::default();
    }

    let Ok(conn) = open_read_only(db_path) else {
        return NanoAiu::default();
    };

    let sess_id = session_id.unwrap_or("");
    let query = "
        SELECT COALESCE(SUM(total_nano_aiu), 0)
        FROM assistant_usage_events
        WHERE session_id != ?1 AND created_at >= strftime('%Y-%m-01', 'now')
    ";

    let mut stmt = match conn.prepare(query) {
        Ok(s) => s,
        Err(_) => return NanoAiu::default(),
    };

    stmt.query_row([sess_id], |row| row.get::<_, i64>(0))
        .map(|val| NanoAiu::new(val.max(0) as u64))
        .unwrap_or_default()
}

/// The usage of every Session in one quarter of an hour. Quarters keep an
/// export short, and midnight falls between two of them in every time zone.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageSlot {
    /// When the quarter starts, in Unix seconds.
    pub start: u64,
    pub nano_aiu: NanoAiu,
    /// Includes the tokens read from and written to the Prompt Cache.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

/// The Usage Slots that hold any usage, newest first, going back at least to
/// the start of the current month in any time zone.
pub fn read_recent_usage(db_path: &Path) -> Result<Vec<UsageSlot>, String> {
    // A local month starts up to 14 hours before the UTC one, and up to 12
    // hours into a UTC month the local one can still be the month before.
    let query = "
        SELECT strftime('%s', created_at) / 900 * 900 AS start,
            SUM(total_nano_aiu), SUM(input_tokens), SUM(output_tokens),
            SUM(cache_read_tokens), SUM(cache_write_tokens)
        FROM assistant_usage_events
        WHERE created_at >= date('now', '-1 day', 'start of month', '-1 day')
        GROUP BY start
        HAVING start IS NOT NULL
        ORDER BY start DESC
    ";
    read_rows(db_path, query, (), |row| {
        let count = |column| -> rusqlite::Result<u64> {
            let sum: Option<i64> = row.get(column)?;
            Ok(sum.unwrap_or(0).max(0) as u64)
        };
        Ok(UsageSlot {
            start: count(0)?,
            nano_aiu: NanoAiu::new(count(1)?),
            input_tokens: count(2)?,
            output_tokens: count(3)?,
            cache_read_tokens: count(4)?,
            cache_write_tokens: count(5)?,
        })
    })
}

/// One `assistant_usage_events` row that has `token_details_json`, as the
/// Cache Cost Report reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageRow {
    pub session_id: String,
    pub agent_id: Option<String>,
    pub model: String,
    pub initiator: Option<String>,
    pub total_nano_aiu: Option<i64>,
    pub token_details_json: String,
    /// `created_at`, when the row has one.
    pub created_at: Option<String>,
}

/// One `sessions` row, as the Cache Cost Report reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub repository: Option<String>,
    pub cwd: Option<String>,
    pub summary: Option<String>,
}

/// The usage rows with token details created at or after `since` (a UTC
/// timestamp in the database's text form), or all of them without it, in the
/// order they were recorded.
pub fn read_usage_rows(db_path: &Path, since: Option<&str>) -> Result<Vec<UsageRow>, String> {
    read_usage_rows_where(db_path, "?1 IS NULL OR created_at >= ?1", since)
}

/// The usage rows with token details of the Sessions whose id starts with
/// `prefix`, in the order they were recorded. The prefix is matched
/// literally: `%` and `_` are not wildcards.
pub fn read_session_usage_rows(db_path: &Path, prefix: &str) -> Result<Vec<UsageRow>, String> {
    read_usage_rows_where(db_path, "substr(session_id, 1, length(?1)) = ?1", prefix)
}

/// The usage rows with token details that also match `filter`, an SQL
/// condition on the one parameter `?1`, in the order they were recorded.
fn read_usage_rows_where(
    db_path: &Path,
    filter: &str,
    param: impl rusqlite::ToSql,
) -> Result<Vec<UsageRow>, String> {
    let query = format!(
        "
        SELECT session_id, agent_id, model, initiator, total_nano_aiu, token_details_json, created_at
        FROM assistant_usage_events
        WHERE token_details_json IS NOT NULL AND ({filter})
        ORDER BY created_at ASC, id ASC
    "
    );
    read_rows(db_path, &query, [param], usage_row)
}

/// A row of the query of `read_usage_rows_where`.
fn usage_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<UsageRow> {
    Ok(UsageRow {
        session_id: row.get(0)?,
        agent_id: row.get(1)?,
        model: row.get(2)?,
        initiator: row.get(3)?,
        total_nano_aiu: row.get(4)?,
        token_details_json: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// The `sessions` rows.
pub fn read_sessions(db_path: &Path) -> Result<Vec<SessionRow>, String> {
    read_rows(
        db_path,
        "
        SELECT id, repository, cwd, summary
        FROM sessions
    ",
        (),
        |row| {
            Ok(SessionRow {
                id: row.get(0)?,
                repository: row.get(1)?,
                cwd: row.get(2)?,
                summary: row.get(3)?,
            })
        },
    )
}

/// Reads the rows of `query` from Copilot's database, opened read-only. A
/// database that cannot be opened or read is an error naming it.
fn read_rows<T>(
    db_path: &Path,
    query: &str,
    params: impl rusqlite::Params,
    read_row: fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, String> {
    let conn = open_read_only(db_path)
        .map_err(|e| format!("Failed to open {}: {e}", db_path.display()))?;

    let read = || -> rusqlite::Result<Vec<T>> {
        conn.prepare(query)?.query_map(params, read_row)?.collect()
    };
    read().map_err(|e| format!("Failed to read {}: {e}", db_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_non_existent_db_returns_zero() {
        let path = Path::new("/non/existent/path/db.sqlite");
        assert_eq!(get_month_other_sessions_nano(path, None), NanoAiu::new(0));
    }

    #[test]
    fn test_query_filters_session_and_date() {
        // Create an actual sqlite db file for testing
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("test_copilot_{}.db", std::process::id()));

        let conn = Connection::open(&db_file).unwrap();
        conn.execute(
            "CREATE TABLE assistant_usage_events (
                session_id TEXT,
                total_nano_aiu INTEGER,
                created_at TEXT
            )",
            [],
        )
        .unwrap();

        // 1. Current session in current month -> should be ignored (because session_id == current)
        conn.execute(
            "INSERT INTO assistant_usage_events (session_id, total_nano_aiu, created_at)
             VALUES (?1, ?2, datetime('now'))",
            ("curr-session", 100_000_000_000i64),
        )
        .unwrap();

        // 2. Another session in current month -> should be included (300 billion)
        conn.execute(
            "INSERT INTO assistant_usage_events (session_id, total_nano_aiu, created_at)
             VALUES (?1, ?2, datetime('now'))",
            ("other-session-1", 300_000_000_000i64),
        )
        .unwrap();

        // 3. Another session in last month -> should be ignored (date < start of month)
        conn.execute(
            "INSERT INTO assistant_usage_events (session_id, total_nano_aiu, created_at)
             VALUES (?1, ?2, datetime('now', '-2 months'))",
            ("other-session-old", 500_000_000_000i64),
        )
        .unwrap();

        let total = get_month_other_sessions_nano(&db_file, Some("curr-session"));
        assert_eq!(total, NanoAiu::new(300_000_000_000));

        let _ = std::fs::remove_file(&db_file);
    }
}
