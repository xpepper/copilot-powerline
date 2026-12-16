use super::is_listed;
use crate::config::{IconSet, PrConfig};
use crate::github::{PullRequestInfo, PullRequestState, ReviewState};
use crate::icons::pr_icon;
use crate::theme::Palette;

/// The name that lists this segment in `segments` and `compact_segments`.
pub const NAME: &str = "pr";

/// Whether the segment will render, so callers can skip the PR lookup (a
/// disk cache read and a possible background `gh` refresh) when nothing
/// would show it.
pub fn is_visible(segments: &[String], config: &PrConfig) -> bool {
    config.enabled && is_listed(segments, NAME)
}

/// Returns true if `url` is safe to splice into a raw terminal escape
/// sequence: a `https://github.com` URL containing no control characters.
///
/// The URL comes from an on-disk cache (see `github::PrCacheEntry`) that a
/// local writer could tamper with, so it must never be trusted verbatim when
/// building an OSC 8 hyperlink.
fn is_safe_github_url(url: &str) -> bool {
    if url.contains(|c: char| c.is_control()) {
        return false;
    }

    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };

    rest == "github.com"
        || rest.starts_with("github.com/")
        || rest == "www.github.com"
        || rest.starts_with("www.github.com/")
}

pub fn render_pr_segment(
    pr_info: Option<&PullRequestInfo>,
    config: &PrConfig,
    icon_set: IconSet,
    palette: &Palette,
) -> Option<String> {
    if !config.enabled {
        return None;
    }

    let pr = pr_info?;

    let icon = pr_icon(icon_set, config.prefix.as_deref());
    let icon_part = if icon.is_empty() {
        String::new()
    } else {
        format!("{}{}{} ", palette.label, icon, palette.reset)
    };

    let pr_text = format!("#{}", pr.number);
    // The Pull Request State or the Review State tints the number; with
    // neither to show it keeps the segment's own colour.
    let number_colour = state_label(pr, palette).map_or(palette.pr, |(_, colour)| colour);

    let formatted_pr = if palette.reset.is_empty() {
        // Plain theme without escape codes.
        pr_text
    } else if config.hyperlinks && is_safe_github_url(&pr.url) {
        // OSC 8 terminal hyperlink with underline:
        // underline + color + OSC8-open + text + OSC8-close + reset
        format!(
            "\x1b[4m{}\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\{}",
            number_colour, pr.url, pr_text, palette.reset
        )
    } else {
        format!("{}{}{}", number_colour, pr_text, palette.reset)
    };

    let mut rendered = format!("{}{}", icon_part, formatted_pr);
    for (text, color) in detail_parts(pr, config, palette) {
        rendered.push_str(&format!(" · {}{}{}", color, text, palette.reset));
    }
    Some(rendered)
}

/// The word and colour for a merged or closed Pull Request State, or else for
/// the Review State, if there is one. A cache file written before the Pull
/// Request State was stored can still hold a Review State, which then shows.
fn state_label(pr: &PullRequestInfo, palette: &Palette) -> Option<(&'static str, &'static str)> {
    match pr.state {
        Some(PullRequestState::Merged) => return Some(("merged", palette.pr_merged)),
        Some(PullRequestState::Closed) => return Some(("closed", palette.pr_closed)),
        Some(PullRequestState::Open) | None => {}
    }
    pr.review_state.map(|state| match state {
        ReviewState::Draft => ("draft", palette.pr_draft),
        ReviewState::Approved => ("approved", palette.pr_approved),
        ReviewState::ChangesRequested => ("changes requested", palette.pr_changes_requested),
    })
}

/// The word from `state_label` and the Unresolved Threads, shown after the
/// number. The word shows when asked for, and when the number's tint cannot
/// tell the state: the palette has no colours, or the PR is closed (the same
/// grey as a draft).
fn detail_parts(
    pr: &PullRequestInfo,
    config: &PrConfig,
    palette: &Palette,
) -> Vec<(String, &'static str)> {
    let mut parts = Vec::new();
    let spell_out = config.show_review_state
        || palette.reset.is_empty()
        || pr.state == Some(PullRequestState::Closed);
    if let Some((word, colour)) = state_label(pr, palette).filter(|_| spell_out) {
        parts.push((word.to_string(), colour));
    }
    if let Some(threads) = pr
        .unresolved_threads
        .filter(|t| config.show_unresolved && (t.count > 0 || t.more))
    {
        // Only the first page of threads is counted, so with more pages the
        // count is a lower bound, and none on the first page says nothing.
        let count = match (threads.count, threads.more) {
            (0, _) => "?".to_string(),
            (count, true) => format!("{count}+"),
            (count, false) => count.to_string(),
        };
        parts.push((format!("{count} unresolved"), palette.tokens_alert));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::UnresolvedThreads;
    use crate::segments::names;

    #[test]
    fn test_render_pr_none() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        assert!(render_pr_segment(None, &cfg, IconSet::Plain, &p).is_none());
    }

    #[test]
    fn test_render_pr_disabled() {
        let cfg = PrConfig {
            enabled: false,
            ..Default::default()
        };
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, None);
        assert!(render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).is_none());
    }

    #[test]
    fn test_render_pr_plain_theme() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, None);
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();
        assert_eq!(rendered, "PR #50");
    }

    #[test]
    fn test_render_pr_nerd_icon() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, None);
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Nerd, &p).unwrap();
        assert_eq!(rendered, " #50");
    }

    #[test]
    fn test_render_pr_emoji_icon() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, None);
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Emoji, &p).unwrap();
        assert_eq!(rendered, "🔀 #50");
    }

    #[test]
    fn test_render_pr_hyperlink_and_colors() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("colorblind");
        let pr = reviewed_pr(None, None);
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        // Must contain OSC 8 hyperlink sequence.
        assert!(rendered.contains(
            "\x1b]8;;https://github.com/xpepper/copilot-powerline/pull/50\x1b\\#50\x1b]8;;\x1b\\"
        ));
        // Must contain underline.
        assert!(rendered.contains("\x1b[4m"));
        // Must contain PR text.
        assert!(rendered.contains("PR"));
    }

    #[test]
    fn test_render_pr_hyperlinks_www_github_urls() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("colorblind");

        for url in [
            "https://www.github.com",
            "https://www.github.com/xpepper/copilot-powerline/pull/50",
        ] {
            let pr = PullRequestInfo {
                url: url.to_string(),
                ..reviewed_pr(None, None)
            };
            let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

            assert!(
                rendered.contains(&format!("\x1b]8;;{url}\x1b\\")),
                "{rendered:?}"
            );
        }
    }

    #[test]
    fn test_render_pr_rejects_malicious_url() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("colorblind");
        let pr = PullRequestInfo {
            number: 50,
            url: "https://github.com/org/repo/pull/50\x1b]52;c;ZXZpbA==\x07".to_string(),
            state: None,
            review_state: None,
            unresolved_threads: None,
        };
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        // Must not carry the injected escape sequence through to stdout.
        assert!(!rendered.contains("\x1b]52"));
        // Falls back to non-hyperlinked text.
        assert!(!rendered.contains("\x1b]8;;"));
        assert!(rendered.contains("#50"));
    }

    #[test]
    fn test_render_pr_rejects_non_github_url() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("colorblind");
        let pr = PullRequestInfo {
            url: "https://evil.example.com/pull/50".to_string(),
            ..reviewed_pr(None, None)
        };
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert!(!rendered.contains("\x1b]8;;"));
        assert!(rendered.contains("#50"));
    }

    #[test]
    fn test_render_pr_no_hyperlinks() {
        let cfg = PrConfig {
            hyperlinks: false,
            ..Default::default()
        };
        let p = Palette::for_theme("colorblind");
        let pr = reviewed_pr(None, None);
        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        // Must NOT contain OSC 8 sequence.
        assert!(!rendered.contains("\x1b]8;;"));
        assert!(rendered.contains("#50"));
    }

    #[test]
    fn test_render_pr_colours_the_number_by_review_state_and_adds_no_words_by_default() {
        let cfg = colour_only();
        let p = Palette::for_theme("github");
        let cases = [
            (ReviewState::Approved, p.pr_approved),
            (ReviewState::ChangesRequested, p.pr_changes_requested),
            (ReviewState::Draft, p.pr_draft),
        ];

        for (state, colour) in cases {
            let pr = reviewed_pr(Some(state), None);
            let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

            assert_number_only(&rendered, colour, &p);
        }
    }

    #[test]
    fn test_render_pr_keeps_the_segment_colour_without_a_review_state() {
        let p = Palette::for_theme("github");
        let pr = reviewed_pr(None, None);

        let rendered = render_pr_segment(Some(&pr), &colour_only(), IconSet::Plain, &p).unwrap();

        assert_number_only(&rendered, p.pr, &p);
    }

    #[test]
    fn test_render_pr_colour_theme_shows_no_review_words_unless_asked() {
        let p = Palette::for_theme("colorblind");
        let pr = reviewed_pr(Some(ReviewState::Approved), None);

        let quiet = render_pr_segment(Some(&pr), &colour_only(), IconSet::Plain, &p).unwrap();
        assert!(!quiet.contains("approved"));

        let worded = render_pr_segment(Some(&pr), &colour_and_word(), IconSet::Plain, &p).unwrap();
        assert_number_and_word(&worded, "approved", p.pr_approved, &p);
    }

    #[test]
    fn test_render_pr_plain_theme_spells_the_review_state_as_the_only_signal() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        let render = |state| {
            let pr = reviewed_pr(Some(state), None);
            render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap()
        };

        assert_eq!(render(ReviewState::Approved), "PR #50 · approved");
        assert_eq!(render(ReviewState::Draft), "PR #50 · draft");
        assert_eq!(
            render(ReviewState::ChangesRequested),
            "PR #50 · changes requested"
        );
    }

    #[test]
    fn test_render_pr_merged_is_told_by_its_colour_and_spelled_out_when_asked() {
        let p = Palette::for_theme("nord");
        let pr = pr_in_state(PullRequestState::Merged);

        let quiet = render_pr_segment(Some(&pr), &colour_only(), IconSet::Plain, &p).unwrap();
        assert_number_only(&quiet, p.pr_merged, &p);

        let worded = render_pr_segment(Some(&pr), &colour_and_word(), IconSet::Plain, &p).unwrap();
        assert_number_and_word(&worded, "merged", p.pr_merged, &p);
    }

    #[test]
    fn test_render_pr_closed_is_always_spelled_out() {
        let p = Palette::for_theme("nord");
        let pr = pr_in_state(PullRequestState::Closed);

        let rendered = render_pr_segment(Some(&pr), &colour_only(), IconSet::Plain, &p).unwrap();

        assert_number_and_word(&rendered, "closed", p.pr_closed, &p);
    }

    #[test]
    fn test_render_pr_unknown_state_shows_a_cached_review_state_or_else_the_segment_colour() {
        let p = Palette::for_theme("nord");
        let render = |review_state| {
            let pr = PullRequestInfo {
                state: None,
                ..reviewed_pr(review_state, None)
            };
            render_pr_segment(Some(&pr), &colour_only(), IconSet::Plain, &p).unwrap()
        };

        let approved = render(Some(ReviewState::Approved));
        assert_number_only(&approved, p.pr_approved, &p);
        let none = render(None);
        assert_number_only(&none, p.pr, &p);
    }

    #[test]
    fn test_render_pr_plain_theme_spells_out_merged_and_closed() {
        let cfg = PrConfig::default();
        let p = Palette::for_theme("plain");
        let render =
            |state| render_pr_segment(Some(&pr_in_state(state)), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(render(PullRequestState::Merged), "PR #50 · merged");
        assert_eq!(render(PullRequestState::Closed), "PR #50 · closed");
    }

    #[test]
    fn test_render_pr_review_state_and_unresolved_threads() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(Some(ReviewState::ChangesRequested), Some((3, false)));

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(rendered, "PR #50 · changes requested · 3 unresolved");
    }

    #[test]
    fn test_render_pr_review_words_take_the_colour_of_their_state() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("colorblind");

        let changes = reviewed_pr(Some(ReviewState::ChangesRequested), Some((3, false)));
        let rendered = render_pr_segment(Some(&changes), &cfg, IconSet::Plain, &p).unwrap();
        assert!(rendered.contains(&format!(
            " · {}changes requested{}",
            p.pr_changes_requested, p.reset
        )));
        assert!(rendered.contains(&format!(" · {}3 unresolved{}", p.tokens_alert, p.reset)));

        let draft = reviewed_pr(Some(ReviewState::Draft), None);
        let rendered = render_pr_segment(Some(&draft), &cfg, IconSet::Plain, &p).unwrap();
        assert!(rendered.contains(&format!(" · {}draft{}", p.pr_draft, p.reset)));

        let approved = reviewed_pr(Some(ReviewState::Approved), None);
        let rendered = render_pr_segment(Some(&approved), &cfg, IconSet::Plain, &p).unwrap();
        assert!(rendered.contains(&format!(" · {}approved{}", p.pr_approved, p.reset)));
    }

    #[test]
    fn test_render_pr_hyperlink_stays_on_the_number() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("colorblind");
        let pr = reviewed_pr(Some(ReviewState::Approved), Some((1, false)));

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert!(rendered.contains("\x1b\\#50\x1b]8;;\x1b\\"));
        assert_eq!(rendered.matches("\x1b]8;;").count(), 2);
    }

    #[test]
    fn test_render_pr_unresolved_count_past_the_first_page_is_a_lower_bound() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, Some((3, true)));

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(rendered, "PR #50 · 3+ unresolved");
    }

    #[test]
    fn test_render_pr_unknown_count_when_only_later_pages_could_hold_unresolved_threads() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, Some((0, true)));

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(rendered, "PR #50 · ? unresolved");
    }

    #[test]
    fn test_render_pr_nothing_extra_without_reviews_or_open_threads() {
        let cfg = reviews_shown();
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(None, Some((0, false)));

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(rendered, "PR #50");
    }

    #[test]
    fn test_render_pr_switch_hides_unresolved_threads() {
        let p = Palette::for_theme("plain");
        let pr = reviewed_pr(Some(ReviewState::ChangesRequested), Some((3, false)));
        let cfg = PrConfig {
            show_unresolved: false,
            ..reviews_shown()
        };

        let rendered = render_pr_segment(Some(&pr), &cfg, IconSet::Plain, &p).unwrap();

        assert_eq!(rendered, "PR #50 · changes requested");
    }

    #[test]
    fn test_visible_when_listed_and_enabled() {
        let cfg = PrConfig::default();
        assert!(is_visible(&names(&["tokens", "pr"]), &cfg));
    }

    #[test]
    fn test_hidden_when_not_listed() {
        let cfg = PrConfig::default();
        assert!(!is_visible(&names(&["tokens"]), &cfg));
    }

    #[test]
    fn test_hidden_when_disabled() {
        let cfg = PrConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(!is_visible(&names(&["pr"]), &cfg));
    }

    // Helpers.

    fn reviewed_pr(
        review_state: Option<ReviewState>,
        unresolved: Option<(u32, bool)>,
    ) -> PullRequestInfo {
        PullRequestInfo {
            number: 50,
            url: "https://github.com/xpepper/copilot-powerline/pull/50".to_string(),
            state: Some(PullRequestState::Open),
            review_state,
            unresolved_threads: unresolved.map(|(count, more)| UnresolvedThreads { count, more }),
        }
    }

    fn pr_in_state(state: PullRequestState) -> PullRequestInfo {
        PullRequestInfo {
            state: Some(state),
            ..reviewed_pr(None, None)
        }
    }

    /// A config with both review switches on, as they are off by default.
    fn reviews_shown() -> PrConfig {
        PrConfig {
            show_review_state: true,
            show_unresolved: true,
            ..Default::default()
        }
    }

    /// A config without hyperlinks, so the number is `{colour}#50{reset}`.
    fn colour_only() -> PrConfig {
        PrConfig {
            hyperlinks: false,
            ..Default::default()
        }
    }

    /// Like `colour_only`, with the state spelled out after the number.
    fn colour_and_word() -> PrConfig {
        PrConfig {
            show_review_state: true,
            ..colour_only()
        }
    }

    fn assert_number_only(rendered: &str, colour: &str, palette: &Palette) {
        assert!(
            rendered.ends_with(&format!("{colour}#50{}", palette.reset)),
            "{rendered:?}"
        );
    }

    fn assert_number_and_word(rendered: &str, word: &str, colour: &str, palette: &Palette) {
        let r = palette.reset;
        assert!(
            rendered.ends_with(&format!("{colour}#50{r} · {colour}{word}{r}")),
            "{rendered:?}"
        );
    }
}
