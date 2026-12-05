use super::is_listed;
use crate::config::{CacheExpiryConfig, IconSet};
use crate::icons::cache_expiry_icon;
use crate::input::ContextWindow;
use crate::segments::tokens::format_tokens;
use crate::theme::Palette;

/// The name that lists this segment in `segments` and `compact_segments`.
pub const NAME: &str = "cache_expiry";

/// Whether the segment will render, so callers can skip the idle-time
/// snapshot (a state file read and write) and the Event Log read when nothing
/// would show it.
pub fn is_visible(segments: &[String], config: &CacheExpiryConfig) -> bool {
    config.enabled && is_listed(segments, NAME)
}

/// Renders the long-break reminder: how long the session has been idle and
/// that the prompt cache is cold. It shows once `cache_expires_ms`, when the
/// cache of the latest main-agent Step expires as Copilot reported it (Unix
/// milliseconds), is not after `now` (Unix seconds). Without a reported
/// expiry it stays quiet. `idle_seconds` is the time since the session's last
/// step (see `idle`), `None` when unknown.
pub fn render_cache_expiry_segment(
    ctx: &ContextWindow,
    idle_seconds: Option<u64>,
    cache_expires_ms: Option<u64>,
    now: u64,
    config: &CacheExpiryConfig,
    icon_set: IconSet,
    palette: &Palette,
) -> Option<String> {
    let idle = idle_seconds?;
    let expired = cache_expires_ms? <= now.saturating_mul(1_000);
    if !config.enabled || !expired {
        return None;
    }

    let context_tokens = ctx.current_context_tokens.unwrap_or(0);
    if context_tokens < config.min_tokens {
        return None;
    }

    let icon = cache_expiry_icon(icon_set, config.prefix.as_deref());
    let r = palette.reset;
    let context = if config.show_tokens {
        format!(" · {} context", format_tokens(Some(context_tokens)))
    } else {
        String::new()
    };

    Some(format!(
        "{}{}{} {}{}{}{} · cache cold{}{}",
        palette.label,
        icon,
        r,
        palette.tokens_alert,
        format_idle(idle),
        r,
        palette.dim,
        context,
        r
    ))
}

/// Idle time as `45s`, `54m`, `1h` or `1h 12m`.
pub(super) fn format_idle(seconds: u64) -> String {
    let (hours, minutes) = (seconds / 3_600, seconds % 3_600 / 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::names;

    #[test]
    fn test_reminds_once_the_reported_cache_expired() {
        let cfg = CacheExpiryConfig::default();
        assert_eq!(
            render(&ctx_with(92_000), Some(360), EXPIRED, &cfg).as_deref(),
            Some("Idle: 6m · cache cold")
        );
    }

    #[test]
    fn test_cold_from_the_moment_of_expiry() {
        let cfg = CacheExpiryConfig::default();
        let at_now = Some(NOW * 1_000);
        let a_moment_later = Some(NOW * 1_000 + 1);
        assert!(render(&ctx_with(92_000), Some(300), at_now, &cfg).is_some());
        assert_eq!(
            render(&ctx_with(92_000), Some(300), a_moment_later, &cfg),
            None
        );
    }

    #[test]
    fn test_quiet_while_the_cache_is_warm_however_long_the_idle() {
        let cfg = CacheExpiryConfig::default();
        assert_eq!(render(&ctx_with(92_000), Some(2_100), WARM, &cfg), None);
    }

    #[test]
    fn test_quiet_when_no_expiry_is_reported() {
        let cfg = CacheExpiryConfig::default();
        assert_eq!(render(&ctx_with(92_000), Some(86_400), None, &cfg), None);
    }

    #[test]
    fn test_quiet_when_idle_time_is_unknown() {
        let cfg = CacheExpiryConfig::default();
        assert_eq!(render(&ctx_with(92_000), None, EXPIRED, &cfg), None);
    }

    #[test]
    fn test_quiet_below_the_token_floor() {
        let cfg = CacheExpiryConfig::default();
        assert_eq!(render(&ctx_with(49_999), Some(3_600), EXPIRED, &cfg), None);
        assert!(render(&ctx_with(50_000), Some(3_600), EXPIRED, &cfg).is_some());
    }

    #[test]
    fn test_quiet_when_disabled() {
        let cfg = CacheExpiryConfig {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(render(&ctx_with(92_000), Some(3_600), EXPIRED, &cfg), None);
    }

    #[test]
    fn test_idle_seconds_setting_is_ignored() {
        let cfg = CacheExpiryConfig {
            idle_seconds: 3_600,
            min_tokens: 10_000,
            ..Default::default()
        };
        assert!(render(&ctx_with(20_000), Some(600), EXPIRED, &cfg).is_some());
        let cfg = CacheExpiryConfig {
            idle_seconds: 60,
            ..cfg
        };
        assert_eq!(render(&ctx_with(20_000), Some(600), WARM, &cfg), None);
    }

    #[test]
    fn test_idle_time_reads_in_minutes_then_hours() {
        assert_eq!(format_idle(45), "45s");
        assert_eq!(format_idle(1_800), "30m");
        assert_eq!(format_idle(3_299), "54m");
        assert_eq!(format_idle(3_600), "1h");
        assert_eq!(format_idle(4_320), "1h 12m");
        assert_eq!(format_idle(93_600), "26h");
    }

    #[test]
    fn test_context_size_is_opt_in() {
        let cfg = CacheExpiryConfig {
            show_tokens: true,
            ..Default::default()
        };
        assert_eq!(
            render(&ctx_with(92_000), Some(3_299), EXPIRED, &cfg).as_deref(),
            Some("Idle: 54m · cache cold · 92k context")
        );
    }

    #[test]
    fn test_emoji_icon_and_theme_colors() {
        let p = Palette::for_theme("github");
        let rendered = render_cache_expiry_segment(
            &ctx_with(92_000),
            Some(3_299),
            EXPIRED,
            NOW,
            &CacheExpiryConfig::default(),
            IconSet::Emoji,
            &p,
        )
        .unwrap();
        assert!(rendered.contains("⏳"));
        assert!(rendered.contains(&format!("{}54m{}", p.tokens_alert, p.reset)));
        assert!(rendered.contains(&format!("{} · cache cold{}", p.dim, p.reset)));
        assert!(!rendered.contains("context"));
    }

    #[test]
    fn test_visible_when_listed_and_enabled() {
        let cfg = CacheExpiryConfig::default();
        assert!(is_visible(&names(&["tokens", "cache_expiry"]), &cfg));
    }

    #[test]
    fn test_hidden_when_not_listed() {
        let cfg = CacheExpiryConfig::default();
        assert!(!is_visible(&names(&["tokens"]), &cfg));
    }

    #[test]
    fn test_hidden_when_disabled() {
        let cfg = CacheExpiryConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(!is_visible(&names(&["cache_expiry"]), &cfg));
    }

    // Helpers.

    fn ctx_with(tokens: u64) -> ContextWindow {
        ContextWindow {
            current_context_tokens: Some(tokens),
            ..Default::default()
        }
    }

    /// "Now" in the examples: 10:30:00 on some day, in Unix seconds.
    const NOW: u64 = 1_800_000_000;
    /// A cache that expired a second before `NOW`, in Unix milliseconds.
    const EXPIRED: Option<u64> = Some((NOW - 1) * 1_000);
    /// A cache still warm for another 25 minutes (a Claude 1-hour write).
    const WARM: Option<u64> = Some((NOW + 1_500) * 1_000);

    fn render(
        ctx: &ContextWindow,
        idle: Option<u64>,
        expires_ms: Option<u64>,
        cfg: &CacheExpiryConfig,
    ) -> Option<String> {
        render_cache_expiry_segment(
            ctx,
            idle,
            expires_ms,
            NOW,
            cfg,
            IconSet::Plain,
            &Palette::for_theme("plain"),
        )
    }
}
