use std::{cmp::Ordering, collections::VecDeque};

use trend_buddy_strategy_core::{
    intraday::REGULAR_MINUTES,
    scheduled_close::{CloseBacktest, CloseDecision, CloseRun, CloseSignal, Side},
    settings::{Definition, Field, Metadata},
};

const FAST: Field = Field {
    key: "fastPeriod",
    label: "Fast average",
    unit: "candles",
    default: 2.,
    min: 1.,
    max: (REGULAR_MINUTES - 1) as f64,
    integer: true,
    advanced: false,
};
const SLOW: Field = Field {
    key: "slowPeriod",
    label: "Slow average",
    default: 5.,
    min: 2.,
    max: REGULAR_MINUTES as f64,
    ..FAST
};

pub const BACKTEST: CloseBacktest = CloseBacktest {
    definition: Definition {
        id: "infosys-sma-cross-v1",
        version: 1,
        label: "SMA crossover",
        summary: "Buy on an upward moving-average crossover, sell on a downward crossover, and liquidate any remaining shares at the backtest cutoff.",
        requires: "Consecutive completed signal bars built from one-minute market data.",
        metadata: Metadata {
            instruments: &["Equity"],
            directions: &["Long"],
            horizons: &[],
            signal_timeframes: &[],
            run_timeframes: None,
            market_caps: &[],
            tags: &["Moving Average Crossover"],
        },
        fields: &[FAST, SLOW],
        fixed_symbol: None,
        constraints: &[(FAST.key, 1., SLOW.key)],
        strict_constraints: &[],
        research: false,
    },
    order_tag: "SMA",
    configure: |parameters| {
        configure(
            parameters[FAST.key].as_f64().unwrap() as usize,
            parameters[SLOW.key].as_f64().unwrap() as usize,
        )
    },
};

pub fn configure(fast: usize, slow: usize) -> CloseRun {
    CloseRun {
        lookback: slow,
        warmup_candles: slow,
        restore: |state| Ok(Box::new(serde_json::from_value::<Crossover>(state)?)),
        signal: Box::new(move || {
            Box::new(Crossover {
                fast,
                slow,
                closes: VecDeque::with_capacity(slow),
                previous: None,
            })
        }),
    }
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct Crossover {
    fast: usize,
    slow: usize,
    closes: VecDeque<u64>,
    previous: Option<i8>,
}

impl CloseSignal for Crossover {
    fn checkpoint(&self) -> anyhow::Result<serde_json::Value> {
        Ok(serde_json::to_value(self)?)
    }

    fn on_close(&mut self, close_paise: u64, shares: u64) -> CloseDecision {
        if self.closes.len() == self.slow {
            self.closes.pop_front();
        }
        self.closes.push_back(close_paise);
        if self.closes.len() < self.slow {
            return CloseDecision::WarmingUp {
                consecutive: self.closes.len(),
            };
        }

        let fast_count = self.fast as u64;
        let slow_count = self.slow as u64;
        let fast_sum = self.closes.iter().rev().take(self.fast).sum::<u64>();
        let slow_sum = self.closes.iter().sum::<u64>();
        // Compare exact averages; only the displayed values are rounded to paise.
        let relation = (fast_sum * slow_count).cmp(&(slow_sum * fast_count));
        let previous = self
            .previous
            .replace(relation as i8)
            .map(|value| value.cmp(&0));
        let metrics = [
            (
                "fastPaise".to_owned(),
                (fast_sum + fast_count / 2) / fast_count,
            ),
            (
                "slowPaise".to_owned(),
                (slow_sum + slow_count / 2) / slow_count,
            ),
        ]
        .into();
        let side = match (previous, relation, shares) {
            (Some(Ordering::Less | Ordering::Equal), Ordering::Greater, 0) => Side::Buy,
            (Some(Ordering::Greater | Ordering::Equal), Ordering::Less, 1..) => Side::Sell,
            (None, _, _) => {
                return CloseDecision::Hold {
                    reason: "First complete lookback establishes the crossover baseline",
                    metrics,
                };
            }
            _ => {
                return CloseDecision::Hold {
                    reason: "No crossover that changes this strategy's position",
                    metrics,
                };
            }
        };
        CloseDecision::Order { side, metrics }
    }
}
