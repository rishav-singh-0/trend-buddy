use serde::Deserialize;
use trend_buddy_strategy_core::intraday::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
pub struct FailedGap {
    #[serde(flatten)]
    setup: Setup,
    previous_close: f64,
    short_permitted: bool,
    announcements_complete: bool,
    has_announcement: bool,
}

pub fn evaluate(input: FailedGap) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: FailedGap, settings: &Settings) -> Decision {
    let s = input.setup;
    let range = settings.count(&GAP_BARS);
    if !input.announcements_complete {
        return skip("incomplete announcement coverage");
    }
    if !s.eligible
        || !input.short_permitted
        || input.has_announcement
        || s.turnover < settings.number(&TURNOVER)
        || s.entries_today >= settings.count(&GAP_LIMIT)
        || s.entered_symbol_today
    {
        return hold("ineligible or daily limit reached");
    }
    if !s.valid(range) || !positive(input.previous_close) {
        return skip("missing opening bars or prior close");
    }
    let prior = input.previous_close;
    let open = s.bars[0].open;
    if open < prior * (1.0 + settings.number(&GAP_MIN))
        || open > prior * (1.0 + settings.number(&GAP_MAX))
    {
        return hold("gap outside band");
    }
    let (high, low) = s.range(range);
    if low <= prior {
        return hold("gap already filled");
    }
    for bar in s.bars[range..]
        .iter()
        .take_while(|bar| usize::from(bar.minute) < settings.count(&GAP_CUTOFF))
    {
        if bar.low <= prior {
            return hold("gap already filled");
        }
        if bar.close < low {
            return s.trade(bar, Side::Sell, high, prior, low - bar.close, settings);
        }
    }
    hold("no failed-gap confirmation")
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
    fn gap_short_rejects_confirmation_after_gap_already_filled() {
        let mut s = setup(102.50, 103.0, 102.0, 3, 101.70);
        s.bars.push(Bar {
            minute: 570,
            open: 102.0,
            high: 102.0,
            low: 100.0,
            close: 101.80,
            volume: 1500.0,
            prior_volumes: vec![1000.0; 20],
        });
        assert!(matches!(
            evaluate(FailedGap {
                setup: s,
                previous_close: 100.0,
                short_permitted: true,
                announcements_complete: true,
                has_announcement: false
            }),
            Decision::Hold {
                reason: "gap already filled"
            }
        ));
    }
}
