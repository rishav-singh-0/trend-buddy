//! One pinned-input NSE equity cash replay. The caller owns revision selection and persistence.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
    rc::Rc,
};

use anyhow::{Context, ensure};
use nautilus_backtest::{
    config::{BacktestEngineConfig, SimulatedVenueConfig},
    engine::BacktestEngine,
};
use nautilus_common::actor::DataActor;
use nautilus_execution::models::{
    fee::{FeeModelHandle, MakerTakerFeeModel},
    fill::{DefaultFillModel, FillModelHandle},
};
use nautilus_model::{
    data::{Bar, BarSpecification, BarType, Data, QuoteTick},
    enums::{
        AccountType, AggregationSource, BarAggregation, BookType, OmsType, OrderSide, PriceType,
        TimeInForce,
    },
    events::order::{any::OrderEventAny, filled::OrderFilled},
    identifiers::{ClientOrderId, InstrumentId, StrategyId},
    instruments::{Equity, Instrument},
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};
use serde::{Deserialize, Serialize};

pub const INITIAL_CASH_PAISE: u64 = 1_000_000;
pub const CHARGES_PAISE: u64 = 0;
pub const SLIPPAGE_PAISE: u64 = 0;
const MINUTE: i64 = 60;
const MAX_SESSION_MINUTES: usize = 375;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayConfig {
    pub fast_period: usize,
    pub slow_period: usize,
}

impl Default for ReplayConfig {
    fn default() -> Self {
        Self {
            fast_period: 2,
            slow_period: 5,
        }
    }
}

impl ReplayConfig {
    pub fn validate(self, session_minutes: usize) -> anyhow::Result<()> {
        ensure!(
            self.fast_period > 0
                && self.fast_period < self.slow_period
                && self.slow_period <= session_minutes.min(MAX_SESSION_MINUTES),
            "Lookbacks must satisfy 0 < fast < slow <= the replay length in minutes"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReplayCandle {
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
pub struct ReplayFrame {
    /// UTC Unix seconds at the scheduled close. Fill events retain the execution candle time.
    pub time: i64,
    pub candle: Option<ReplayCandle>,
    pub events: Vec<ReplayEvent>,
    pub cash_paise: u64,
    pub spendable_cash_paise: u64,
    pub shares: u64,
    /// Cash plus any held share marked at the latest completed candle close.
    pub equity_paise: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ReplayEvent {
    Hold {
        fast_paise: u64,
        slow_paise: u64,
        reason: String,
    },
    Skipped {
        required_candles: usize,
        consecutive_candles: usize,
        reason: String,
    },
    Signal {
        side: ReplaySide,
        fast_paise: u64,
        slow_paise: u64,
    },
    Intent {
        order_id: String,
        side: ReplaySide,
        status: IntentStatus,
    },
    OpeningMissed {
        order_id: String,
        scheduled_open_time: i64,
    },
    Fill {
        order_id: String,
        side: ReplaySide,
        shares: u64,
        price_paise: u64,
        charges_paise: u64,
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
pub enum ReplaySide {
    Buy,
    Sell,
}

impl From<ReplaySide> for OrderSide {
    fn from(side: ReplaySide) -> Self {
        match side {
            ReplaySide::Buy => Self::Buy,
            ReplaySide::Sell => Self::Sell,
        }
    }
}

pub fn validate_schedule(
    candles: &[ReplayCandle],
    sessions: &[Range<i64>],
    config: ReplayConfig,
) -> anyhow::Result<()> {
    ensure!(
        !sessions.is_empty(),
        "Replay must contain a scheduled session"
    );
    let mut scheduled_minutes = 0;
    let mut previous_end = None;
    for session in sessions {
        ensure!(
            session.start >= 0 && session.start % MINUTE == 0 && session.end % MINUTE == 0,
            "Replay bounds must be aligned to whole minutes"
        );
        timestamp(session.end)?;
        ensure!(
            session.end > session.start && previous_end.is_none_or(|end| session.start > end),
            "Replay sessions must be nonempty and in ascending order"
        );
        let minutes = usize::try_from((session.end - session.start) / MINUTE)?;
        ensure!(
            minutes <= MAX_SESSION_MINUTES,
            "Each session can contain at most 375 minutes"
        );
        scheduled_minutes += minutes;
        previous_end = Some(session.end);
    }
    config.validate(scheduled_minutes)?;
    ensure!(
        candles.len() <= scheduled_minutes,
        "Replay has more candles than scheduled minutes"
    );

    let mut previous_time = None;
    for candle in candles {
        ensure!(
            sessions
                .iter()
                .any(|session| session.contains(&candle.time))
                && candle.time % MINUTE == 0
                && previous_time.is_none_or(|previous| candle.time > previous),
            "Candles must be in ascending minute order within the replay"
        );
        ensure!(
            candle.low_paise > 0
                && candle.low_paise <= candle.open_paise.min(candle.close_paise)
                && candle.high_paise >= candle.open_paise.max(candle.close_paise)
                && candle.high_paise <= 900_000_000_000
                && candle.volume <= 18_000_000_000,
            "Candle prices or volume are outside the supported range"
        );

        previous_time = Some(candle.time);
    }
    Ok(())
}

pub fn run_replay(
    instrument_id: InstrumentId,
    candles: &[ReplayCandle],
    start_time: i64,
    end_time: i64,
    config: ReplayConfig,
) -> anyhow::Result<Vec<ReplayFrame>> {
    run_scheduled_replay(instrument_id, candles, &[start_time..end_time], config)
}

/// Produce a frame for each scheduled candle close. At a shared boundary the
/// candle decision precedes the next open's execution. The cutoff frame includes liquidation.
pub fn run_scheduled_replay(
    instrument_id: InstrumentId,
    candles: &[ReplayCandle],
    sessions: &[Range<i64>],
    config: ReplayConfig,
) -> anyhow::Result<Vec<ReplayFrame>> {
    validate_schedule(candles, sessions, config)?;
    let end_time = sessions.last().expect("validated replay schedule").end;
    let next_session: BTreeMap<_, _> = sessions
        .windows(2)
        .map(|pair| (pair[0].end, pair[1].start))
        .collect();
    let preceding_close = next_session
        .iter()
        .map(|(&end, &start)| (start + MINUTE, end))
        .collect();
    let end_ns = timestamp(end_time)?;
    let bar_type = BarType::new(
        instrument_id,
        BarSpecification::new(1, BarAggregation::Minute, PriceType::Last),
        AggregationSource::External,
    );
    let mut data = Vec::with_capacity(candles.len() * 2 + 1);
    let mut opens = BTreeSet::new();
    for candle in candles {
        let close_ns = timestamp(candle.time + MINUTE)?.into();
        data.push(quote(
            instrument_id,
            timestamp(candle.time)?,
            candle.open_paise,
        )?);
        data.push(Data::Bar(Bar::new_checked(
            bar_type,
            price(candle.open_paise)?,
            price(candle.high_paise)?,
            price(candle.low_paise)?,
            price(candle.close_paise)?,
            Quantity::from(candle.volume),
            close_ns,
            close_ns,
        )?));
        opens.insert(candle.time);
    }
    let Some(last_candle) = candles.last() else {
        return frames(candles, sessions, config, BTreeMap::new());
    };
    // The synthetic cutoff quote carries the last known close, even if the final minute is
    // missing. It arrives after all completed bars and can only execute the forced sale.
    data.push(quote(instrument_id, end_ns, last_candle.close_paise)?);

    let instrument = Equity::builder()
        .instrument_id(instrument_id)
        .raw_symbol(instrument_id.symbol)
        .currency(Currency::INR())
        .price_precision(2)
        .price_increment(price(1)?)
        .lot_size(Quantity::from(1))
        .ts_event(0.into())
        .ts_init(0.into())
        .build()?;
    let mut engine = BacktestEngine::new(BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    })?;
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(instrument_id.venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .bar_execution(false)
            .starting_balances(vec![Money::from("10000.00 INR")])
            .fill_model(FillModelHandle::new(DefaultFillModel::new(
                0.0,
                0.0,
                Some(0),
            )?))
            .fee_model(FeeModelHandle::new(MakerTakerFeeModel::zero()))
            .build()?,
    )?;
    engine.add_instrument(&instrument.into_any())?;

    let trace = Rc::new(RefCell::new(Trace::default()));
    engine.add_strategy(ReplayStrategy {
        core: StrategyCore::new(StrategyConfig {
            strategy_id: Some(StrategyId::from("INFY-SMA")),
            order_id_tag: Some("001".to_owned()),
            ..Default::default()
        }),
        bar_type,
        config,
        end_time,
        opens,
        next_session,
        preceding_close,
        last_candle_time: last_candle.time,
        closes: VecDeque::with_capacity(config.slow_period),
        last_completed: None,
        previous_relation: None,
        pending: None,
        trace: Rc::clone(&trace),
    })?;
    engine.add_data(data, None, true, true)?;
    engine.run(None, None, None, false)?;

    let mut trace = trace.borrow_mut();
    if let Some(error) = trace.error.take() {
        anyhow::bail!("{error}");
    }
    ensure!(trace.cutoff_seen, "Replay never processed the cutoff quote");
    ensure!(
        trace.in_flight.is_none(),
        "Replay ended with an unresolved market order"
    );
    ensure!(trace.shares == 0, "Replay ended with unsettled shares");
    frames(candles, sessions, config, std::mem::take(&mut trace.events))
}

fn timestamp(seconds: i64) -> anyhow::Result<u64> {
    u64::try_from(seconds)?
        .checked_mul(1_000_000_000)
        .context("Replay timestamp is outside the native engine's range")
}

fn epoch_seconds(ns: u64) -> i64 {
    (ns / 1_000_000_000) as i64
}

fn price(paise: u64) -> anyhow::Result<Price> {
    format!("{}.{:02}", paise / 100, paise % 100)
        .parse()
        .map_err(anyhow::Error::msg)
}

fn price_paise(price: Price) -> anyhow::Result<u64> {
    // Prices are constructed and checked at exactly two decimal places. Avoid a float
    // conversion on the cash path, including for native fills.
    let text = price.to_string();
    let (whole, fraction) = text.split_once('.').context("Expected a paise price")?;
    ensure!(fraction.len() == 2, "Expected native price at two decimals");
    Ok(whole.parse::<u64>()? * 100 + fraction.parse::<u64>()?)
}

fn quote(instrument_id: InstrumentId, ns: u64, paise: u64) -> anyhow::Result<Data> {
    let price = price(paise)?;
    let depth = Quantity::from(2);
    Ok(Data::Quote(QuoteTick::new(
        instrument_id,
        price,
        price,
        depth,
        depth,
        ns.into(),
        ns.into(),
    )))
}

#[derive(Debug)]
struct Trace {
    cash_paise: u64,
    reserved_paise: u64,
    shares: u64,
    in_flight: Option<Execution>,
    events: BTreeMap<i64, FrameTrace>,
    error: Option<String>,
    cutoff_seen: bool,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            cash_paise: INITIAL_CASH_PAISE,
            reserved_paise: 0,
            shares: 0,
            in_flight: None,
            events: BTreeMap::new(),
            error: None,
            cutoff_seen: false,
        }
    }
}

impl Trace {
    fn record(&mut self, time: i64, event: ReplayEvent) {
        let frame = self.events.entry(time).or_default();
        frame.events.push(event);
        frame.balance = Some((self.cash_paise, self.reserved_paise, self.shares));
    }
}

#[derive(Debug, Default)]
struct FrameTrace {
    events: Vec<ReplayEvent>,
    balance: Option<(u64, u64, u64)>,
}

#[derive(Clone, Debug)]
struct Intent {
    id: String,
    side: ReplaySide,
    due_time: i64,
    overnight: bool,
    reserved_paise: u64,
}

impl Intent {
    fn event(&self, status: IntentStatus) -> ReplayEvent {
        ReplayEvent::Intent {
            order_id: self.id.clone(),
            side: self.side,
            status,
        }
    }
}

#[derive(Debug)]
struct Execution {
    intent: Intent,
    time: i64,
    frame_time: i64,
    execution_candle_time: i64,
    price_paise: u64,
    cutoff: bool,
}

#[derive(Debug)]
struct ReplayStrategy {
    core: StrategyCore,
    bar_type: BarType,
    config: ReplayConfig,
    end_time: i64,
    opens: BTreeSet<i64>,
    next_session: BTreeMap<i64, i64>,
    preceding_close: BTreeMap<i64, i64>,
    last_candle_time: i64,
    closes: VecDeque<u64>,
    last_completed: Option<i64>,
    previous_relation: Option<Ordering>,
    pending: Option<Intent>,
    trace: Rc<RefCell<Trace>>,
}

nautilus_strategy!(ReplayStrategy, {
    fn on_order_event(&mut self, event: OrderEventAny) {
        let result = match event {
            OrderEventAny::Filled(fill) => self.record_fill(&fill),
            OrderEventAny::Denied(_)
            | OrderEventAny::Rejected(_)
            | OrderEventAny::Canceled(_)
            | OrderEventAny::Expired(_) => Err(anyhow::anyhow!(
                "Native market order {} did not fill: {:?}",
                event.client_order_id(),
                event.event_type(),
            )),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.trace.borrow_mut().error = Some(error.to_string());
        }
    }
});

impl DataActor for ReplayStrategy {
    fn on_start(&mut self) -> anyhow::Result<()> {
        self.subscribe_bars(self.bar_type, None, None);
        self.subscribe_quotes(self.bar_type.instrument_id(), None, None);
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> anyhow::Result<()> {
        let time = epoch_seconds(bar.ts_event.as_u64());
        let preceding_close = self
            .preceding_close
            .get(&time)
            .copied()
            .unwrap_or(time - MINUTE);
        if self.last_completed != Some(preceding_close) {
            self.closes.clear();
            self.previous_relation = None;
        }
        self.last_completed = Some(time);
        let close = price_paise(bar.close)?;
        if self.closes.len() == self.config.slow_period {
            self.closes.pop_front();
        }
        self.closes.push_back(close);
        if self.closes.len() < self.config.slow_period {
            self.trace.borrow_mut().record(
                time,
                skipped(
                    self.config.slow_period,
                    self.closes.len(),
                    "Warming up after replay start or a gap",
                ),
            );
            return Ok(());
        }

        let fast_count = self.config.fast_period as u64;
        let slow_count = self.config.slow_period as u64;
        let fast_sum = self
            .closes
            .iter()
            .rev()
            .take(self.config.fast_period)
            .sum::<u64>();
        let slow_sum = self.closes.iter().sum::<u64>();
        // Compare the exact averages; only their displayed values are rounded to paise.
        let relation = (fast_sum * slow_count).cmp(&(slow_sum * fast_count));
        let previous = self.previous_relation.replace(relation);
        let fast_paise = (fast_sum + fast_count / 2) / fast_count;
        let slow_paise = (slow_sum + slow_count / 2) / slow_count;
        let mut trace = self.trace.borrow_mut();
        let (side, hold_reason) = match (previous, relation, trace.shares) {
            (Some(Ordering::Less | Ordering::Equal), Ordering::Greater, 0) => {
                (Some(ReplaySide::Buy), "")
            }
            (Some(Ordering::Greater | Ordering::Equal), Ordering::Less, 1) => {
                (Some(ReplaySide::Sell), "")
            }
            (None, _, _) => (
                None,
                "First complete lookback establishes the crossover baseline",
            ),
            (_, _, _) => (None, "No crossover that changes this strategy's position"),
        };

        let Some(side) = side else {
            trace.record(
                time,
                ReplayEvent::Hold {
                    fast_paise,
                    slow_paise,
                    reason: hold_reason.to_owned(),
                },
            );
            return Ok(());
        };
        trace.record(
            time,
            ReplayEvent::Signal {
                side,
                fast_paise,
                slow_paise,
            },
        );
        let overnight_open = self.next_session.get(&time).copied();
        let intent = Intent {
            id: format!("SMA-{time}"),
            side,
            due_time: overnight_open.unwrap_or(time),
            overnight: overnight_open.is_some(),
            reserved_paise: if side == ReplaySide::Buy { close } else { 0 },
        };
        let status = if time == self.end_time {
            IntentStatus::CanceledAtCutoff
        } else if !intent.overnight && !self.opens.contains(&time) {
            IntentStatus::MissingOpen
        } else if intent.reserved_paise > trace.cash_paise {
            IntentStatus::InsufficientCash
        } else {
            trace.reserved_paise = intent.reserved_paise;
            if intent.overnight && !self.opens.contains(&intent.due_time) {
                trace.record(
                    intent.due_time + MINUTE,
                    ReplayEvent::OpeningMissed {
                        order_id: intent.id.clone(),
                        scheduled_open_time: intent.due_time,
                    },
                );
            }
            self.pending = Some(intent.clone());
            IntentStatus::Queued
        };
        trace.record(time, intent.event(status));
        Ok(())
    }

    fn on_quote(&mut self, quote: &QuoteTick) -> anyhow::Result<()> {
        let time = epoch_seconds(quote.ts_event.as_u64());
        let price_paise = price_paise(quote.ask_price)?;
        let execution = if time == self.end_time {
            let mut trace = self.trace.borrow_mut();
            trace.cutoff_seen = true;
            if let Some(intent) = self.pending.take() {
                trace.reserved_paise = 0;
                trace.record(time, intent.event(IntentStatus::CanceledAtCutoff));
            }
            ensure!(
                trace.in_flight.is_none(),
                "Market order still active at cutoff"
            );
            if trace.shares == 0 {
                return Ok(());
            }
            Execution {
                intent: Intent {
                    id: format!("CUTOFF-{time}"),
                    side: ReplaySide::Sell,
                    due_time: time,
                    overnight: false,
                    reserved_paise: 0,
                },
                time,
                frame_time: time,
                execution_candle_time: self.last_candle_time,
                price_paise,
                cutoff: true,
            }
        } else {
            let Some(intent) = self.pending.take() else {
                return Ok(());
            };
            ensure!(
                intent.due_time == time || (intent.overnight && intent.due_time < time),
                "Missed the intent's scheduled opening quote"
            );
            Execution {
                // A session's opening quote belongs to an observed trading frame.
                // Its actual execution timestamp stays on the fill.
                frame_time: if intent.overnight {
                    time + MINUTE
                } else {
                    time
                },
                intent,
                time,
                execution_candle_time: time,
                price_paise,
                cutoff: false,
            }
        };
        self.submit_checked(execution, quote.instrument_id)
    }
}

impl ReplayStrategy {
    fn submit_checked(
        &mut self,
        execution: Execution,
        instrument: InstrumentId,
    ) -> anyhow::Result<()> {
        let mut trace = self.trace.borrow_mut();
        ensure!(
            trace.in_flight.is_none(),
            "Only one market order can be active"
        );
        trace.reserved_paise = 0;
        if execution.intent.side == ReplaySide::Buy {
            ensure!(trace.shares == 0, "Strategy already owns a share");
            if execution.price_paise > trace.cash_paise {
                trace.record(
                    execution.frame_time,
                    execution.intent.event(IntentStatus::InsufficientCash),
                );
                return Ok(());
            }
        } else {
            ensure!(
                trace.shares == 1,
                "Strategy does not own the share it would sell"
            );
        }

        let order = self.order().market(
            instrument,
            execution.intent.side.into(),
            Quantity::from(1),
            Some(TimeInForce::Ioc),
            None,
            None,
            None,
            None,
            None,
            Some(ClientOrderId::from(execution.intent.id.as_str())),
        );
        let status = if execution.cutoff {
            IntentStatus::LiquidatingAtCutoff
        } else {
            IntentStatus::Submitted
        };
        trace.record(execution.frame_time, execution.intent.event(status));
        trace.in_flight = Some(execution);
        drop(trace);
        self.submit_order(order, None, None, None)
    }

    fn record_fill(&self, fill: &OrderFilled) -> anyhow::Result<()> {
        let mut trace = self.trace.borrow_mut();
        let execution = trace.in_flight.take().context("Unexpected native fill")?;
        let (time, price_paise) = (
            epoch_seconds(fill.ts_event.as_u64()),
            price_paise(fill.last_px)?,
        );
        ensure!(
            time == execution.time
                && price_paise == execution.price_paise
                && fill.client_order_id.as_str() == execution.intent.id
                && fill.order_side == execution.intent.side.into()
                && fill.last_qty == Quantity::from(1)
                && fill.commission == Some(Money::from("0.00 INR")),
            "Native fill did not match the authorized timing, price, side, size or commission"
        );
        match execution.intent.side {
            ReplaySide::Buy => {
                trace.cash_paise = trace
                    .cash_paise
                    .checked_sub(price_paise)
                    .context("Buy exceeded available cash")?;
                trace.shares = 1;
            }
            ReplaySide::Sell => {
                trace.cash_paise = trace
                    .cash_paise
                    .checked_add(price_paise)
                    .context("Sale overflowed cash")?;
                trace.shares = 0;
            }
        }
        trace.record(
            execution.frame_time,
            ReplayEvent::Fill {
                order_id: execution.intent.id,
                side: execution.intent.side,
                shares: 1,
                price_paise,
                charges_paise: CHARGES_PAISE,
                slippage_paise: SLIPPAGE_PAISE,
                execution_candle_time: execution.execution_candle_time,
                cutoff: execution.cutoff,
            },
        );
        Ok(())
    }
}

fn skipped(required_candles: usize, consecutive_candles: usize, reason: &str) -> ReplayEvent {
    ReplayEvent::Skipped {
        required_candles,
        consecutive_candles,
        reason: reason.to_owned(),
    }
}

fn frames(
    candles: &[ReplayCandle],
    sessions: &[Range<i64>],
    config: ReplayConfig,
    mut events: BTreeMap<i64, FrameTrace>,
) -> anyhow::Result<Vec<ReplayFrame>> {
    let mut cash_paise = INITIAL_CASH_PAISE;
    let mut reserved_paise = 0;
    let mut shares = 0;
    let mut last_close = 0;
    let mut candles = candles.iter().copied().peekable();
    let mut frames = Vec::new();
    let closes = sessions
        .iter()
        .flat_map(|session| (session.start + MINUTE..=session.end).step_by(MINUTE as usize));
    for time in closes {
        let candle = candles.next_if(|candle| candle.time == time - MINUTE);
        let mut frame = events.remove(&time).unwrap_or_default();
        if let Some(candle) = candle {
            last_close = candle.close_paise;
        } else {
            frame.events.insert(
                0,
                skipped(config.slow_period, 0, "One-minute candle is missing"),
            );
        }
        if let Some(balance) = frame.balance {
            (cash_paise, reserved_paise, shares) = balance;
        }
        frames.push(ReplayFrame {
            time,
            candle,
            events: frame.events,
            cash_paise,
            spendable_cash_paise: cash_paise - reserved_paise,
            shares,
            equity_paise: cash_paise + last_close * shares,
        });
    }
    ensure!(
        events.is_empty(),
        "Native events fell outside the replay frames"
    );
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_767_151_500;
    const CONFIG: ReplayConfig = ReplayConfig {
        fast_period: 1,
        slow_period: 2,
    };

    fn candle(minute: i64, open: u64, close: u64) -> ReplayCandle {
        ReplayCandle {
            time: START + minute * MINUTE,
            open_paise: open,
            high_paise: open.max(close),
            low_paise: open.min(close),
            close_paise: close,
            volume: 100,
        }
    }

    fn crossover() -> Vec<ReplayCandle> {
        vec![candle(0, 100, 100), candle(1, 100, 90), candle(2, 100, 110)]
    }

    #[test]
    fn native_next_open_and_cutoff_across_a_tail_gap() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 150, 180));
        let end = START + 6 * MINUTE;
        let frames = run_replay(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;

        assert!(matches!(
            &frames[2].events[..],
            [
                ReplayEvent::Signal {
                    side: ReplaySide::Buy,
                    ..
                },
                ReplayEvent::Intent {
                    status: IntentStatus::Queued,
                    ..
                },
                ReplayEvent::Intent {
                    status: IntentStatus::Submitted,
                    ..
                },
                ReplayEvent::Fill {
                    price_paise: 150,
                    cutoff: false,
                    ..
                },
            ]
        ));
        assert_eq!(frames[2].candle.unwrap().close_paise, 110);
        assert_eq!(frames[2].cash_paise, INITIAL_CASH_PAISE - 150);
        assert_eq!(frames[4].shares, 1);
        assert!(matches!(
            &frames[5].events[..],
            [
                ReplayEvent::Skipped { .. },
                ReplayEvent::Intent {
                    status: IntentStatus::LiquidatingAtCutoff,
                    ..
                },
                ReplayEvent::Fill {
                    price_paise: 180,
                    cutoff: true,
                    ..
                },
            ]
        ));
        assert_eq!(frames[5].time, end);
        assert_eq!(frames[5].shares, 0);
        assert_eq!(frames[5].cash_paise, INITIAL_CASH_PAISE + 30);

        // Later OHLC changes cannot alter the frames that only have access to its open.
        candles[3] = candle(3, 150, 190);
        assert_eq!(
            &frames[..3],
            &run_replay(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?[..3]
        );
        Ok(())
    }

    #[test]
    fn open_reprice_and_missing_open_and_cutoff_stay_unfilled() -> anyhow::Result<()> {
        let mut candles = crossover();
        let cutoff = run_replay(
            InstrumentId::from("INFY.NSE"),
            &candles,
            START,
            START + 3 * MINUTE,
            CONFIG,
        )?;
        assert!(matches!(
            cutoff[2].events.last(),
            Some(ReplayEvent::Intent {
                status: IntentStatus::CanceledAtCutoff,
                ..
            })
        ));

        candles.push(candle(4, 100, 110));
        let end = START + 5 * MINUTE;
        let gap = run_replay(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;
        assert!(matches!(
            gap[2].events.last(),
            Some(ReplayEvent::Intent {
                status: IntentStatus::MissingOpen,
                ..
            })
        ));
        assert!(matches!(
            gap[4].events.last(),
            Some(ReplayEvent::Skipped {
                consecutive_candles: 1,
                ..
            })
        ));

        candles.insert(3, candle(3, INITIAL_CASH_PAISE + 1, 120));
        let over_budget = run_replay(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;
        assert!(matches!(
            over_budget[2].events.last(),
            Some(ReplayEvent::Intent {
                status: IntentStatus::InsufficientCash,
                ..
            })
        ));
        assert!(over_budget.iter().all(|frame| {
            frame.cash_paise == INITIAL_CASH_PAISE
                && frame.shares == 0
                && frame
                    .events
                    .iter()
                    .all(|event| !matches!(event, ReplayEvent::Fill { .. }))
        }));
        Ok(())
    }
}
