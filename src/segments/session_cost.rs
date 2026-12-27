use super::is_listed;
use super::spend_format;
use crate::config::CostConfig;
use crate::theme::Palette;
use crate::units::{Aic, NanoAiu, aic_to_usd, nano_to_aic};

/// The name that lists this segment in `segments` and `compact_segments`.
pub const NAME: &str = "session_cost";

/// Whether the spend spike check needs to run: the segment is listed and
/// `spike_alert` is on. Like it always has, this ignores `enabled`.
pub fn needs_spike_check(segments: &[String], config: &CostConfig) -> bool {
    config.spike_alert && is_listed(segments, NAME)
}

pub fn render_session_cost_segment(
    total_nano_aiu: NanoAiu,
    spike: bool,
    config: &CostConfig,
    icon_set: crate::config::IconSet,
    palette: &Palette,
) -> Option<String> {
    if !config.enabled {
        return None;
    }

    let r = palette.reset;
    let d = palette.dim;
    let lbl = palette.label;

    let aic = nano_to_aic(total_nano_aiu);
    let usd = aic_to_usd(aic);
    let over_limit = spend_format::exceeds(usd, config.decimal_places, config.alert_above_usd);
    let limit_icon = if over_limit {
        config.alert_icon.as_str()
    } else {
        ""
    };
    let spike_icon = if spike {
        config.spike_icon.as_str()
    } else {
        ""
    };
    let color = if over_limit || spike {
        palette.tokens_alert
    } else {
        palette.spend
    };
    let cost_str = format!(
        "{}{}{}",
        color,
        spend_format::usd_to_text(usd, &config.currency_symbol, config.decimal_places),
        r
    );

    let icon = crate::icons::session_icon(icon_set, config.prefix.as_deref());
    let mut out = format!(
        "{}{}{} {}{}{}",
        lbl, icon, r, limit_icon, spike_icon, cost_str
    );

    if config.show_aic && aic >= Aic::new(0.1) {
        out.push_str(&format!(" ({}{:.1} AIC{})", d, aic, r));
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::IconSet;
    use crate::segments::names;
    use crate::units::{DecimalPlaces, Usd};

    #[test]
    fn test_zero_spend_no_aic() {
        let cfg = CostConfig::default(); // show_aic: false
        let p = Palette::for_theme("plain");

        let rendered =
            render_session_cost_segment(NanoAiu::new(0), false, &cfg, IconSet::Plain, &p).unwrap();
        assert_eq!(rendered, "Session: $0.00");
    }

    #[test]
    fn test_spend_with_emoji() {
        let cfg = CostConfig::default();
        let p = Palette::for_theme("plain");

        let rendered =
            render_session_cost_segment(NanoAiu::new(0), false, &cfg, IconSet::Emoji, &p).unwrap();
        assert_eq!(rendered, "💰 $0.00");
    }

    #[test]
    fn test_spend_with_show_aic_enabled() {
        let cfg = CostConfig {
            show_aic: true,
            ..Default::default()
        };
        let p = Palette::for_theme("plain");

        // 500 billion nano AIU = 500 AIC = $5.00
        let rendered = render_session_cost_segment(
            NanoAiu::new(500_000_000_000),
            false,
            &cfg,
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $5.00 (500.0 AIC)");
    }

    #[test]
    fn test_spend_with_show_aic_disabled() {
        let cfg = CostConfig {
            show_aic: false,
            ..Default::default()
        };
        let p = Palette::for_theme("plain");

        let rendered = render_session_cost_segment(
            NanoAiu::new(500_000_000_000),
            false,
            &cfg,
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $5.00");
    }

    #[test]
    fn test_spend_below_a_cent_reads_as_less_than_a_cent() {
        let p = Palette::for_theme("plain");

        // 400 million nano AIU = 0.4 AIC = $0.004, which shows as $0.00.
        let rendered = render_session_cost_segment(
            NanoAiu::new(400_000_000),
            false,
            &CostConfig::default(),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: <$0.01");

        let cfg = CostConfig {
            show_aic: true,
            ..Default::default()
        };
        let rendered =
            render_session_cost_segment(NanoAiu::new(400_000_000), false, &cfg, IconSet::Plain, &p)
                .unwrap();
        assert_eq!(rendered, "Session: <$0.01 (0.4 AIC)");
    }

    #[test]
    fn test_spend_below_the_smallest_step_follows_the_decimals_and_the_symbol() {
        let p = Palette::for_theme("plain");
        let config_with = |decimal_places: usize, currency_symbol: &str| CostConfig {
            decimal_places: DecimalPlaces::new(decimal_places),
            currency_symbol: currency_symbol.to_string(),
            ..Default::default()
        };
        // 40 million nano AIU = $0.0004; 40 billion = $0.40.
        for (nano_aiu, cfg, expected) in [
            (40_000_000, config_with(3, "$"), "Session: <$0.001"),
            (40_000_000_000, config_with(0, "$"), "Session: <$1"),
            (400_000_000, config_with(2, "€"), "Session: <€0.01"),
        ] {
            let rendered = render_session_cost_segment(
                NanoAiu::new(nano_aiu),
                false,
                &cfg,
                IconSet::Plain,
                &p,
            );
            assert_eq!(rendered.as_deref(), Some(expected), "{nano_aiu} nano AIU");
        }
    }

    #[test]
    fn test_spend_spike_is_flagged() {
        let cfg = CostConfig::default();
        let p = Palette::for_theme("plain");

        let rendered = render_session_cost_segment(
            NanoAiu::new(80_000_000_000),
            true,
            &cfg,
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: 📈 $0.80");
    }

    #[test]
    fn test_spend_spike_uses_alert_color() {
        let cfg = CostConfig::default();
        let p = Palette::for_theme("github");

        let rendered = render_session_cost_segment(
            NanoAiu::new(80_000_000_000),
            true,
            &cfg,
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert!(rendered.contains(&format!("{}$0.80{}", p.tokens_alert, p.reset)));
    }

    #[test]
    fn test_spend_under_limit_is_not_flagged() {
        let p = Palette::for_theme("plain");

        // 400 billion nano AIU = $4.00
        let rendered = render_session_cost_segment(
            NanoAiu::new(400_000_000_000),
            false,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $4.00");
    }

    #[test]
    fn test_spend_exactly_at_limit_is_not_flagged() {
        let p = Palette::for_theme("plain");

        let rendered = render_session_cost_segment(
            NanoAiu::new(500_000_000_000),
            false,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $5.00");
    }

    #[test]
    fn test_spend_at_limit_ignores_float_error() {
        let p = Palette::for_theme("plain");

        // 57 billion nano AIU computes to $0.5700000000000001 in f64.
        let rendered = render_session_cost_segment(
            NanoAiu::new(57_000_000_000),
            false,
            &with_limit(0.57),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $0.57");
    }

    #[test]
    fn test_spend_over_limit_only_once_the_shown_amount_is() {
        let p = Palette::for_theme("plain");

        // $5.004 is shown as $5.00: the icon must not contradict the number.
        let rendered = render_session_cost_segment(
            NanoAiu::new(500_400_000_000),
            false,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $5.00");
    }

    #[test]
    fn test_spend_over_limit_is_flagged() {
        let p = Palette::for_theme("plain");

        // 620 billion nano AIU = $6.20
        let rendered = render_session_cost_segment(
            NanoAiu::new(620_000_000_000),
            false,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: 💸 $6.20");
    }

    #[test]
    fn test_spend_over_limit_uses_alert_color() {
        let p = Palette::for_theme("github");

        let rendered = render_session_cost_segment(
            NanoAiu::new(620_000_000_000),
            false,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert!(rendered.contains(&format!("{}$6.20{}", p.tokens_alert, p.reset)));
    }

    #[test]
    fn test_spend_without_limit_is_never_flagged() {
        let cfg = CostConfig::default(); // alert_above_usd: None
        let p = Palette::for_theme("plain");

        let rendered = render_session_cost_segment(
            NanoAiu::new(620_000_000_000_000),
            false,
            &cfg,
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: $6200.00");
    }

    #[test]
    fn test_spike_over_limit_shows_both_icons() {
        let p = Palette::for_theme("plain");

        let rendered = render_session_cost_segment(
            NanoAiu::new(620_000_000_000),
            true,
            &with_limit(5.0),
            IconSet::Plain,
            &p,
        )
        .unwrap();
        assert_eq!(rendered, "Session: 💸 📈 $6.20");
    }

    #[test]
    fn test_spike_check_needs_opt_in_and_a_listed_segment() {
        let on = CostConfig {
            spike_alert: true,
            ..Default::default()
        };
        assert!(needs_spike_check(&names(&["session_cost"]), &on));
        assert!(!needs_spike_check(&names(&["tokens"]), &on));
        assert!(!needs_spike_check(
            &names(&["session_cost"]),
            &CostConfig::default()
        ));
    }

    #[test]
    fn test_spike_check_ignores_enabled() {
        // Gated on `spike_alert` only, as it was in main.
        let cfg = CostConfig {
            enabled: false,
            spike_alert: true,
            ..Default::default()
        };
        assert!(needs_spike_check(&names(&["session_cost"]), &cfg));
    }

    // Helpers.

    fn with_limit(usd: f64) -> CostConfig {
        CostConfig {
            alert_above_usd: Some(Usd::new(usd)),
            ..Default::default()
        }
    }
}
