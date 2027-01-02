//! Shared candle, order, cost, and report data for historical replay.
use crate::scheduled_close::Metrics;
use anyhow::{Context, ensure};
use nautilus_model::types::{Money, Price};
use serde::{Deserialize, Serialize};

pub fn inr(paise: u64) -> anyhow::Result<Money> {
    Money::from_str_exact(&format!("{}.{:02} INR", paise / 100, paise % 100))
        .map_err(anyhow::Error::msg)
}

pub fn price(paise: u64) -> anyhow::Result<Price> {
    format!("{}.{:02}", paise / 100, paise % 100)
        .parse()
        .map_err(anyhow::Error::msg)
}

pub const MAX_FIXED_COST_PAISE: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeCosts {
    pub charge_paise: u64,
    pub slippage_paise: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broker: Option<NativeBroker>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NativeBroker {
    Custom {
        buy_charge_paise: u64,
        sell_charge_paise: u64,
    },
    ZerodhaNseCashV1,
    GrowwNseCashV1,
}

impl NativeCosts {
    pub fn validate(self) -> anyhow::Result<()> {
        ensure!(
            self.charge_paise <= MAX_FIXED_COST_PAISE
                && self.slippage_paise <= MAX_FIXED_COST_PAISE,
            "Each cost must be between 0 and {MAX_FIXED_COST_PAISE} paise"
        );
        ensure!(
            self.broker.is_none() || self.charge_paise == 0,
            "A broker tariff cannot be combined with the legacy fixed charge"
        );
        if let Some(NativeBroker::Custom {
            buy_charge_paise,
            sell_charge_paise,
        }) = self.broker
        {
            ensure!(
                buy_charge_paise <= MAX_FIXED_COST_PAISE
                    && sell_charge_paise <= MAX_FIXED_COST_PAISE,
                "Each cost must be between 0 and {MAX_FIXED_COST_PAISE} paise"
            );
        }
        Ok(())
    }

    pub fn fixed_charge(self, side: NativeSide) -> u64 {
        match (self.broker, side) {
            (
                Some(NativeBroker::Custom {
                    buy_charge_paise, ..
                }),
                NativeSide::Buy,
            ) => buy_charge_paise,
            (
                Some(NativeBroker::Custom {
                    sell_charge_paise, ..
                }),
                NativeSide::Sell,
            ) => sell_charge_paise,
            _ => self.charge_paise,
        }
    }

    pub fn bid_ask(self, reference: u64) -> anyhow::Result<(u64, u64)> {
        let bid = reference
            .checked_sub(self.slippage_paise)
            .unwrap_or_default();
        ensure!(
            bid > 0,
            "Slippage leaves a nonpositive simulated sell price"
        );
        ensure!(
            bid >= self.charge_paise,
            "The fixed charge exceeds simulated sale proceeds"
        );
        let ask = reference
            .checked_add(self.slippage_paise)
            .context("Slippage overflowed the simulated buy price")?;
        Ok((bid, ask))
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeCandle {
    /// UTC Unix seconds at the start of the minute.
    pub time: i64,
    pub open_paise: u64,
    pub high_paise: u64,
    pub low_paise: u64,
    pub close_paise: u64,
    pub volume: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeFrame {
    /// UTC Unix seconds at the scheduled close. Fill events retain the execution candle time.
    pub time: i64,
    pub candle: Option<NativeCandle>,
    pub events: Vec<NativeEvent>,
    pub cash_paise: u64,
    pub spendable_cash_paise: u64,
    pub shares: u64,
    /// Cash plus any held share marked at the latest completed candle close.
    pub equity_paise: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_pool: Option<StockPoolFrame>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StockPoolFrame {
    pub stocks: Vec<StockFrame>,
    pub events: Vec<StockEvent>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StockFrame {
    pub symbol: String,
    pub candle: Option<NativeCandle>,
    pub shares: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StockEvent {
    pub symbol: String,
    #[serde(flatten)]
    pub event: NativeEvent,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NativeEvent {
    Hold {
        #[serde(flatten)]
        metrics: Metrics,
        reason: String,
    },
    Skipped {
        required_candles: usize,
        consecutive_candles: usize,
        reason: String,
    },
    Signal {
        side: NativeSide,
        #[serde(flatten)]
        metrics: Metrics,
    },
    Intent {
        order_id: String,
        side: NativeSide,
        status: IntentStatus,
    },
    OpeningMissed {
        order_id: String,
        scheduled_open_time: i64,
    },
    Fill {
        order_id: String,
        side: NativeSide,
        shares: u64,
        price_paise: u64,
        charges_paise: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        charge_breakdown: Option<NativeChargeBreakdown>,
        slippage_paise: u64,
        /// Candle start. A cutoff fill can refer to an earlier candle across a missing interval.
        execution_candle_time: i64,
        cutoff: bool,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum IntentStatus {
    Queued,
    Submitted,
    MissingOpen,
    InsufficientCash,
    CanceledAtCutoff,
    LiquidatingAtCutoff,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NativeSide {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeChargeBreakdown {
    pub brokerage_paise: i64,
    pub stt_paise: i64,
    pub exchange_paise: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipft_paise: Option<i64>,
    pub sebi_paise: i64,
    pub gst_paise: i64,
    pub stamp_duty_paise: i64,
    pub dp_paise: i64,
}

impl NativeChargeBreakdown {
    pub fn total(self) -> i64 {
        self.brokerage_paise
            + self.stt_paise
            + self.exchange_paise
            + self.ipft_paise.unwrap_or_default()
            + self.sebi_paise
            + self.gst_paise
            + self.stamp_duty_paise
            + self.dp_paise
    }

    pub fn difference(self, previous: Self) -> Self {
        Self {
            brokerage_paise: self.brokerage_paise - previous.brokerage_paise,
            stt_paise: self.stt_paise - previous.stt_paise,
            exchange_paise: self.exchange_paise - previous.exchange_paise,
            ipft_paise: self
                .ipft_paise
                .map(|amount| amount - previous.ipft_paise.unwrap_or_default()),
            sebi_paise: self.sebi_paise - previous.sebi_paise,
            gst_paise: self.gst_paise - previous.gst_paise,
            stamp_duty_paise: self.stamp_duty_paise - previous.stamp_duty_paise,
            dp_paise: self.dp_paise - previous.dp_paise,
        }
    }
}

pub struct CandleInput {
    pub symbol: String,
    pub candles: Vec<NativeCandle>,
    pub windows: Vec<std::ops::Range<i64>>,
    pub source: String,
    pub adjustment: String,
    pub calendar: String,
}

pub struct Simulation {
    pub result: serde_json::Value,
    pub events: Vec<serde_json::Value>,
}

pub struct ReportModel {
    pub name: &'static str,
    pub standard_benchmark: bool,
    pub fill_event_uses_candle_time: bool,
}

pub mod historical;
pub mod report;
