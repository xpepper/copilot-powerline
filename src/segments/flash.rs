use super::is_listed;
use crate::config::{FlashConfig, IconSet};
use crate::flash::{Cause, Flash, Miss};
use crate::icons::flash_icon;
use crate::segments::cache_expiry::format_idle;
use crate::segments::spend_format::{aic_to_usd, nano_to_aic};
use crate::segments::tokens::format_tokens;
use crate::theme::Palette;

/// The name that lists this segment in `segments` and `compact_segments`.
pub const NAME: &str = "flash";

/// Whether the segment can render, so callers can skip reading the event log
/// when nothing would show it.
pub fn is_visible(segments: &[String], config: &FlashConfig) -> bool {
    config.enabled && is_listed(segments, NAME)
}

/// Renders a recent large cache miss, e.g. `wrote 159k · $0.40 · idle 8m`, or
/// a compaction, e.g. `compacted 164k → 51k`. Hidden without either.
pub fn render_flash_segment(
    flash: Option<&Flash>,
    config: &FlashConfig,
    icon_set: IconSet,
    palette: &Palette,
) -> Option<String> {
    if !config.enabled {
        return None;
    }

    let r = palette.reset;
    let (color, event, details) = match flash? {
        Flash::Miss(miss) => (palette.trend_down, miss_text(miss), miss_details(miss)),
        Flash::Compaction { before, after } => (
            palette.tokens_normal,
            format!(
                "compacted {} → {}",
                format_tokens(Some(*before)),
                format_tokens(Some(*after))
            ),
            String::new(),
        ),
    };
    let details = if details.is_empty() {
        details
    } else {
        format!("{}{details}{r}", palette.dim)
    };
    let icon = flash_icon(icon_set, config.prefix.as_deref());

    Some(format!(
        "{}{icon}{r} {color}{event}{r}{details}",
        palette.label
    ))
}

fn miss_text(miss: &Miss) -> String {
    let verb = if miss.written { "wrote" } else { "re-read" };
    format!("{verb} {}", format_tokens(Some(miss.tokens)))
}

/// The price and the cause, each left out when unknown.
fn miss_details(miss: &Miss) -> String {
    let price = miss
        .nano_aiu
        .map(|nano| format!(" · {}", price_text(aic_to_usd(nano_to_aic(nano)))));
    let cause = miss.cause.map(|cause| match cause {
        Cause::Compaction => " · compaction".to_string(),
        Cause::ModelSwitch => " · model switch".to_string(),
        Cause::Idle { seconds } => format!(" · idle {}", format_idle(seconds)),
        Cause::ToolsChanged => " · tools changed".to_string(),
    });
    price.into_iter().chain(cause).collect()
}

/// A price in USD. One that is not free but would round to `$0.00` reads
/// `<$0.01`, so it does not look like a mistake.
fn price_text(usd: f64) -> String {
    let rounded = format!("${usd:.2}");
    if usd > 0.0 && rounded == "$0.00" {
        "<$0.01".to_string()
    } else {
        rounded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::names;

    const MISS: Miss = Miss {
        tokens: 32_000,
        written: true,
        nano_aiu: Some(8_000_000_000),
        cause: None,
    };

    fn render(flash: &Flash, config: &FlashConfig) -> Option<String> {
        render_flash_segment(
            Some(flash),
            config,
            IconSet::Plain,
            &Palette::for_theme("plain"),
        )
    }

    #[test]
    fn test_leaves_out_an_unknown_price() {
        let miss = Flash::Miss(Miss {
            nano_aiu: None,
            cause: Some(Cause::ModelSwitch),
            ..MISS
        });
        assert_eq!(
            render(&miss, &FlashConfig::default()).as_deref(),
            Some("Flash: wrote 32k · model switch")
        );
    }

    /// The text for a miss priced at `nano_aiu`.
    fn priced(nano_aiu: u64) -> Option<String> {
        let miss = Flash::Miss(Miss {
            nano_aiu: Some(nano_aiu),
            ..MISS
        });
        render(&miss, &FlashConfig::default())
    }

    #[test]
    fn test_a_price_that_would_round_to_zero_shows_as_below_a_cent() {
        // $0.0041, then just under and just over half a cent.
        for (nano_aiu, price) in [
            (408_240_000, "<$0.01"),
            (499_000_000, "<$0.01"),
            (501_000_000, "$0.01"),
        ] {
            assert_eq!(
                priced(nano_aiu),
                Some(format!("Flash: wrote 32k · {price}")),
                "{nano_aiu}"
            );
        }
    }

    #[test]
    fn test_a_free_step_costs_zero_not_below_a_cent() {
        assert_eq!(priced(0).as_deref(), Some("Flash: wrote 32k · $0.00"));
    }

    #[test]
    fn test_hidden_when_disabled_or_with_nothing_to_show() {
        let off = FlashConfig {
            enabled: false,
            ..Default::default()
        };
        assert_eq!(render(&Flash::Miss(MISS), &off), None);
        assert_eq!(
            render_flash_segment(
                None,
                &FlashConfig::default(),
                IconSet::Plain,
                &Palette::for_theme("plain")
            ),
            None
        );
    }

    #[test]
    fn test_visible_only_when_listed_and_enabled() {
        let on = FlashConfig::default();
        let off = FlashConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(is_visible(&names(&["flash"]), &on));
        assert!(!is_visible(&names(&["flash"]), &off));
        assert!(!is_visible(&names(&["tokens"]), &on));
    }
}
