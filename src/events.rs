//! Reads Copilot CLI's event log (`events.jsonl`) for what the status line
//! payload does not carry.
//!
//! The file is internal and undocumented, so every read fails quietly: a
//! missing or unreadable file, or a line in an unexpected shape, is skipped
//! and the segment that needed it simply hides.
//!
//! Each Refresh reads only what the log has beyond the point the last one
//! stopped at, and folds it into a per-session [`Summary`]. Without a usable
//! saved summary, or when more than [`WINDOW`] bytes are new, it reads the
//! last [`WINDOW`] bytes into a new one, so no Refresh reads more than that
//! however much the log has grown.

use crate::state;
use crate::units::NanoAiu;
use crate::utc;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Something the main agent did: a Step, or a successful compaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MainEvent {
    Step(Step),
    Compaction(Compaction),
}

/// A main-agent Step, from its Usage Record. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub ended_ms: u64,
    pub duration_ms: u64,
    pub model: String,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// When the cache this Step leaves behind expires. Not every model says.
    pub cache_expires_ms: Option<u64>,
    pub tool_tokens: u64,
    pub available_tools: Option<u64>,
    /// Price of the input and cache write tokens, in nano AIU. `None` when
    /// the record has no rates for them.
    pub uncached_nano_aiu: Option<NanoAiu>,
}

/// A compaction that replaced older messages with a summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    pub ended_ms: u64,
    pub tokens_before: u64,
    pub tokens_after: u64,
}

/// The size of the tool definitions on a main-agent Step, from its Usage
/// Record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub tool_tokens: u64,
}

impl MainEvent {
    /// When the event ended, in Unix milliseconds.
    pub fn ended_ms(&self) -> u64 {
        match self {
            MainEvent::Step(step) => step.ended_ms,
            MainEvent::Compaction(done) => done.ended_ms,
        }
    }

    /// Whether the event ended no more than `seconds` before `now` (Unix
    /// seconds).
    pub fn ended_within(&self, now: u64, seconds: u64) -> bool {
        now.saturating_sub(self.ended_ms() / 1_000) <= seconds
    }
}

/// The main events that ended within a window of time, oldest first, and
/// the Step before them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEvents {
    /// The Step before `events`, which the first of them is compared with.
    pub previous: Option<Step>,
    /// Whether a compaction came between `previous` and `events`.
    pub compacted_since_previous: bool,
    pub events: Vec<MainEvent>,
}

impl RecentEvents {
    /// The newest Step: the last one among `events`, or `previous` when they
    /// hold none.
    pub fn latest_step(&self) -> Option<&Step> {
        self.events
            .iter()
            .rev()
            .find_map(|event| match event {
                MainEvent::Step(step) => Some(step),
                MainEvent::Compaction(_) => None,
            })
            .or(self.previous.as_ref())
    }

    /// Adds `event`, the newest last, then drops the events that ended more
    /// than `seconds` before `now` (Unix seconds).
    pub fn push(&mut self, event: MainEvent, now: u64, seconds: u64) {
        self.events.push(event);
        self.expire(now, seconds);
    }

    /// Drops the events that ended more than `seconds` before `now` (Unix
    /// seconds). A kept Step still needs what precedes it, so the Step before
    /// the oldest kept event is kept, with whether a compaction came between.
    pub fn expire(&mut self, now: u64, seconds: u64) {
        while self
            .events
            .first()
            .is_some_and(|event| !event.ended_within(now, seconds))
        {
            match self.events.remove(0) {
                MainEvent::Step(step) => {
                    self.previous = Some(step);
                    self.compacted_since_previous = false;
                }
                MainEvent::Compaction(_) => self.compacted_since_previous = true,
            }
        }
    }
}

/// The latest Fusion routing decision, and what has been observed of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FusionRouting {
    id: Option<String>,
    pub pattern: String,
    pub selected_model: Option<String>,
    pub observed: Vec<(String, String)>,
    pub handoff_model: Option<String>,
    pub final_model: Option<String>,
    pub outcome: Option<String>,
}

impl FusionRouting {
    fn new(id: Option<&str>, pattern: Option<&str>) -> Option<Self> {
        let id = id.filter(|id| !id.is_empty())?;
        let pattern = pattern?;
        matches!(pattern, "single" | "cascade" | "critique").then(|| Self {
            id: Some(id.to_string()),
            pattern: pattern.to_string(),
            selected_model: None,
            observed: Vec::new(),
            handoff_model: None,
            final_model: None,
            outcome: None,
        })
    }

    fn auto(model: Option<String>) -> Option<Self> {
        let model = model.filter(|model| !model.is_empty())?;
        Some(Self {
            id: None,
            pattern: "auto".to_string(),
            selected_model: Some(model),
            observed: Vec::new(),
            handoff_model: None,
            final_model: None,
            outcome: None,
        })
    }
}

/// How many replaced Fusion IDs are kept. A Fusion's events are all written
/// before the next Turn's decision, so a handful covers a chain of Turns and
/// keeps the saved state small.
const MAX_RETIRED: usize = 8;

/// What the Event Log has said about Fusion Routing so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FusionState {
    routing: Option<FusionRouting>,
    /// Fusion IDs that were replaced, reset or unsupported: late events for
    /// them must not bring their routing back.
    retired: Vec<String>,
}

impl FusionState {
    /// The latest routing decision.
    pub fn routing(&self) -> Option<&FusionRouting> {
        self.routing.as_ref()
    }

    /// Folds the event on `line` into the state, when it is the main agent's.
    fn fold(&mut self, line: &[u8]) {
        if let Ok(event) = serde_json::from_slice::<FusionEvent>(line)
            && event.agent_id.is_none()
        {
            self.apply(event);
        }
    }

    /// Folds one event of the main agent into the state.
    fn apply(&mut self, event: FusionEvent) {
        let FusionEvent { kind, data, .. } = event;
        if kind == "session.auto_mode_resolved" {
            self.retire();
            self.routing = FusionRouting::auto(data.chosen_model);
        } else if kind == "session.model_change"
            || (kind == "session.usage_record"
                && data
                    .usage
                    .as_ref()
                    .is_none_or(|usage| usage.fusion.is_none()))
        {
            self.retire();
            if let Some(usage) = data.usage
                && usage.is_auto == Some(true)
            {
                // Usage observes the model, so it is not also kept as selected.
                self.routing = FusionRouting::auto(usage.model).map(|mut current| {
                    let selected = current.selected_model.take();
                    current
                        .observed
                        .extend(selected.map(|model| ("model".to_string(), model)));
                    current
                });
            }
        } else if kind == "session.fusion_resolved" {
            self.retire();
            self.routing = FusionRouting::new(data.fusion_id.as_deref(), data.pattern.as_deref());
            if self.routing.is_none()
                && let Some(id) = data.fusion_id
            {
                self.retire_id(id);
            }
        } else {
            // A decision line can be missing (torn write, unknown shape), so
            // a completion or usage line for an unseen Fusion starts its own.
            let started = match kind.as_str() {
                "session.fusion_completed" => {
                    FusionRouting::new(data.fusion_id.as_deref(), data.pattern.as_deref())
                }
                "session.usage_record" => data
                    .usage
                    .as_ref()
                    .and_then(|usage| usage.fusion.as_ref())
                    .and_then(|fusion| {
                        FusionRouting::new(fusion.fusion_id.as_deref(), fusion.pattern.as_deref())
                    }),
                _ => None,
            };
            if let Some(started) = started
                && self
                    .routing
                    .as_ref()
                    .is_none_or(|current| current.id != started.id)
                && !started
                    .id
                    .as_ref()
                    .is_some_and(|id| self.retired.contains(id))
            {
                self.retire();
                self.routing = Some(started);
            }
            let Some(current) = self.routing.as_mut() else {
                return;
            };
            if data.fusion_id.is_some() && data.fusion_id == current.id {
                match kind.as_str() {
                    "session.fusion_handoff" => current.handoff_model = data.target_model,
                    "session.fusion_completed" => {
                        current.final_model = data.final_source_model;
                        current.outcome = data.outcome;
                    }
                    _ => {}
                }
            }
            let observation = match kind.as_str() {
                "assistant.fusion_phase_completed" => {
                    Some((data.fusion_id, data.phase_kind, data.model))
                }
                "session.usage_record" => data.usage.and_then(|usage| {
                    let fusion = usage.fusion?;
                    Some((fusion.fusion_id, fusion.phase_kind, usage.model))
                }),
                _ => None,
            };
            if let Some((Some(id), Some(phase), Some(model))) = observation
                && Some(&id) == current.id.as_ref()
                && !current.observed.contains(&(phase.clone(), model.clone()))
            {
                current.observed.push((phase, model));
            }
        }
    }

    /// Forgets the current routing, and marks its Fusion as one that later
    /// events must not bring back.
    fn retire(&mut self) {
        if let Some(old) = self.routing.take()
            && let Some(id) = old.id
        {
            self.retire_id(id);
        }
    }

    /// Marks Fusion `id` as one that later events must not bring back. Only
    /// the most recent [`MAX_RETIRED`] are kept.
    fn retire_id(&mut self, id: String) {
        if self.retired.len() >= MAX_RETIRED {
            self.retired.remove(0);
        }
        self.retired.push(id);
    }
}

#[derive(Deserialize)]
struct FusionEvent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
    data: FusionData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FusionData {
    chosen_model: Option<String>,
    fusion_id: Option<String>,
    pattern: Option<String>,
    phase_kind: Option<String>,
    model: Option<String>,
    usage: Option<FusionUsage>,
    target_model: Option<String>,
    final_source_model: Option<String>,
    outcome: Option<String>,
}

#[derive(Deserialize)]
struct FusionUsage {
    model: Option<String>,
    #[serde(rename = "isAuto")]
    is_auto: Option<bool>,
    fusion: Option<FusionPhase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FusionPhase {
    fusion_id: Option<String>,
    phase_kind: Option<String>,
    pattern: Option<String>,
}

/// The most one Refresh reads of the Event Log: what the last one left
/// unread, or the last this many bytes, into a new summary, when that is
/// more. Telling why a Step
/// missed the cache needs the Step before it too, and large tool output or
/// images between the two can push that one megabytes back.
const WINDOW: u64 = 4 * 1024 * 1024;

/// How many bytes before a saved offset are hashed, to tell a log that was
/// rewritten from one that only grew.
const FINGERPRINT_BYTES: u64 = 256;

/// Raised when the fields of a saved [`Summary`] change meaning, so that
/// summaries written by an older build are read as absent.
const VERSION: u32 = 1;

/// What the status line has made of a Session's Event Log so far. One is
/// saved per Session between Refreshes.
///
/// A new consumer adds a `#[serde(default)]` field here and updates
/// `Summary::fold` (or bumps `VERSION` when older saved summaries must not
/// be read).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// `VERSION` when it was written.
    #[serde(default)]
    version: u32,
    /// Where the last Refresh stopped reading: the first byte it has not
    /// read, which is the start of a line or the end of the log.
    #[serde(default)]
    offset: u64,
    /// Hash of the bytes just before `offset`.
    #[serde(default)]
    fingerprint: u64,
    /// The latest main-agent Usage Record that has a tool count.
    pub usage: Option<UsageRecord>,
    /// The main events that ended within the kept window of time, with the
    /// Step before them.
    #[serde(default)]
    pub recent: RecentEvents,
    #[serde(default)]
    pub fusion: FusionState,
}

impl Summary {
    /// Folds one whole line of the Event Log into the summary.
    fn fold(&mut self, line: &[u8], now: u64, visible_seconds: u64) {
        match kind(line).as_deref() {
            Some("session.usage_record") => {
                if let Some(usage) = main_agent_usage(line) {
                    self.usage = Some(usage);
                }
                if let Some(step) = main_step(line) {
                    self.recent
                        .push(MainEvent::Step(step), now, visible_seconds);
                }
                self.fusion.fold(line);
            }
            Some("session.compaction_complete") => {
                if let Some(done) = main_compaction(line) {
                    self.recent
                        .push(MainEvent::Compaction(done), now, visible_seconds);
                }
            }
            Some(event_kind) if is_fusion_routing_event(event_kind) => {
                self.fusion.fold(line);
            }
            _ => {}
        }
    }

    /// Records that a Refresh stopped reading at `offset`, leaving the rest
    /// for the next one.
    fn stopped_at(&mut self, file: &mut File, offset: u64) {
        if self.offset != offset {
            self.offset = offset;
            self.fingerprint = fingerprint(file, offset);
        }
    }
}

/// Path of a Session's saved summary, e.g. `events_<hash>.json`.
pub fn state_path(session_id: &str) -> PathBuf {
    state::session_file("events", session_id)
}

/// Brings the Summary saved at `state_path` up to date with the Event Log in
/// `dir` and saves it there. Without a `state_path`, when the saved one does
/// not match the log, or when more than [`WINDOW`] bytes are new since it, it
/// reads the last [`WINDOW`] bytes into a new one.
/// `None` when the log cannot be opened.
///
/// A Refresh reads only what the log has beyond the point the last one
/// stopped at. A log that is shorter there, or whose bytes there differ, was
/// rewritten or truncated, so it is read again from its end. Main events
/// that ended more than `visible_seconds` (the Flash window,
/// `flash.visible_seconds`) before `now` (Unix seconds) are left out.
pub fn read(
    state_path: Option<&Path>,
    dir: &Path,
    now: u64,
    visible_seconds: u64,
) -> Option<Summary> {
    let mut file = File::open(dir.join("events.jsonl")).ok()?;
    let len = file.metadata().ok()?.len();
    let mut advance = |saved: Option<Summary>| {
        let saved = saved.filter(|saved| saved.version == VERSION);
        update(saved, &mut file, len, now, visible_seconds)
    };
    Some(match state_path {
        Some(path) => state::update_snapshot(path, advance),
        None => advance(None),
    })
}

/// Reads what the log has beyond `saved` into it. Without a `saved` that
/// matches the log and is less than [`WINDOW`] bytes behind it, it reads the
/// log's last [`WINDOW`] bytes into a new one.
fn update(
    saved: Option<Summary>,
    file: &mut File,
    len: u64,
    now: u64,
    visible_seconds: u64,
) -> Summary {
    let window_start = len.saturating_sub(WINDOW);
    let (mut summary, mut from) = match saved {
        // More than a window can arrive between two Refreshes of a Session
        // whose segments were hidden. What the skipped part held is unknown,
        // so the log is then read like a first time.
        Some(saved)
            if (window_start..=len).contains(&saved.offset)
                && fingerprint(file, saved.offset) == saved.fingerprint =>
        {
            let from = saved.offset;
            (saved, from)
        }
        _ => (
            Summary {
                version: VERSION,
                ..Default::default()
            },
            window_start,
        ),
    };

    // Begin one byte early: when that byte is a newline, `from` starts a line.
    let start = from.saturating_sub(1);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return summary;
    }
    let mut body = bytes.as_slice();
    if from > 0 {
        // `from` can sit inside a line. Drop its cut-off beginning, or wait
        // for the rest of it when nothing whole follows.
        let Some(line_end) = body.iter().position(|&b| b == b'\n') else {
            return summary;
        };
        body = &body[line_end + 1..];
        from = start + line_end as u64 + 1;
    }

    // A last line without its newline is still being written, so it waits
    // for the next Refresh.
    let whole = body
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |end| end as u64 + 1);
    for line in body[..whole as usize].split(|&b| b == b'\n') {
        summary.fold(line, now, visible_seconds);
    }
    summary.recent.expire(now, visible_seconds);
    summary.stopped_at(file, from + whole);
    summary
}

/// Hash of the up to [`FINGERPRINT_BYTES`] before `offset`. A read that
/// fails hashes fewer bytes, or none, which the next Refresh does not match:
/// the log is then read again, the safe way to be wrong.
fn fingerprint(file: &mut File, offset: u64) -> u64 {
    let count = offset.min(FINGERPRINT_BYTES);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(offset - count)).is_ok() {
        let _ = file.take(count).read_to_end(&mut bytes);
    }
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// An Event Log line that starts with its type field, as Copilot CLI writes
/// every one.
const TYPE_FIRST: &[u8] = br#"{"type":""#;

/// The type of the event on `line`. Copilot CLI writes it as the first field,
/// which is matched without parsing; any other line is parsed for its
/// top-level `type` field.
fn kind(line: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(after) = line.strip_prefix(TYPE_FIRST) {
        let kind = std::str::from_utf8(after).ok()?.split('"').next()?;
        return Some(Cow::Borrowed(kind));
    }
    serde_json::from_slice::<Typed>(line)
        .ok()
        .map(|typed| typed.kind)
}

/// The top-level type field of an event line.
#[derive(Deserialize)]
struct Typed<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
}

/// Whether an event of this type can change the Fusion Routing.
fn is_fusion_routing_event(kind: &str) -> bool {
    kind.starts_with("session.fusion_")
        || matches!(
            kind,
            "assistant.fusion_phase_completed"
                | "session.model_change"
                | "session.auto_mode_resolved"
        )
}

fn main_step(line: &[u8]) -> Option<Step> {
    let event: StepEvent = serde_json::from_slice(line).ok()?;
    if event.agent_id.is_some() {
        return None;
    }
    let usage = event.data.usage;
    Some(Step {
        ended_ms: utc::timestamp_ms(&event.timestamp)?,
        duration_ms: usage.duration.unwrap_or(0),
        model: usage.model?,
        input_tokens: usage.input_tokens?,
        cache_read_tokens: usage.cache_read_tokens.unwrap_or(0),
        cache_write_tokens: usage.cache_write_tokens.unwrap_or(0),
        cache_expires_ms: usage
            .cache_expires_at
            .as_deref()
            .and_then(utc::timestamp_ms),
        tool_tokens: usage.tool_token_count?,
        available_tools: usage.available_tool_count,
        uncached_nano_aiu: usage
            .copilot_usage
            .and_then(|usage| uncached_nano_aiu(&usage.token_details)),
    })
}

/// What the input and cache write tokens cost, in nano AIU: cache reads and
/// output are left out.
fn uncached_nano_aiu(details: &[TokenDetail]) -> Option<NanoAiu> {
    let mut costs = details
        .iter()
        .filter(|detail| {
            detail.token_type == "input" || detail.token_type.starts_with("cache_write")
        })
        .map(|detail| {
            (u128::from(detail.token_count) * u128::from(detail.cost_per_batch))
                .checked_div(u128::from(detail.batch_size))
        })
        .peekable();
    costs.peek()?;
    let total = costs.try_fold(0u128, |total, cost| total.checked_add(cost?))?;
    u64::try_from(total).ok().map(NanoAiu::new)
}

fn main_compaction(line: &[u8]) -> Option<Compaction> {
    let event: CompactionEvent = serde_json::from_slice(line).ok()?;
    if event.agent_id.is_some() || !event.data.success {
        return None;
    }
    Some(Compaction {
        ended_ms: utc::timestamp_ms(&event.timestamp)?,
        tokens_before: event.data.pre_compaction_tokens?,
        tokens_after: event.data.post_compaction_tokens?,
    })
}

#[derive(Deserialize)]
struct StepEvent {
    data: StepData,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
    timestamp: String,
}

#[derive(Deserialize)]
struct StepData {
    usage: StepUsage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepUsage {
    model: Option<String>,
    input_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    cache_expires_at: Option<String>,
    duration: Option<u64>,
    tool_token_count: Option<u64>,
    available_tool_count: Option<u64>,
    copilot_usage: Option<CopilotUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CopilotUsage {
    #[serde(default)]
    token_details: Vec<TokenDetail>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenDetail {
    token_type: String,
    token_count: u64,
    cost_per_batch: u64,
    batch_size: u64,
}

#[derive(Deserialize)]
struct CompactionEvent {
    data: CompactionData,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
    timestamp: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompactionData {
    #[serde(default)]
    success: bool,
    pre_compaction_tokens: Option<u64>,
    post_compaction_tokens: Option<u64>,
}

/// The record on `line`, unless it is a sub-agent's (those carry an
/// `agentId`, and run with a tool set of their own) or has no tool count.
fn main_agent_usage(line: &[u8]) -> Option<UsageRecord> {
    let event: UsageEvent = serde_json::from_slice(line).ok()?;
    if event.agent_id.is_some() {
        return None;
    }
    Some(UsageRecord {
        tool_tokens: event.data.usage.tool_token_count?,
    })
}

#[derive(Deserialize)]
struct UsageEvent {
    data: UsageData,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
}

#[derive(Deserialize)]
struct UsageData {
    usage: Usage,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(rename = "toolTokenCount")]
    tool_token_count: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::thread;
    use std::time::Duration;
    use tempfile::TempDir;

    // What is read of the Usage Records.

    #[test]
    fn test_reads_the_tool_tokens_of_a_main_agent_record() {
        let dir = session_dir(&[main_record(68_000)]);
        assert_eq!(refresh(dir.path()).usage, usage(68_000));
    }

    #[test]
    fn test_ignores_a_later_sub_agent_record() {
        let dir = session_dir(&[main_record(68_000), sub_agent_record(12_000)]);
        assert_eq!(refresh(dir.path()).usage, usage(68_000));
    }

    #[test]
    fn test_the_last_main_agent_record_wins() {
        let dir = session_dir(&[main_record(9_000), main_record(68_000)]);
        assert_eq!(refresh(dir.path()).usage, usage(68_000));
    }

    #[test]
    fn test_skips_a_record_without_a_tool_count() {
        let no_count = main_record(1).replace(r#""toolTokenCount":1,"#, "");
        let dir = session_dir(&[main_record(9_000), no_count]);
        assert_eq!(refresh(dir.path()).usage, usage(9_000));
    }

    #[test]
    fn test_no_usage_record_gives_none() {
        let message = r#"{"type":"assistant.message","data":{"content":"hi"},"id":"c1","timestamp":"2026-10-18T10:00:00.000Z"}"#;
        let summary = summary_of(&[message.to_string()]);
        assert_eq!(summary.usage, None);
        assert_eq!(summary.recent, RecentEvents::default());
    }

    #[test]
    fn test_an_empty_log_gives_an_empty_summary_until_something_is_appended() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.jsonl");
        fs::write(&log, "").unwrap();
        let empty = Summary {
            version: VERSION,
            ..Default::default()
        };
        assert_eq!(refresh(dir.path()), empty);

        append(dir.path(), &main_record(68_000));
        assert_eq!(refresh(dir.path()), summary_of(&[main_record(68_000)]));
    }

    #[test]
    fn test_missing_event_log_gives_none_and_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let state = saved_at(dir.path());
        assert_eq!(read(Some(&state), dir.path(), now(), 90), None);
        assert_eq!(
            read(Some(&state), &dir.path().join("gone"), now(), 90),
            None
        );
        assert!(!state.exists());
    }

    // The first read, and how much any Refresh reads.

    #[test]
    fn test_a_first_read_reads_about_the_last_4_mb() {
        let near = session_dir(&[main_record(68_000), filler(3_900_000)]);
        assert_eq!(refresh(near.path()).usage, usage(68_000));
        let far = session_dir(&[main_record(68_000), filler(4_200_000)]);
        assert_eq!(refresh(far.path()).usage, None);
    }

    #[test]
    fn test_a_record_cut_by_the_window_start_is_ignored() {
        let record = main_record(68_000);
        let log = |padding: usize| session_dir(&[record.clone(), filler(padding)]);
        let base = filler(0).len() as u64;
        // The log is one byte longer than the window: the window starts at
        // the record, then one byte into it.
        let whole = log((WINDOW - record.len() as u64 - 2 - base) as usize);
        assert_eq!(refresh(whole.path()).usage, usage(68_000));
        let cut = log((WINDOW - record.len() as u64 - 1 - base) as usize);
        assert_eq!(refresh(cut.path()).usage, None);
    }

    #[test]
    fn test_without_a_place_to_save_the_log_is_read_from_its_end_every_time() {
        let dir = session_dir(&[main_record(9_000)]);
        assert_eq!(
            read(None, dir.path(), now(), 90).unwrap().usage,
            usage(9_000)
        );

        append(dir.path(), &main_record(68_000));
        assert_eq!(
            read(None, dir.path(), now(), 90).unwrap().usage,
            usage(68_000)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    // What the saved summary adds.

    #[test]
    fn test_a_later_refresh_reads_only_what_was_appended() {
        let dir = session_dir(&[main_record(9_000)]);
        assert_eq!(refresh(dir.path()).usage, usage(9_000));

        append(dir.path(), &main_record(68_000));
        let summary = refresh(dir.path());

        assert_eq!(summary.usage, usage(68_000));
        assert_eq!(
            summary,
            summary_of(&[main_record(9_000), main_record(68_000)])
        );
    }

    #[test]
    fn test_a_refresh_without_new_events_rewrites_nothing() {
        let dir = session_dir(&[step_line("10:09:00", 9_000)]);
        let state = saved_at(dir.path());
        let first = refresh(dir.path());
        let written = fs::metadata(&state).unwrap().modified().unwrap();

        thread::sleep(Duration::from_millis(50));
        assert_eq!(refresh(dir.path()), first);

        assert_eq!(fs::metadata(&state).unwrap().modified().unwrap(), written);
    }

    #[test]
    fn test_a_half_written_last_line_waits_for_the_rest_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let first = step_line("10:09:00", 9_000);
        let second = step_line("10:09:30", 68_000);
        let log = dir.path().join("events.jsonl");
        fs::write(&log, format!("{first}\n{}", &second[..60])).unwrap();
        assert_eq!(refresh(dir.path()).recent.events, [event_of(&first)]);
        assert_eq!(refresh(dir.path()).recent.events, [event_of(&first)]);

        append(dir.path(), &second[60..]);

        assert_eq!(refresh(dir.path()), summary_of(&[first, second]));
    }

    #[test]
    fn test_a_step_read_on_an_earlier_refresh_is_the_one_a_later_step_is_compared_with() {
        let dir = session_dir(&[step_line("10:00:00", 1_000)]);
        let first = refresh(dir.path());
        assert_eq!(
            first.recent.previous.as_ref().map(|step| step.ended_ms),
            Some(at("10:00:00"))
        );

        // More than a window in all, but less on each Refresh.
        append(dir.path(), &filler(2_100_000));
        refresh(dir.path());
        let last = step_line("10:09:30", 2_000);
        append(dir.path(), &filler(2_100_000));
        append(dir.path(), &last);
        let later = refresh(dir.path());

        assert_eq!(
            later.recent.previous.as_ref().map(|step| step.ended_ms),
            Some(at("10:00:00"))
        );
        assert_eq!(later.recent.events, [event_of(&last)]);
        // Nothing new: the log is larger than a window, and reading it from
        // the end again would lose the first Step.
        assert_eq!(refresh(dir.path()), later);
    }

    #[test]
    fn test_more_than_the_window_arriving_at_once_is_read_like_a_first_refresh() {
        // What the skipped part held is unknown, so nothing read before it is
        // kept: a Step there would be the real predecessor of `last`.
        let first = step_line("10:08:40", 1_000);
        let last = step_line("10:09:00", 3_000);
        let dir = session_dir(&[first.clone(), resolved("f", "single")]);
        let before = refresh(dir.path());
        assert_eq!(before.recent.events, [event_of(&first)]);
        assert!(before.fusion.routing().is_some());

        append(dir.path(), &step_line("10:08:45", 2_000));
        append(dir.path(), &filler(4_200_000));
        append(dir.path(), &last);
        let summary = refresh(dir.path());

        assert_eq!(summary.usage, usage(3_000));
        assert_eq!(summary.recent.previous, None);
        assert_eq!(summary.recent.events, [event_of(&last)]);
        assert_eq!(summary.fusion.routing(), None);
        assert_eq!(summary, read(None, dir.path(), now(), 90).unwrap());
    }

    #[test]
    fn test_events_age_out_of_the_saved_summary_as_time_passes() {
        let line = step_line("10:09:00", 9_000);
        let dir = session_dir(std::slice::from_ref(&line));
        assert_eq!(refresh(dir.path()).recent.events, [event_of(&line)]);

        let later = read(
            Some(&saved_at(dir.path())),
            dir.path(),
            at("10:10:31") / 1_000,
            90,
        );
        let recent = later.unwrap().recent;

        assert_eq!(recent.events, []);
        assert_eq!(recent.previous, Some(the_step(event_of(&line))));
    }

    #[test]
    fn test_a_malformed_line_is_skipped_and_not_read_again() {
        let torn = r#"{"type":"session.usage_record","data":{"usage""#;
        let first = step_line("10:09:00", 9_000);
        let dir = session_dir(&[first.clone(), torn.to_string()]);
        assert_eq!(refresh(dir.path()).recent.events, [event_of(&first)]);

        let second = step_line("10:09:30", 68_000);
        append(dir.path(), &second);

        assert_eq!(
            refresh(dir.path()),
            summary_of(&[first, torn.to_string(), second])
        );
    }

    #[test]
    fn test_an_event_is_read_however_its_fields_are_ordered() {
        // Copilot CLI writes `type` first. A line that starts with another
        // field is still read.
        let record = r#"{"data":{"usage":{"toolTokenCount":68000}},"type":"session.usage_record"}"#;
        let compacted = r#"{"timestamp":"2026-10-18T10:09:10.000Z","data":{"success":true,"preCompactionTokens":164036,"postCompactionTokens":50983},"type":"session.compaction_complete"}"#;
        let decision =
            r#"{"data":{"fusionId":"f","pattern":"single"},"type":"session.fusion_resolved"}"#;
        let lines = [record, compacted, decision].map(str::to_string);
        let summary = summary_of(&lines);

        assert_eq!(summary.usage, usage(68_000));
        assert_eq!(summary.recent.events, [compaction("10:09:10")]);
        assert_eq!(
            summary.fusion.routing().map(|route| route.pattern.as_str()),
            Some("single")
        );
    }

    #[test]
    fn test_an_event_type_is_read_from_its_top_level_field() {
        // A nested `type` that comes first, and spaces a JSON writer may add.
        let record = r#"{"data":{"type":"hook.start","usage":{"toolTokenCount":68000}},"type":"session.usage_record"}"#;
        let decision = r#"{"type": "session.fusion_resolved", "data": {"fusionId": "f", "pattern": "single"}}"#;
        let summary = summary_of(&[record, decision].map(str::to_string));

        assert_eq!(summary.usage, usage(68_000));
        assert_eq!(
            summary.fusion.routing().map(|route| route.pattern.as_str()),
            Some("single")
        );
    }

    #[test]
    fn test_an_unknown_event_type_is_skipped() {
        let line = step_line("10:09:00", 9_000);
        let dir = session_dir(&[filler(10), line.clone(), filler(10)]);
        let summary = refresh(dir.path());

        assert_eq!(summary.usage, usage(9_000));
        assert_eq!(summary.recent.events, [event_of(&line)]);
    }

    // A log that was rewritten.

    #[test]
    fn test_a_rewritten_log_that_grew_past_the_stopped_at_offset_is_read_again() {
        let first = step_line("10:00:00", 1_000);
        let second = step_line("10:09:00", 2_000);
        let dir = session_dir(&[first.clone(), second.clone()]);
        assert_eq!(refresh(dir.path()).recent.events, [event_of(&second)]);

        // The last Step was replaced, and more followed it than the log held
        // before.
        let replaced = format!(
            r#"{},"pad":"{}"}}"#,
            step_line("10:09:30", 3_000).trim_end_matches('}'),
            "x".repeat(400)
        );
        fs::write(
            dir.path().join("events.jsonl"),
            format!("{first}\n{replaced}\n"),
        )
        .unwrap();
        let summary = refresh(dir.path());

        assert_eq!(summary.usage, usage(3_000));
        assert_eq!(summary.recent.events, [event_of(&replaced)]);
    }

    #[test]
    fn test_a_log_shorter_than_where_the_last_refresh_stopped_is_read_again() {
        let first = step_line("10:00:00", 1_000);
        let dir = session_dir(&[first, step_line("10:09:00", 2_000)]);
        refresh(dir.path());

        let kept = step_line("10:09:30", 3_000);
        fs::write(dir.path().join("events.jsonl"), format!("{kept}\n")).unwrap();

        assert_eq!(refresh(dir.path()), summary_of(&[kept]));
    }

    // A saved summary that cannot be used.

    #[test]
    fn test_a_saved_summary_from_another_version_is_not_trusted() {
        let dir = session_dir(&[step_line("10:09:00", 9_000)]);
        let state = saved_at(dir.path());
        let mut saved = serde_json::to_value(refresh(dir.path())).unwrap();
        saved["version"] = 99.into();
        saved["usage"] = serde_json::json!({ "tool_tokens": 1 });
        fs::write(&state, saved.to_string()).unwrap();

        assert_eq!(refresh(dir.path()).usage, usage(9_000));
    }

    #[test]
    fn test_an_unreadable_saved_summary_is_started_over() {
        let dir = session_dir(&[step_line("10:09:00", 9_000)]);
        fs::write(saved_at(dir.path()), "not json").unwrap();

        assert_eq!(
            refresh(dir.path()),
            summary_of(&[step_line("10:09:00", 9_000)])
        );
    }

    #[test]
    fn test_a_summary_that_cannot_be_saved_still_comes_back() {
        let dir = session_dir(&[main_record(68_000)]);
        // Nothing can be renamed onto a directory.
        let state = saved_at(dir.path());
        fs::create_dir(&state).unwrap();

        assert_eq!(
            read(Some(&state), dir.path(), now(), 90).unwrap().usage,
            usage(68_000)
        );
    }

    #[test]
    fn test_an_older_summary_saving_over_a_newer_one_loses_nothing() {
        // Two Refreshes of one Session can overlap. The slower one loaded its
        // summary before the other saved, and can save after it.
        let first = step_line("10:09:00", 9_000);
        let dir = session_dir(std::slice::from_ref(&first));
        let state = saved_at(dir.path());
        refresh(dir.path());
        let older = dir.path().join("older.json");
        fs::copy(&state, &older).unwrap();

        let second = step_line("10:09:10", 2_000);
        append(dir.path(), &second);
        refresh(dir.path());
        fs::copy(&older, &state).unwrap();

        let third = step_line("10:09:20", 3_000);
        append(dir.path(), &third);
        let summary = refresh(dir.path());

        assert_eq!(summary, summary_of(&[first, second, third]));
    }

    // Fusion Routing.

    #[test]
    fn test_fusion_uses_only_complete_recent_lines_and_skips_partial_writes() {
        let decision = resolved("f", "single");
        // The decision is further back than one window.
        assert!(routing(&[decision.clone(), filler(4_200_000)]).is_none());

        // The window starts inside the filler, and the last line is half written.
        let inside = [
            filler(4_200_000),
            decision,
            r#"{"type":"session.fusion_resolved","data":{"fusionId":"partial"#.to_string(),
        ];
        assert_eq!(routing(&inside).unwrap().pattern, "single");
    }

    #[test]
    fn test_late_events_do_not_revive_a_route_hidden_by_an_unsupported_decision() {
        assert!(
            routing(&[
                resolved("old", "single"),
                resolved("new", "unknown"),
                completed("old", "single"),
                fusion_usage("old", "single"),
            ])
            .is_none()
        );
    }

    #[test]
    fn test_late_events_do_not_revive_a_route_cleared_by_a_reset() {
        assert!(
            routing(&[
                resolved("old", "single"),
                MODEL_CHANGE.to_string(),
                completed("old", "single"),
            ])
            .is_none()
        );
    }

    #[test]
    fn test_late_events_do_not_revive_a_replaced_route() {
        let route = routing(&[
            resolved("old", "single"),
            resolved("new", "cascade"),
            completed("old", "single"),
        ])
        .unwrap();

        assert_eq!(route.pattern, "cascade");
        assert_eq!(route.final_model, None);
    }

    #[test]
    fn test_a_new_fusion_id_replaces_the_route_when_its_decision_line_is_missing() {
        let observed =
            routing(&[resolved("old", "single"), fusion_usage("new", "cascade")]).unwrap();
        assert_eq!(observed.pattern, "cascade");
        assert_eq!(
            observed.observed,
            vec![("primary".to_string(), "m-new".to_string())]
        );

        let done = routing(&[resolved("old", "single"), completed("new", "critique")]).unwrap();
        assert_eq!(done.pattern, "critique");
        assert_eq!(done.final_model.as_deref(), Some("m-new"));
    }

    #[test]
    fn test_a_routing_is_kept_however_much_is_appended_over_several_refreshes() {
        let dir = session_dir(&[
            resolved("current", "critique"),
            fusion_usage("current", "critique"),
        ]);
        let first = refresh(dir.path()).fusion.routing().cloned().unwrap();
        assert_eq!(first.pattern, "critique");

        // More than a window in all, but less on each Refresh.
        append(dir.path(), &filler(2_100_000));
        refresh(dir.path());
        append(dir.path(), &filler(2_100_000));

        assert_eq!(refresh(dir.path()).fusion.routing(), Some(&first));
    }

    #[test]
    fn test_routing_folded_one_refresh_at_a_time_matches_one_read() {
        let dir = session_dir(&[resolved("old", "single")]);
        assert_eq!(
            refresh(dir.path()).fusion.routing().unwrap().pattern,
            "single"
        );

        append(dir.path(), &resolved("new", "cascade"));
        append(dir.path(), &completed("old", "single"));
        let summary = refresh(dir.path());

        assert_eq!(
            summary.fusion.routing().unwrap().pattern,
            "cascade",
            "a late event must not revive a replaced route"
        );
        assert_eq!(
            summary,
            summary_of(&[
                resolved("old", "single"),
                resolved("new", "cascade"),
                completed("old", "single"),
            ])
        );
    }

    #[test]
    fn test_only_the_most_recently_retired_fusion_ids_are_remembered() {
        let mut lines = vec![resolved("fusion-0", "single")];
        for n in 1..=MAX_RETIRED + 2 {
            lines.push(resolved(&format!("fusion-{n}"), "single"));
        }

        let retired = summary_of(&lines).fusion.retired;

        // Decisions fusion-1 to fusion-10 each retired the one before, so the
        // last eight of fusion-0 to fusion-9 are kept.
        let expected: Vec<String> = (2..=MAX_RETIRED + 1)
            .map(|n| format!("fusion-{n}"))
            .collect();
        assert_eq!(retired, expected);
    }

    // The kept window of main events.

    #[test]
    fn test_an_event_is_kept_until_it_is_older_than_the_window() {
        let kept = |time| {
            let mut recent = RecentEvents::default();
            recent.push(step(time), now(), 90);
            recent.events.len()
        };
        assert_eq!(kept("10:08:30"), 1);
        assert_eq!(kept("10:08:29"), 0);
    }

    #[test]
    fn test_events_stay_in_the_order_they_happened() {
        let mut recent = RecentEvents::default();
        recent.push(compaction("10:08:40"), now(), 90);
        recent.push(step("10:09:00"), now(), 90);
        recent.push(step("10:09:30"), now(), 90);

        let ends: Vec<u64> = recent.events.iter().map(MainEvent::ended_ms).collect();
        assert_eq!(ends, [at("10:08:40"), at("10:09:00"), at("10:09:30")]);
        assert_eq!(recent.previous, None);
    }

    #[test]
    fn test_a_step_that_ages_out_stays_as_the_one_the_kept_steps_are_compared_with() {
        let mut recent = RecentEvents::default();
        recent.push(step("10:00:00"), now(), 90);
        recent.push(step("10:09:00"), now(), 90);

        assert_eq!(recent.previous, Some(the_step(step("10:00:00"))));
        assert!(!recent.compacted_since_previous);
        assert_eq!(recent.events, [step("10:09:00")]);
    }

    #[test]
    fn test_events_age_out_as_time_passes_without_new_ones() {
        let mut recent = RecentEvents::default();
        recent.push(step("10:09:30"), now(), 90);
        assert_eq!(recent.events, [step("10:09:30")]);

        // The Step is 90 s old at 10:11:00 and one second too old after it.
        recent.expire(at("10:11:00") / 1_000, 90);
        assert_eq!(recent.events, [step("10:09:30")]);
        recent.expire(at("10:11:01") / 1_000, 90);
        assert_eq!(recent.events, []);
        assert_eq!(recent.previous, Some(the_step(step("10:09:30"))));
    }

    #[test]
    fn test_a_compaction_that_ages_out_is_still_known_to_precede_the_kept_steps() {
        let mut recent = RecentEvents::default();
        recent.push(step("09:50:00"), now(), 90);
        recent.push(compaction("10:00:30"), now(), 90);
        recent.push(step("10:09:00"), now(), 90);

        assert_eq!(
            recent.previous.as_ref().map(|step| step.ended_ms),
            Some(at("09:50:00"))
        );
        assert!(recent.compacted_since_previous);
        assert_eq!(recent.events, [step("10:09:00")]);
    }

    #[test]
    fn test_the_kept_step_is_the_one_right_before_the_kept_events() {
        let mut recent = RecentEvents::default();
        for event in [
            step("09:40:00"),
            compaction("09:45:00"),
            step("10:08:00"),
            compaction("10:09:30"),
            step("10:09:50"),
        ] {
            recent.push(event, now(), 90);
        }

        assert_eq!(
            recent.previous.as_ref().map(|step| step.ended_ms),
            Some(at("10:08:00"))
        );
        // The aged-out compaction came before that Step, and the later one
        // is still among the kept events.
        assert!(!recent.compacted_since_previous);
        assert_eq!(recent.events, [compaction("10:09:30"), step("10:09:50")]);
    }

    #[test]
    fn test_the_latest_step_is_the_newest_kept_one_past_any_later_compaction() {
        let mut recent = RecentEvents::default();
        for event in [
            step("10:00:00"),
            step("10:09:00"),
            step("10:09:30"),
            compaction("10:09:50"),
        ] {
            recent.push(event, now(), 90);
        }

        assert_eq!(
            recent.latest_step().map(|step| step.ended_ms),
            Some(at("10:09:30"))
        );
    }

    #[test]
    fn test_the_latest_step_is_the_aged_out_one_when_no_step_is_kept() {
        let mut recent = RecentEvents::default();
        assert_eq!(recent.latest_step(), None);

        recent.push(step("10:00:00"), now(), 90);
        recent.push(compaction("10:09:50"), now(), 90);

        assert_eq!(
            recent.latest_step().map(|step| step.ended_ms),
            Some(at("10:00:00"))
        );
    }

    #[test]
    fn test_a_compaction_with_no_step_before_it_is_remembered_on_its_own() {
        let mut recent = RecentEvents::default();
        recent.push(compaction("10:00:30"), now(), 90);

        assert_eq!(recent.events, []);
        assert_eq!(recent.previous, None);
        assert!(recent.compacted_since_previous);
    }

    // Helpers.

    // The lines the examples are written with.

    /// A main-agent Usage Record line, shaped like Copilot CLI 1.0.98 writes it.
    fn main_record(tool_tokens: u64) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","initiator":"agent","toolTokenCount":{tool_tokens},"availableToolCount":45}}}},"id":"a1","parentId":"a0","timestamp":"2026-10-18T10:00:00.000Z"}}"#
        )
    }

    /// A sub-agent Usage Record line: same shape, plus a top-level `agentId`.
    fn sub_agent_record(tool_tokens: u64) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","initiator":"sub-agent","toolTokenCount":{tool_tokens},"availableToolCount":43}}}},"id":"b1","parentId":"b0","timestamp":"2026-10-18T10:00:05.000Z","agentId":"9b2dbb13-730f-4cb3-b88c-740acc684772"}}"#
        )
    }

    /// A main-agent Usage Record line with every field a Step is read from,
    /// which ended at `time` (`HH:MM:SS` on the test day).
    fn step_line(time: &str, tool_tokens: u64) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","inputTokens":120000,"cacheReadTokens":100000,"cacheWriteTokens":20000,"duration":5000,"toolTokenCount":{tool_tokens},"availableToolCount":69,"copilotUsage":{{"tokenDetails":[{{"tokenType":"input","tokenCount":20000,"costPerBatch":200000000000,"batchSize":1000000}}]}}}}}},"id":"a1","parentId":"a0","timestamp":"2026-10-18T{time}.000Z"}}"#
        )
    }

    /// A successful compaction line that ended at `time`.
    fn compaction_line(time: &str) -> String {
        format!(
            r#"{{"type":"session.compaction_complete","data":{{"success":true,"preCompactionTokens":164036,"postCompactionTokens":50983}},"timestamp":"2026-10-18T{time}.000Z"}}"#
        )
    }

    /// A line of another event type, `len` bytes of padding long.
    fn filler(len: usize) -> String {
        format!(
            r#"{{"type":"hook.start","data":{{"pad":"{}"}}}}"#,
            "x".repeat(len)
        )
    }

    fn resolved(id: &str, pattern: &str) -> String {
        format!(
            r#"{{"type":"session.fusion_resolved","data":{{"fusionId":"{id}","pattern":"{pattern}"}}}}"#
        )
    }

    fn completed(id: &str, pattern: &str) -> String {
        format!(
            r#"{{"type":"session.fusion_completed","data":{{"fusionId":"{id}","pattern":"{pattern}","finalSourceModel":"m-{id}","outcome":"ok"}}}}"#
        )
    }

    fn fusion_usage(id: &str, pattern: &str) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"m-{id}","fusion":{{"fusionId":"{id}","pattern":"{pattern}","phaseKind":"primary"}}}}}}}}"#
        )
    }

    const MODEL_CHANGE: &str = r#"{"type":"session.model_change","data":{}}"#;

    // The reader, used the way a Refresh uses it.

    /// A session directory whose `events.jsonl` holds `lines`.
    fn session_dir(lines: &[String]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("events.jsonl"), lines.join("\n") + "\n").unwrap();
        dir
    }

    /// Where the summaries of the session in `dir` are saved between Refreshes.
    fn saved_at(dir: &Path) -> PathBuf {
        dir.join("summary.json")
    }

    /// One Refresh of the session in `dir` at 10:10:00, keeping 90 s of main events.
    fn refresh(dir: &Path) -> Summary {
        read(Some(&saved_at(dir)), dir, now(), 90).unwrap()
    }

    /// What one Refresh makes of a session whose Event Log holds exactly `lines`.
    fn summary_of(lines: &[String]) -> Summary {
        refresh(session_dir(lines).path())
    }

    /// Appends `line` to the session's Event Log.
    fn append(dir: &Path, line: &str) {
        let mut log = fs::OpenOptions::new()
            .append(true)
            .open(dir.join("events.jsonl"))
            .unwrap();
        log.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    /// The Fusion routing after one Refresh of a session whose Event Log
    /// holds `lines`.
    fn routing(lines: &[String]) -> Option<FusionRouting> {
        summary_of(lines).fusion.routing().cloned()
    }

    fn usage(tool_tokens: u64) -> Option<UsageRecord> {
        Some(UsageRecord { tool_tokens })
    }

    /// Unix milliseconds of `time` (`HH:MM:SS` on the test day).
    fn at(time: &str) -> u64 {
        utc::timestamp_ms(&format!("2026-10-18T{time}.000Z")).unwrap()
    }

    /// The test day's 10:10:00, the `now` of the examples, in Unix seconds.
    fn now() -> u64 {
        at("10:10:00") / 1_000
    }

    /// The Step on a record line, as the reader folds it.
    fn event_of(line: &str) -> MainEvent {
        MainEvent::Step(main_step(line.as_bytes()).unwrap())
    }

    /// A Step that ended at `time`, with 12,829 tool tokens.
    fn step(time: &str) -> MainEvent {
        event_of(&step_line(time, 12_829))
    }

    /// The successful compaction that ended at `time`.
    fn compaction(time: &str) -> MainEvent {
        MainEvent::Compaction(main_compaction(compaction_line(time).as_bytes()).unwrap())
    }

    /// The Step of a `step` event, to compare it with `previous`.
    fn the_step(event: MainEvent) -> Step {
        match event {
            MainEvent::Step(step) => step,
            MainEvent::Compaction(_) => unreachable!("not a Step"),
        }
    }
}
