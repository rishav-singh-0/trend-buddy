use serde::Deserialize;
use trend_buddy_strategy_core::intraday::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

pub mod historical_backtest;
mod native;

const OR_BARS: Field = Field {
    key: "rangeBars",
    label: "Opening range",
    unit: "5-minute bars",
    default: 6.,
    min: 1.,
    max: 74.,
    integer: true,
    advanced: false,
};

const OR_LIMIT: Field = Field {
    key: "dailyEntries",
    label: "Maximum daily entries",
    unit: "",
    default: 3.,
    min: 1.,
    max: 100.,
    integer: true,
    advanced: false,
};

const OR_CUTOFF: Field = Field {
    key: "entryCutoff",
    label: "Signal cutoff",
    unit: "IST minutes after midnight",
    default: 660.,
    min: 560.,
    max: 930.,
    integer: true,
    advanced: true,
};

const WIDTH_MIN: Field = Field {
    key: "minRangeWidth",
    label: "Minimum range width",
    unit: "fraction of open",
    default: 0.005,
    min: 0.,
    max: 1.,
    integer: false,
    advanced: false,
};

const WIDTH_MAX: Field = Field {
    key: "maxRangeWidth",
    label: "Maximum range width",
    unit: "fraction of open",
    default: 0.02,
    min: 0.,
    max: 1.,
    integer: false,
    advanced: false,
};

const VOLUME_MULTIPLE: Field = Field {
    key: "volumeMultiple",
    label: "Breakout volume multiple",
    unit: "times median",
    default: 1.5,
    min: 0.01,
    max: 100.,
    integer: false,
    advanced: false,
};

pub const DEFINITION: Definition = Definition {
    id: "opening_range_breakout",
    version: 1,
    label: "Opening range breakout",
    summary: "Buy a volume-confirmed break above the opening range at the next eligible open.",
    requires: "Point-in-time Nifty 100 EQ, five-minute bars, same-slot volume history and executable openings.",
    metadata: Metadata {
        instruments: &["Equity"],
        directions: &["Long"],
        horizons: &["Intraday"],
        signal_timeframes: &[Timeframe::FiveMinutes],
        run_timeframes: Some(&[Timeframe::FiveMinutes]),
        market_caps: &[],
        tags: &["Breakout", "Volume"],
    },
    research: true,
    fixed_symbol: None,
    fields: &[
        OR_BARS,
        WIDTH_MIN,
        WIDTH_MAX,
        VOLUME_MULTIPLE,
        OR_LIMIT,
        OR_CUTOFF,
        TURNOVER,
        PARTICIPATION,
        VOLUME_LOOKBACK,
        SLOT_CAP,
        TRADE_RISK,
        TRADE_CAP,
        ENTRY_BAND,
        REWARD,
    ],
    constraints: &[(WIDTH_MIN.key, 0., WIDTH_MAX.key)],
    strict_constraints: &[],
};

#[derive(Deserialize)]
pub struct OpeningRange {
    #[serde(flatten)]
    setup: Setup,
}

pub fn evaluate(input: OpeningRange) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: OpeningRange, settings: &Settings) -> Decision {
    evaluate_setup(&input.setup, settings, true)
}

pub fn evaluate_setup(s: &Setup, settings: &Settings, volume_filter: bool) -> Decision {
    let range = settings.count(&OR_BARS);
    if !s.eligible
        || s.turnover < settings.number(&TURNOVER)
        || s.entries_today >= settings.count(&OR_LIMIT)
        || s.entered_symbol_today
    {
        return hold("ineligible or daily limit reached");
    }
    if !s.valid(range) {
        return skip("missing or invalid continuous opening bars");
    }
    let (high, low) = s.range(range);
    let width = (high - low) / s.bars[0].open;
    if !(settings.number(&WIDTH_MIN)..=settings.number(&WIDTH_MAX)).contains(&width) {
        return hold("opening range width outside band");
    }
    for bar in s.bars[range..]
        .iter()
        .take_while(|bar| usize::from(bar.minute) < settings.count(&OR_CUTOFF))
    {
        if bar.close <= high {
            continue;
        }
        if !volume_filter {
            return s.trade(bar, Side::Buy, (high + low) / 2.0, high, 1.0, settings);
        }
        let Some(median) = median_volume(&bar.prior_volumes, settings.count(&VOLUME_LOOKBACK))
        else {
            return skip("breakout slot needs earlier same-slot volume observations");
        };
        let multiple = bar.volume / median;
        if multiple >= settings.number(&VOLUME_MULTIPLE) {
            return s.trade(bar, Side::Buy, (high + low) / 2.0, high, multiple, settings);
        }
    }
    hold("no volume-confirmed breakout")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(open: f64, high: f64, low: f64, bars: usize, entry: f64) -> Setup {
        Setup {
            symbol: "A".into(),
            eligible: true,
            turnover: CASH_MIN,
            start_equity: 100_000.0,
            entries_today: 0,
            entered_symbol_today: false,
            flatten_minute: 910,
            slippage: 0.0,
            bars: (0..bars)
                .map(|i| Bar {
                    minute: 555 + 5 * i as u16,
                    open,
                    high,
                    low,
                    close: open,
                    volume: 1000.0,
                    prior_volumes: vec![1000.0; 20],
                })
                .collect(),
            entry: Some(Opening {
                minute: 555 + 5 * (bars as u16 + 1),
                price: entry,
                tradable: true,
                available_notional: 100_000.0,
                prior_volumes: vec![1000.0; 20],
            }),
        }
    }

    #[test]
    fn qualifying_breakout_sizes_at_next_open_with_two_r_target() {
        let mut s = setup(500.0, 502.0, 498.0, 6, 503.0);
        s.bars.push(Bar {
            minute: 585,
            open: 502.0,
            high: 503.0,
            low: 502.0,
            close: 503.0,
            volume: 1500.0,
            prior_volumes: vec![1000.0; 20],
        });
        assert!(
            matches!(evaluate(OpeningRange { setup: s }), Decision::Enter { trades }
            if trades[0].stop == Some(500.0) && trades[0].target == Some(509.0)
            && trades[0].legs[0].quantity == 19)
        );
    }
}
