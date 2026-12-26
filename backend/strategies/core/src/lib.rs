use serde::{Deserialize, Serialize};

pub const CASH_MIN: f64 = 100_000_000.0;

#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Decision {
    Skip {
        reason: &'static str,
    },
    Hold {
        reason: &'static str,
    },
    Enter {
        trades: Vec<Trade>,
    },
    Exit {
        symbols: Vec<String>,
        when: Execution,
        reason: &'static str,
    },
    EventOrders {
        exits: Vec<String>,
        entries: Vec<Target>,
    },
    Rebalance {
        targets: Vec<Target>,
        when: Execution,
    },
    Breadth {
        eligible: usize,
        breadth: f64,
        invested: bool,
        order: Option<Box<Decision>>,
    },
    PriceExit {
        symbol: String,
        reason: &'static str,
        price: f64,
    },
    Formation {
        pairs: Vec<PairModel>,
    },
    PairSignal {
        score: f64,
        side_a: Side,
    },
    Signal {
        score: f64,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "at", content = "value")]
pub enum Execution {
    NextOpen,
    Next0920,
    DateOpen(chrono::NaiveDate),
    Session0920(u32),
    SessionOpen(u32),
    SessionMinute(u16),
    Now,
}

#[derive(Debug, Serialize)]
pub struct Target {
    pub symbol: String,
    pub weight: f64,
    pub score: f64,
    pub max_notional: Option<f64>,
    pub exit_at: Option<Execution>,
}

#[derive(Debug, Serialize)]
pub struct Leg {
    pub symbol: String,
    pub side: Side,
    pub quantity: u64,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Debug, Serialize)]
pub struct Trade {
    pub legs: Vec<Leg>,
    pub when: Execution,
    pub score: f64,
    pub stop: Option<f64>,
    pub target: Option<f64>,
    pub exit_at: Option<Execution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_excess: Option<f64>,
}

impl Trade {
    pub fn new(legs: Vec<Leg>, when: Execution, score: f64) -> Self {
        Self {
            legs,
            when,
            score,
            stop: None,
            target: None,
            exit_at: None,
            entry_excess: None,
        }
    }
}

pub fn skip(reason: &'static str) -> Decision {
    Decision::Skip { reason }
}
pub fn hold(reason: &'static str) -> Decision {
    Decision::Hold { reason }
}
pub fn enter(trade: Trade) -> Decision {
    Decision::Enter {
        trades: vec![trade],
    }
}
pub fn exit(symbols: Vec<String>, when: Execution, reason: &'static str) -> Decision {
    Decision::Exit {
        symbols,
        when,
        reason,
    }
}
pub fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
pub fn prices(values: &[f64]) -> bool {
    values.iter().copied().all(positive)
}
pub fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}
pub fn sd(values: &[f64]) -> f64 {
    let center = mean(values);
    (values.iter().map(|x| (x - center).powi(2)).sum::<f64>() / (values.len() - 1) as f64).sqrt()
}
pub fn units(limit: f64) -> u64 {
    if positive(limit) {
        limit.floor() as u64
    } else {
        0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairModel {
    pub a: String,
    pub b: String,
    pub intercept: f64,
    pub beta: f64,
    pub center: f64,
    pub deviation: f64,
    pub p_value: f64,
}

#[derive(Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub bid: f64,
    pub ask: f64,
    pub bid_size: u64,
    pub ask_size: u64,
    pub timestamp_ms: i64,
}

impl Quote {
    pub fn valid(&self, now: i64) -> bool {
        prices(&[self.bid, self.ask])
            && self.bid <= self.ask
            && now
                .checked_sub(self.timestamp_ms)
                .is_some_and(|age| (0..=1000).contains(&age))
    }
}

/// Read a single strategy input from stdin and write the API decision to stdout.
pub fn run<Input: serde::de::DeserializeOwned>(
    evaluate: impl FnOnce(Input) -> Decision,
) -> Result<(), Box<dyn std::error::Error>> {
    run_checked(|input| Ok(evaluate(input)))
}

fn run_checked<Input: serde::de::DeserializeOwned>(
    evaluate: impl FnOnce(Input) -> Result<Decision, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let input = serde_json::from_reader(std::io::stdin().lock())?;
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, &evaluate(input)?)?;
    writeln!(output)?;
    Ok(())
}

pub mod etf;
pub mod events;
pub mod intraday;
pub mod portfolios;

pub mod settings;
pub mod scheduled_close;

pub mod replay;
