use serde::Deserialize;
use trend_buddy_strategy_core::intraday::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
pub struct OpeningRange {
    #[serde(flatten)]
    setup: Setup,
}

pub fn evaluate(input: OpeningRange) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: OpeningRange, settings: &Settings) -> Decision {
    let s = input.setup;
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
