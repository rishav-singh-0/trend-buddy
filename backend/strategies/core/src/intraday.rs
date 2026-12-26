use super::*;
use crate::settings::*;

pub const REGULAR_MINUTES: usize = 375;
pub const SESSION_OPEN_MINUTE: u16 = 9 * 60 + 15;

pub fn regular_open(date: chrono::NaiveDate) -> chrono::DateTime<chrono::Utc> {
    let utc_minutes = u32::from(SESSION_OPEN_MINUTE) - (5 * 60 + 30);
    date.and_hms_opt(utc_minutes / 60, utc_minutes % 60, 0)
        .expect("valid regular session opening time")
        .and_utc()
}
pub const BAR_MINUTES: u16 = 5;
pub const LAST_FLATTEN_MINUTE: u16 = 15 * 60 + 10;

#[derive(Deserialize)]
pub struct Bar {
    // Minutes since midnight IST, at the start of the completed bar.
    pub minute: u16,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    // Earlier valid same-slot observations, if available.
    pub prior_volumes: Vec<f64>,
}

impl Bar {
    pub fn valid(&self) -> bool {
        prices(&[self.open, self.high, self.low, self.close])
            && self.low <= self.open.min(self.close)
            && self.high >= self.open.max(self.close)
            && self.volume.is_finite()
            && self.volume >= 0.0
    }
}

pub fn median_volume(volumes: &[f64], count: usize) -> Option<f64> {
    if volumes.len() != count || !prices(volumes) {
        return None;
    }
    let mut volumes = volumes.to_vec();
    volumes.sort_by(f64::total_cmp);
    Some(volumes[(count - 1) / 2] / 2.0 + volumes[count / 2] / 2.0)
}

#[derive(Deserialize)]
pub struct Setup {
    pub symbol: String,
    // Eligibility is the dated universe, regular EQ, no relevant action/disruption.
    pub eligible: bool,
    pub bars: Vec<Bar>,
    pub turnover: f64,
    pub start_equity: f64,
    pub entries_today: usize,
    pub entered_symbol_today: bool,
    pub flatten_minute: u16,
    pub slippage: f64,
    pub entry: Option<Opening>,
}

#[derive(Deserialize)]
pub struct Opening {
    pub minute: u16,
    pub price: f64,
    pub tradable: bool,
    pub available_notional: f64,
    pub prior_volumes: Vec<f64>,
}

impl Setup {
    pub fn valid(&self, opening_bars: usize) -> bool {
        self.bars.len() >= opening_bars
            && self.bars.len() <= REGULAR_MINUTES / usize::from(BAR_MINUTES)
            && self.bars.iter().enumerate().all(|(i, bar)| {
                bar.valid() && bar.minute == SESSION_OPEN_MINUTE + BAR_MINUTES * i as u16
            })
            && positive(self.start_equity)
            && self.turnover.is_finite()
            && (0.0..1.0).contains(&self.slippage)
    }

    pub fn range(&self, n: usize) -> (f64, f64) {
        let mut high = self.bars[0].high;
        let mut low = self.bars[0].low;
        for bar in &self.bars[1..n] {
            high = high.max(bar.high);
            low = low.min(bar.low);
        }
        (high, low)
    }

    pub fn trade(
        &self,
        bar: &Bar,
        side: Side,
        stop: f64,
        reference: f64,
        score: f64,
        settings: &Settings,
    ) -> Decision {
        let Some(open) = &self.entry else {
            return Decision::Signal { score };
        };
        let flatten = self.flatten_minute.min(LAST_FLATTEN_MINUTE);
        if !open.tradable
            || open.minute != bar.minute + BAR_MINUTES
            || open.minute >= flatten
            || !prices(&[open.price, open.available_notional])
        {
            return hold("scheduled entry unavailable");
        }
        let Some(median) = median_volume(&open.prior_volumes, settings.count(&VOLUME_LOOKBACK))
        else {
            return skip("entry slot needs earlier same-slot volume observations");
        };
        let slot_cap = median * settings.number(&SLOT_CAP);
        let (price, risk, target, priority) = match side {
            Side::Buy => {
                let price = open.price * (1.0 + self.slippage);
                if open.price <= stop
                    || open.price > reference * (1.0 + settings.number(&ENTRY_BAND))
                {
                    return hold("opening price outside breakout entry band");
                }
                (
                    price,
                    price - stop,
                    price + settings.number(&REWARD) * (price - stop),
                    score,
                )
            }
            Side::Sell => {
                let price = open.price * (1.0 - self.slippage);
                let risk = stop - price;
                let reward = price - reference;
                if risk <= 0.0 || reward < risk * settings.number(&SHORT_REWARD) {
                    return hold("short opening reward does not cover risk");
                }
                (price, risk, reference, reward / risk)
            }
        };
        let quantity = units(
            (self.start_equity * settings.number(&TRADE_RISK) / risk)
                .min(self.start_equity * settings.number(&TRADE_CAP) / price)
                .min(self.turnover * settings.number(&PARTICIPATION) / price)
                .min(open.available_notional / price)
                .min(slot_cap),
        );
        if quantity == 0 {
            return hold("no affordable whole shares");
        }
        let mut trade = Trade::new(
            vec![Leg {
                symbol: self.symbol.clone(),
                side,
                quantity,
            }],
            Execution::SessionMinute(open.minute),
            priority,
        );
        trade.stop = Some(stop);
        trade.target = Some(target);
        trade.exit_at = Some(Execution::SessionMinute(flatten));
        enter(trade)
    }
}

#[derive(Deserialize)]
pub struct Position {
    symbol: String,
    side: Side,
    stop: f64,
    target: f64,
    flatten_minute: u16,
    bar: Bar,
    tradable: bool,
    target_executable: bool,
}

impl Position {
    pub fn long(symbol: String, stop: f64, target: f64, bar: Bar, target_executable: bool) -> Self {
        Self {
            symbol,
            side: Side::Buy,
            stop,
            target,
            flatten_minute: LAST_FLATTEN_MINUTE,
            bar,
            tradable: true,
            target_executable,
        }
    }
}

pub fn manage(p: Position) -> Decision {
    if !p.bar.valid() || !prices(&[p.stop, p.target]) {
        return skip("invalid exit inputs");
    }
    if !p.tradable {
        return hold("cannot exit; keep position pending");
    }
    let (stop, target) = match p.side {
        Side::Buy => (p.bar.low <= p.stop, p.bar.high >= p.target),
        Side::Sell => (p.bar.high >= p.stop, p.bar.low <= p.target),
    };
    let (reason, price) = if p.bar.minute >= p.flatten_minute.min(LAST_FLATTEN_MINUTE) {
        ("flatten", p.bar.open)
    } else if stop {
        (
            "stop",
            match p.side {
                Side::Buy => p.stop.min(p.bar.open),
                Side::Sell => p.stop.max(p.bar.open),
            },
        )
    } else if target && p.target_executable {
        ("target", p.target)
    } else {
        return hold("no exit trigger");
    };
    Decision::PriceExit {
        symbol: p.symbol,
        reason,
        price,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_precedes_target_and_uses_worse_open() {
        let p = Position {
            symbol: "A".into(),
            side: Side::Buy,
            stop: 500.0,
            target: 509.0,
            flatten_minute: 910,
            tradable: true,
            target_executable: true,
            bar: Bar {
                minute: 610,
                open: 498.0,
                low: 497.0,
                high: 510.0,
                close: 505.0,
                volume: 100.0,
                prior_volumes: vec![],
            },
        };
        assert!(matches!(
            manage(p),
            Decision::PriceExit {
                price: 498.0,
                reason: "stop",
                ..
            }
        ));
    }
}
