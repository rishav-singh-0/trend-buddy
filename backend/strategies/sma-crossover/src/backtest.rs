use std::{cmp::Ordering, collections::VecDeque};

use nautilus_indicators::{average::sma::SimpleMovingAverage, indicator::MovingAverage};
use trend_buddy_strategy_core::{
    intraday::REGULAR_MINUTES,
    scheduled_close::{CloseBacktest, CloseDecision, CloseRun, Side},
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
        fast_period: fast,
    }
}

#[derive(Debug)]
pub struct Crossover {
    fast: SimpleMovingAverage,
    slow: SimpleMovingAverage,
    state: Checkpoint,
    wide_prices: bool,
}

// Preserve the paper runner's existing JSON, not runtime indicator internals.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct Checkpoint {
    fast: usize,
    slow: usize,
    closes: VecDeque<u64>,
    previous: Option<i8>,
}

impl Crossover {
    pub fn new(run: CloseRun) -> Self {
        Self {
            fast: SimpleMovingAverage::new(run.fast_period, None),
            slow: SimpleMovingAverage::new(run.lookback, None),
            state: Checkpoint {
                fast: run.fast_period,
                slow: run.lookback,
                closes: VecDeque::with_capacity(run.lookback),
                previous: None,
            },
            wide_prices: false,
        }
    }

    pub fn checkpoint(&self) -> anyhow::Result<serde_json::Value> {
        Ok(serde_json::to_value(&self.state)?)
    }

    pub fn restore(run: CloseRun, value: serde_json::Value) -> anyhow::Result<Self> {
        let state: Checkpoint = serde_json::from_value(value)?;
        anyhow::ensure!(
            (state.fast, state.slow) == (run.fast_period, run.lookback),
            "SMA checkpoint periods changed"
        );
        let mut signal = Self::new(run);
        for close in state.closes {
            signal.update(close);
        }
        signal.state.previous = state.previous;
        Ok(signal)
    }

    fn update(&mut self, close: u64) {
        if self.state.closes.len() == self.state.slow {
            self.state.closes.pop_front();
        }
        self.state.closes.push_back(close);
        // Integer paise avoid rounding drift. Below 2^35, sums are exact and
        // one ULP is smaller than the minimum distinct gap (1 / 375²).
        self.wide_prices |= close >= 1 << 35;
        self.fast.update_raw(close as f64);
        self.slow.update_raw(close as f64);
    }

    pub fn on_close(&mut self, close_paise: u64, shares: u64) -> CloseDecision {
        self.update(close_paise);
        if !self.slow.initialized {
            return CloseDecision::WarmingUp {
                consecutive: self.slow.count,
            };
        }

        let (relation, fast, slow) = if self.wide_prices {
            // High-precision native prices can exceed the exact f64 range.
            let fast = self.state.fast as u128;
            let slow = self.state.slow as u128;
            let closes = self
                .state
                .closes
                .iter()
                .rev()
                .map(|&price| u128::from(price));
            let a = closes.clone().take(self.state.fast).sum::<u128>();
            let b = closes.sum::<u128>();
            (
                (a * slow).cmp(&(b * fast)),
                ((a + fast / 2) / fast) as u64,
                ((b + slow / 2) / slow) as u64,
            )
        } else {
            (
                self.fast.value.total_cmp(&self.slow.value),
                self.fast.value.round() as u64,
                self.slow.value.round() as u64,
            )
        };
        let previous = self
            .state
            .previous
            .replace(relation as i8)
            .map(|value| value.cmp(&0));
        let metrics = [
            ("fastPaise".to_owned(), fast),
            ("slowPaise".to_owned(), slow),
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
