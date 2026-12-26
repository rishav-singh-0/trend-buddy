use chrono::NaiveDate;
use serde_json::{Map, Value};

use super::{CandleInput, NativeCosts, Simulation};
use crate::settings::Definition;

pub struct HistoricalBacktest {
    pub definition: &'static Definition,
    pub observation_help: &'static str,
    pub prepare: fn(HistoricalInput) -> anyhow::Result<HistoryPlan>,
}

pub struct HistoricalInput {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub parameters: Map<String, Value>,
    pub observations: Map<String, Value>,
    pub costs: NativeCosts,
    pub starting_cash_paise: u64,
}

pub type Prepared = Box<dyn FnOnce() -> anyhow::Result<Simulation> + Send>;

pub struct HistoryPlan {
    pub first_candle_date: NaiveDate,
    pub bind: Box<dyn FnOnce(Vec<CandleInput>) -> anyhow::Result<Prepared> + Send>,
}
