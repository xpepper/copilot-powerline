//! Reads Copilot CLI's event log (`events.jsonl`) for what the status line
//! payload does not carry.
//!
//! The file is internal and undocumented, so every read fails quietly: a
//! missing or unreadable file, or a line in an unexpected shape, gives `None`
//! and the segment that asked simply hides.

use crate::utc;
use serde::Deserialize;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Every Usage Record line starts with this, so other lines are skipped
/// without parsing them.
const USAGE_RECORD_PREFIX: &[u8] = br#"{"type":"session.usage_record""#;

/// Every compaction result line starts with this.
const COMPACTION_PREFIX: &[u8] = br#"{"type":"session.compaction_complete""#;

/// Something the main agent did: a Step, or a successful compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainEvent {
    Step(Step),
    Compaction(Compaction),
}

/// A main-agent Step, from its Usage Record. Times are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub uncached_nano_aiu: Option<u64>,
}

/// A compaction that replaced older messages with a summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compaction {
    pub ended_ms: u64,
    pub tokens_before: u64,
    pub tokens_after: u64,
}

/// The size of the tool definitions on a main-agent Step, from its Usage
/// Record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentEvents {
    /// The Step before `events`, which the first of them is compared with.
    pub previous: Option<Step>,
    /// Whether a compaction came between `previous` and `events`.
    pub compacted_since_previous: bool,
    pub events: Vec<MainEvent>,
}

impl RecentEvents {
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

/// How much of the end of the Event Log is read. The latest main-agent Usage
/// Record sat within 317 KB of the end in every one of 138 recent sessions,
/// so a window of 1 MB finds it without reading the whole log.
const TAIL_WINDOW: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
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

/// What the Event Log has said about Fusion Routing so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FusionState {
    routing: Option<FusionRouting>,
    /// Fusion IDs that were replaced, reset or unsupported: late events for
    /// them must not bring their routing back.
    retired: Vec<String>,
}

impl FusionState {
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
                && let Some(id) = data.fusion_id.clone()
            {
                self.retired.push(id);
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
            self.retired.push(id);
        }
    }
}

/// The latest Fusion routing decision in the bounded tail of the Event Log.
pub fn latest_fusion(dir: &Path) -> Option<FusionRouting> {
    let tail = read_tail(&dir.join("events.jsonl"), TAIL_WINDOW)?;
    let mut state = FusionState::default();
    for line in tail.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        if !line.contains("\"session.fusion_")
            && !line.contains("\"assistant.fusion_phase_completed\"")
            && !line.contains("\"session.usage_record\"")
            && !line.contains("\"session.model_change\"")
            && !line.contains("\"session.auto_mode_resolved\"")
        {
            continue;
        }
        let Ok(event) = serde_json::from_str::<FusionEvent>(line) else {
            continue;
        };
        if event.agent_id.is_none() {
            state.apply(event);
        }
    }
    state.routing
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

/// The latest main-agent Usage Record in the Event Log in `dir`.
pub fn latest_main_usage(dir: &Path) -> Option<UsageRecord> {
    latest_main_usage_in(dir, TAIL_WINDOW)
}

fn latest_main_usage_in(dir: &Path, window: u64) -> Option<UsageRecord> {
    let tail = read_tail(&dir.join("events.jsonl"), window)?;
    tail.rsplit(|&b| b == b'\n')
        .filter(|line| line.starts_with(USAGE_RECORD_PREFIX))
        .find_map(main_agent_usage)
}

/// The main agent's Steps and successful compactions in the tail of the
/// Event Log in `dir` that ended within `seconds` before `now` (Unix
/// seconds). A call without tool definitions is a side call (such as one on
/// a small model), not a Step of the conversation, so it is left out like a
/// sub-agent's.
pub fn recent_events(dir: &Path, now: u64, seconds: u64) -> RecentEvents {
    let mut recent = RecentEvents::default();
    let Some(tail) = read_tail(&dir.join("events.jsonl"), MAIN_EVENTS_WINDOW) else {
        return recent;
    };
    tail.split(|&b| b == b'\n')
        .filter_map(|line| match line.starts_with(USAGE_RECORD_PREFIX) {
            true => main_step(line).map(MainEvent::Step),
            false if line.starts_with(COMPACTION_PREFIX) => {
                main_compaction(line).map(MainEvent::Compaction)
            }
            false => None,
        })
        .for_each(|event| recent.push(event, now, seconds));
    recent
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
fn uncached_nano_aiu(details: &[TokenDetail]) -> Option<u64> {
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
    u64::try_from(total).ok()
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

/// How much of the end of the Event Log `main_events` reads. Telling why a
/// Step missed the cache needs the Step before it too, and large tool output
/// or images between the two can push that one megabytes back.
const MAIN_EVENTS_WINDOW: u64 = 4 * 1024 * 1024;

/// The whole lines in the last `window` bytes of the file at `path`.
fn read_tail(path: &Path, window: u64) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(window);
    // Begin one byte early: if that byte is a newline, the first line is whole.
    let from = start.saturating_sub(1);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if from > 0 {
        // The window starts inside a line, so drop its cut-off beginning.
        let line_end = bytes.iter().position(|&b| b == b'\n')?;
        bytes.drain(..=line_end);
    }
    Some(bytes)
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
    use tempfile::TempDir;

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

    /// A session directory whose `events.jsonl` holds `lines`.
    fn session_dir(lines: &[String]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("events.jsonl"), lines.join("\n") + "\n").unwrap();
        dir
    }

    #[test]
    fn test_reads_the_tool_tokens_of_a_main_agent_record() {
        let dir = session_dir(&[main_record(68_000)]);
        assert_eq!(
            latest_main_usage(dir.path()),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
    }

    #[test]
    fn test_ignores_a_later_sub_agent_record() {
        let dir = session_dir(&[main_record(68_000), sub_agent_record(12_000)]);
        assert_eq!(
            latest_main_usage(dir.path()),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
    }

    #[test]
    fn test_the_last_main_agent_record_wins() {
        let dir = session_dir(&[main_record(9_000), main_record(68_000)]);
        assert_eq!(
            latest_main_usage(dir.path()),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
    }

    #[test]
    fn test_skips_a_record_without_a_tool_count() {
        let no_count = main_record(1).replace(r#""toolTokenCount":1,"#, "");
        let dir = session_dir(&[main_record(9_000), no_count]);
        assert_eq!(
            latest_main_usage(dir.path()),
            Some(UsageRecord { tool_tokens: 9_000 })
        );
    }

    #[test]
    fn test_skips_a_half_written_last_line() {
        let half_written = &main_record(68_000)[..60];
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("events.jsonl"),
            format!("{}\n{half_written}", main_record(9_000)),
        )
        .unwrap();
        assert_eq!(
            latest_main_usage(dir.path()),
            Some(UsageRecord { tool_tokens: 9_000 })
        );
    }

    #[test]
    fn test_no_usage_record_gives_none() {
        let message = r#"{"type":"assistant.message","data":{"content":"hi"},"id":"c1","timestamp":"2026-10-18T10:00:00.000Z"}"#;
        let dir = session_dir(&[message.to_string()]);
        assert_eq!(latest_main_usage(dir.path()), None);
    }

    #[test]
    fn test_missing_event_log_gives_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(latest_main_usage(dir.path()), None);
        assert_eq!(latest_main_usage(&dir.path().join("gone")), None);
    }

    /// A line of another event type, `len` bytes of padding long.
    fn filler(len: usize) -> String {
        format!(
            r#"{{"type":"hook.start","data":{{"pad":"{}"}}}}"#,
            "x".repeat(len)
        )
    }

    #[test]
    fn test_ignores_a_record_beyond_the_tail_window() {
        let dir = session_dir(&[main_record(68_000), filler(2_000)]);
        assert_eq!(latest_main_usage_in(dir.path(), 1_000), None);
        assert_eq!(
            latest_main_usage_in(dir.path(), 10_000),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
    }

    #[test]
    fn test_a_record_cut_by_the_window_start_is_ignored() {
        let record = main_record(68_000);
        let dir = session_dir(&[filler(500), record.clone()]);
        let whole_line = record.len() as u64 + 1;
        assert_eq!(
            latest_main_usage_in(dir.path(), whole_line),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
        assert_eq!(latest_main_usage_in(dir.path(), whole_line - 1), None);
    }

    #[test]
    fn test_reads_about_the_last_megabyte_by_default() {
        let near = session_dir(&[main_record(68_000), filler(500_000)]);
        assert_eq!(
            latest_main_usage(near.path()),
            Some(UsageRecord {
                tool_tokens: 68_000
            })
        );
        let far = session_dir(&[main_record(68_000), filler(1_200_000)]);
        assert_eq!(latest_main_usage(far.path()), None);
    }

    #[test]
    fn test_fusion_uses_only_complete_recent_lines_and_skips_partial_writes() {
        let decision =
            r#"{"type":"session.fusion_resolved","data":{"fusionId":"f","pattern":"single"}}"#;
        let outside = session_dir(&[decision.to_string(), filler(1_200_000)]);
        assert!(latest_fusion(outside.path()).is_none());

        let inside = session_dir(&[
            filler(1_200_000),
            decision.to_string(),
            r#"{"type":"session.fusion_resolved","data":{"fusionId":"partial"#.to_string(),
        ]);
        assert_eq!(latest_fusion(inside.path()).unwrap().pattern, "single");
        assert!(latest_fusion(&inside.path().join("missing")).is_none());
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

    #[test]
    fn test_late_events_do_not_revive_a_route_hidden_by_an_unsupported_decision() {
        let dir = session_dir(&[
            resolved("old", "single"),
            resolved("new", "unknown"),
            completed("old", "single"),
            fusion_usage("old", "single"),
        ]);
        assert!(latest_fusion(dir.path()).is_none());
    }

    #[test]
    fn test_late_events_do_not_revive_a_route_cleared_by_a_reset() {
        let dir = session_dir(&[
            resolved("old", "single"),
            MODEL_CHANGE.to_string(),
            completed("old", "single"),
        ]);
        assert!(latest_fusion(dir.path()).is_none());
    }

    #[test]
    fn test_late_events_do_not_revive_a_replaced_route() {
        let dir = session_dir(&[
            resolved("old", "single"),
            resolved("new", "cascade"),
            completed("old", "single"),
        ]);
        let routing = latest_fusion(dir.path()).unwrap();
        assert_eq!(routing.pattern, "cascade");
        assert_eq!(routing.final_model, None);
    }

    #[test]
    fn test_a_new_fusion_id_replaces_the_route_when_its_decision_line_is_missing() {
        let usage = session_dir(&[resolved("old", "single"), fusion_usage("new", "cascade")]);
        let routing = latest_fusion(usage.path()).unwrap();
        assert_eq!(routing.pattern, "cascade");
        assert_eq!(
            routing.observed,
            vec![("primary".to_string(), "m-new".to_string())]
        );

        let done = session_dir(&[resolved("old", "single"), completed("new", "critique")]);
        let routing = latest_fusion(done.path()).unwrap();
        assert_eq!(routing.pattern, "critique");
        assert_eq!(routing.final_model.as_deref(), Some("m-new"));
    }

    /// A main-agent Usage Record line with every field a Step is read from,
    /// which ended at `time` (`HH:MM:SS` on the test day).
    fn step_line(time: &str) -> String {
        format!(
            r#"{{"type":"session.usage_record","data":{{"usage":{{"model":"claude-sonnet-5.5","inputTokens":120000,"cacheReadTokens":100000,"cacheWriteTokens":20000,"duration":5000,"toolTokenCount":12829,"availableToolCount":69,"copilotUsage":{{"tokenDetails":[{{"tokenType":"input","tokenCount":20000,"costPerBatch":200000000000,"batchSize":1000000}}]}}}}}},"id":"a1","parentId":"a0","timestamp":"2026-10-18T{time}.000Z"}}"#
        )
    }

    /// A successful compaction line that ended at `time`.
    fn compaction_line(time: &str) -> String {
        format!(
            r#"{{"type":"session.compaction_complete","data":{{"success":true,"preCompactionTokens":164036,"postCompactionTokens":50983}},"timestamp":"2026-10-18T{time}.000Z"}}"#
        )
    }

    /// Unix milliseconds of `time` (`HH:MM:SS` on the test day).
    fn at(time: &str) -> u64 {
        utc::timestamp_ms(&format!("2026-10-18T{time}.000Z")).unwrap()
    }

    /// The test day's 10:10:00, the `now` of the examples, in Unix seconds.
    fn now() -> u64 {
        at("10:10:00") / 1_000
    }

    /// The Step on a record line that ended at `time`.
    fn step(time: &str) -> MainEvent {
        MainEvent::Step(main_step(step_line(time).as_bytes()).unwrap())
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
    fn test_a_compaction_with_no_step_before_it_is_remembered_on_its_own() {
        let mut recent = RecentEvents::default();
        recent.push(compaction("10:00:30"), now(), 90);

        assert_eq!(recent.events, []);
        assert_eq!(recent.previous, None);
        assert!(recent.compacted_since_previous);
    }
}
