//! Strategy interface for the one-share, scheduled-close Nautilus replay.

use crate::settings::Definition;
use serde_json::{Map, Value};

pub struct CloseBacktest {
    pub definition: Definition,
    pub order_tag: &'static str,
    /// The host has resolved and validated the strategy parameters.
    pub configure: fn(&Map<String, Value>) -> CloseRun,
}

#[derive(Debug, Clone, Copy)]
pub struct CloseRun {
    pub fast_period: usize,
    pub lookback: usize,
    pub warmup_candles: usize,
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
