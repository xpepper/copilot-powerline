//! Which recent event the `flash` segment shows: a Step that sent a large
//! number of tokens not read from the Prompt Cache, with its likely cause, or
//! a compaction.

use crate::events::{Compaction, MainEvent, RecentEvents, Step};
use crate::units::NanoAiu;

/// When a Step counts, and how long an event stays on screen.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    pub min_tokens: u64,
    pub visible_seconds: u64,
}

/// What to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flash {
    Miss(Miss),
    Compaction { before: u64, after: u64 },
}

/// A Step that sent at least `Rule::min_tokens` tokens not read from the
/// Prompt Cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Miss {
    pub tokens: u64,
    /// Whether the Step wrote any tokens to the cache. Some models never do.
    pub written: bool,
    pub nano_aiu: Option<NanoAiu>,
    pub cause: Option<Cause>,
}

/// The likely cause of a miss, from what changed since the previous Step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Compaction,
    ModelSwitch,
    /// The Step started after the cache had expired, this long after the
    /// previous Step ended.
    Idle {
        seconds: u64,
    },
    ToolsChanged,
}

/// The event to show from `recent`, which holds the main events of the
/// visible window with the Step before them. A miss beats a compaction, the
/// most expensive miss beats the others, and otherwise the latest wins. A
/// Step with no Step before it counts only after a compaction, which is a
/// cause on its own.
pub fn current(recent: &RecentEvents, now: u64, rule: Rule) -> Option<Flash> {
    let mut previous: Option<&Step> = recent.previous.as_ref();
    let mut compacted_since_previous = recent.compacted_since_previous;
    let mut miss: Option<Miss> = None;
    let mut compaction: Option<&Compaction> = None;

    for event in &recent.events {
        match event {
            MainEvent::Compaction(done) => {
                compacted_since_previous = true;
                if event.ended_within(now, rule.visible_seconds) {
                    compaction = Some(done);
                }
            }
            MainEvent::Step(step) => {
                if event.ended_within(now, rule.visible_seconds)
                    && let Some(found) =
                        miss_of(step, previous, compacted_since_previous, rule.min_tokens)
                    && miss.as_ref().is_none_or(|kept| rank(&found) >= rank(kept))
                {
                    miss = Some(found);
                }
                previous = Some(step);
                compacted_since_previous = false;
            }
        }
    }

    miss.map(Flash::Miss).or_else(|| {
        compaction.map(|done| Flash::Compaction {
            before: done.tokens_before,
            after: done.tokens_after,
        })
    })
}

/// How misses compare: by price, then by size.
fn rank(miss: &Miss) -> (NanoAiu, u64) {
    (miss.nano_aiu.unwrap_or_default(), miss.tokens)
}

fn miss_of(step: &Step, previous: Option<&Step>, compacted: bool, min_tokens: u64) -> Option<Miss> {
    let tokens = step.input_tokens.saturating_sub(step.cache_read_tokens);
    // Never a zero-token miss, even with a floor of 0.
    if tokens == 0 || tokens < min_tokens {
        return None;
    }
    let cause = if compacted {
        Some(Cause::Compaction)
    } else {
        cause_of(step, previous?)
    };
    Some(Miss {
        tokens,
        written: step.cache_write_tokens > 0,
        nano_aiu: step.uncached_nano_aiu,
        cause,
    })
}

/// The first cause that applies when nothing was compacted, in order of how
/// surely it empties the cache.
fn cause_of(step: &Step, previous: &Step) -> Option<Cause> {
    let started_ms = step.ended_ms.saturating_sub(step.duration_ms);
    let expired = previous
        .cache_expires_ms
        .is_some_and(|expires| started_ms > expires);
    if step.model != previous.model {
        Some(Cause::ModelSwitch)
    } else if expired {
        Some(Cause::Idle {
            seconds: started_ms.saturating_sub(previous.ended_ms) / 1_000,
        })
    } else if (step.tool_tokens, step.available_tools)
        != (previous.tool_tokens, previous.available_tools)
    {
        Some(Cause::ToolsChanged)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_event_stays_for_the_visible_window() {
        let miss = |ago| vec![MainEvent::Step(step(ago, 30_000, 1))];
        assert_eq!(miss_tokens(miss(90)), Some(30_000));
        assert_eq!(miss_tokens(miss(91)), None);
        assert!(shown(vec![compaction(90, 160_000)]).is_some());
        assert_eq!(shown(vec![compaction(91, 160_000)]), None);
    }

    #[test]
    fn test_the_most_expensive_miss_wins() {
        let events = vec![
            MainEvent::Step(step(40, 90_000, 400)),
            MainEvent::Step(step(10, 30_000, 100)),
        ];
        assert_eq!(miss_tokens(events), Some(90_000));
        let events = vec![
            MainEvent::Step(step(40, 30_000, 100)),
            MainEvent::Step(step(10, 90_000, 400)),
        ];
        assert_eq!(miss_tokens(events), Some(90_000));
    }

    #[test]
    fn test_an_expired_miss_does_not_outrank_a_recent_one() {
        let events = vec![
            MainEvent::Step(step(200, 90_000, 400)),
            MainEvent::Step(step(10, 30_000, 100)),
        ];
        assert_eq!(miss_tokens(events), Some(30_000));
    }

    #[test]
    fn test_without_prices_the_larger_miss_wins() {
        let unpriced = |ago, tokens| {
            MainEvent::Step(Step {
                uncached_nano_aiu: None,
                ..step(ago, tokens, 0)
            })
        };
        let events = vec![unpriced(40, 90_000), unpriced(10, 30_000)];
        assert_eq!(miss_tokens(events), Some(90_000));
    }

    #[test]
    fn test_a_miss_beats_a_later_compaction() {
        let events = vec![
            MainEvent::Step(step(40, 30_000, 100)),
            compaction(10, 160_000),
        ];
        assert_eq!(miss_tokens(events), Some(30_000));
    }

    #[test]
    fn test_the_latest_compaction_wins() {
        let events = vec![compaction(40, 160_000), compaction(10, 170_000)];
        assert_eq!(
            shown(events),
            Some(Flash::Compaction {
                before: 170_000,
                after: 50_000
            })
        );
    }

    #[test]
    fn test_a_zero_floor_never_shows_a_zero_token_miss() {
        let events = vec![
            MainEvent::Step(step(40, 0, 0)),
            MainEvent::Step(step(10, 0, 0)),
        ];
        let rule = Rule {
            min_tokens: 0,
            ..RULE
        };
        assert_eq!(current(&kept(events), NOW, rule), None);
    }

    #[test]
    fn test_a_step_with_no_step_before_it_counts_only_after_a_compaction() {
        let mut recent = RecentEvents {
            events: vec![MainEvent::Step(step(10, 30_000, 100))],
            ..Default::default()
        };
        assert_eq!(current(&recent, NOW, RULE), None);

        recent.compacted_since_previous = true;
        assert!(matches!(
            current(&recent, NOW, RULE),
            Some(Flash::Miss(Miss {
                cause: Some(Cause::Compaction),
                ..
            }))
        ));
    }

    #[test]
    fn test_a_compaction_explains_only_the_next_step() {
        let events = vec![
            compaction(60, 160_000),
            MainEvent::Step(step(40, 0, 0)),
            MainEvent::Step(step(10, 30_000, 100)),
        ];
        assert_eq!(shown_miss(events).and_then(|miss| miss.cause), None);
    }

    #[test]
    fn test_idle_means_the_step_started_after_the_expiry() {
        let previous = Step {
            cache_expires_ms: Some((NOW - 100) * 1_000),
            ..step(400, 0, 0)
        };
        // Ends 10 s ago after 90 s: started exactly at the expiry.
        let in_time = Step {
            duration_ms: 90_000,
            ..step(10, 30_000, 1)
        };
        assert_eq!(cause(previous.clone(), in_time), None);
        let late = Step {
            duration_ms: 89_000,
            ..step(10, 30_000, 1)
        };
        assert_eq!(cause(previous, late), Some(Cause::Idle { seconds: 301 }));
    }

    #[test]
    fn test_causes_in_order() {
        let previous = Step {
            cache_expires_ms: Some((NOW - 300) * 1_000),
            ..step(400, 0, 0)
        };
        let everything = Step {
            model: "gpt-6.2-sol".to_string(),
            tool_tokens: 18_000,
            ..step(10, 30_000, 1)
        };
        assert_eq!(
            cause(previous.clone(), everything.clone()),
            Some(Cause::ModelSwitch)
        );
        let same_model = Step {
            model: previous.model.clone(),
            ..everything
        };
        assert!(matches!(
            cause(previous, same_model),
            Some(Cause::Idle { .. })
        ));
    }

    #[test]
    fn test_a_changed_tool_count_alone_is_a_tool_change() {
        let more_tools = Step {
            available_tools: Some(70),
            ..step(10, 30_000, 1)
        };
        assert_eq!(cause(step(40, 0, 0), more_tools), Some(Cause::ToolsChanged));
    }

    // Helpers.

    const NOW: u64 = 1_000_000;
    const RULE: Rule = Rule {
        min_tokens: 20_000,
        visible_seconds: 90,
    };

    /// A warm Step that ended `ago` seconds before `NOW`, with `uncached`
    /// tokens costing `nano_aiu`.
    fn step(ago: u64, uncached: u64, nano_aiu: u64) -> Step {
        Step {
            ended_ms: (NOW - ago) * 1_000,
            duration_ms: 5_000,
            model: "claude-sonnet-5.5".to_string(),
            input_tokens: 100_000 + uncached,
            cache_read_tokens: 100_000,
            cache_write_tokens: uncached,
            cache_expires_ms: Some((NOW - ago + 300) * 1_000),
            tool_tokens: 12_000,
            available_tools: Some(69),
            uncached_nano_aiu: Some(NanoAiu::new(nano_aiu)),
        }
    }

    fn compaction(ago: u64, before: u64) -> MainEvent {
        MainEvent::Compaction(Compaction {
            ended_ms: (NOW - ago) * 1_000,
            tokens_before: before,
            tokens_after: 50_000,
        })
    }

    /// The kept events of the examples: a first Step long past as the one
    /// they are compared with, then `events`.
    fn kept(events: Vec<MainEvent>) -> RecentEvents {
        RecentEvents {
            previous: Some(step(10_000, 0, 0)),
            compacted_since_previous: false,
            events,
        }
    }

    /// The `current` event after a first Step that is long past.
    fn shown(events: Vec<MainEvent>) -> Option<Flash> {
        current(&kept(events), NOW, RULE)
    }

    fn shown_miss(events: Vec<MainEvent>) -> Option<Miss> {
        match shown(events)? {
            Flash::Miss(miss) => Some(miss),
            Flash::Compaction { .. } => None,
        }
    }

    fn miss_tokens(events: Vec<MainEvent>) -> Option<u64> {
        shown_miss(events).map(|miss| miss.tokens)
    }

    /// The cause of a miss on `next` after `previous`.
    fn cause(previous: Step, next: Step) -> Option<Cause> {
        let recent = RecentEvents {
            previous: Some(previous),
            events: vec![MainEvent::Step(next)],
            ..Default::default()
        };
        match current(&recent, NOW, RULE)? {
            Flash::Miss(miss) => miss.cause,
            Flash::Compaction { .. } => None,
        }
    }
}
