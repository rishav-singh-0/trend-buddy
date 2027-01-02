//! Strategy interface for the one-share, scheduled-close Nautilus replay.

use crate::settings::Definition;
use serde_json::{Map, Value};

pub struct CloseBacktest {
    pub definition: Definition,
    pub order_tag: &'static str,
    /// The host has resolved and validated the strategy parameters.
    pub configure: fn(&Map<String, Value>) -> CloseRun,
}

type RestoreSignal = fn(Value) -> anyhow::Result<Box<dyn CloseSignal>>;

pub struct CloseRun {
    pub lookback: usize,
    /// Target pre-range signal candles per instrument; zero opts out.
    pub warmup_candles: usize,
    pub restore: RestoreSignal,
    /// A fresh instance is created per symbol and after a candle gap.
    pub signal: Box<dyn Fn() -> Box<dyn CloseSignal> + Send>,
}

impl std::fmt::Debug for CloseRun {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CloseRun")
            .field("lookback", &self.lookback)
            .finish_non_exhaustive()
    }
}

pub trait CloseSignal: std::fmt::Debug {
    fn checkpoint(&self) -> anyhow::Result<Value>;
    fn on_close(&mut self, close_paise: u64, shares: u64) -> CloseDecision;
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Buy,
    Sell,
}

pub enum CloseDecision {
    WarmingUp {
        consecutive: usize,
    },
    Hold {
        reason: &'static str,
        metrics: Metrics,
    },
    Order {
        side: Side,
        metrics: Metrics,
    },
}

pub type Metrics = std::collections::BTreeMap<String, u64>;
