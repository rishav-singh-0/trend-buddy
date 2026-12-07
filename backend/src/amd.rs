use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use anyhow::{Context, Result, ensure};
use axum::{Json, http::StatusCode};
use chrono::{DateTime, Timelike, Utc};
use chrono_tz::America::New_York;
use nautilus_backtest::{
    config::{BacktestEngineConfig, SimulatedVenueConfig},
    engine::BacktestEngine,
};
use nautilus_common::actor::DataActor;
use nautilus_execution::models::fee::{FeeModelAny, MakerTakerFeeModel};
use nautilus_model::{
    data::{Bar, BarSpecification, BarType, Data},
    enums::{
        AccountType, AggregationSource, BarAggregation, BookType, OmsType, OrderSide, OrderType,
        PriceType, TimeInForce,
    },
    events::PositionClosed,
    identifiers::{ClientOrderId, InstrumentId, Symbol, Venue},
    instruments::{Equity, InstrumentAny},
    orders::Order,
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyCore},
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

const STARTING_CASH: f64 = 100_000.0;
const RISK_FRACTION: f64 = 0.01;
const STOP_BUFFER: f64 = 0.0005;
const TARGET_EXTENSION: f64 = 2.0;
const OPEN: u32 = 10 * 60;
const ENTRY_END: u32 = 11 * 60 + 30;
const SECOND_NS: u64 = 1_000_000_000;
const SAMPLE_START: u64 = 1_796_223_600; // 10:00 EST on 2 December 2026.
static REPLAY_SLOT: Semaphore = Semaphore::const_new(1);

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candle {
    time: u64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: u32,
}

#[derive(Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Sample,
    History {
        symbol: String,
        five_minute: Vec<Candle>,
        hourly: Vec<Candle>,
    },
}

#[derive(Debug, Serialize)]
pub struct Replay {
    synthetic: bool,
    starting_cash: f64,
    realized_pnl: f64,
    entries: Vec<Entry>,
    trades: Vec<Trade>,
}

#[derive(Debug, Serialize)]
struct Entry {
    signal_time: u64,
    direction: &'static str,
    shares: f64,
    limit: f64,
    stop: f64,
    target: f64,
    order_status: String,
    #[serde(skip)]
    order_id: ClientOrderId,
}

#[derive(Debug, Serialize)]
struct Trade {
    direction: &'static str,
    entry_time: u64,
    exit_time: u64,
    shares: f64,
    entry_price: String,
    exit_price: String,
    reason: &'static str,
    pnl: f64,
}

pub async fn replay(Json(request): Json<Request>) -> Result<Json<Replay>, (StatusCode, String)> {
    let permit = REPLAY_SLOT.try_acquire().map_err(|_| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Another AMD replay is running. Try again shortly.".into(),
        )
    })?;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let (five_minute, hourly, synthetic) = match request {
            Request::Sample => {
                let (five_minute, hourly) = sample_history();
                (five_minute, hourly, true)
            }
            Request::History {
                symbol,
                five_minute,
                hourly,
            } => {
                if symbol != "SPY" {
                    return Err((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "The AMD research replay expects SPY candles.".into(),
                    ));
                }
                (five_minute, hourly, false)
            }
        };
        let contexts = prepare(&five_minute, &hourly)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
        run(contexts, synthetic).map_err(|error| {
            eprintln!("AMD backtest failed: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "The NautilusTrader replay failed.".into(),
            )
        })
    })
    .await;
    match result {
        Ok(result) => result.map(Json),
        Err(error) => {
            eprintln!("AMD backtest task failed: {error}");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "The NautilusTrader replay stopped unexpectedly.".into(),
            ))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bias {
    Long,
    Short,
    Neutral,
}

impl Bias {
    fn direction(self) -> &'static str {
        match self {
            Self::Long => "Long",
            Self::Short => "Short",
            Self::Neutral => "Neutral",
        }
    }
}

#[derive(Debug)]
struct ReplayCandle {
    candle: Candle,
    minute: u32,
    bias: Bias,
    first: bool,
    last: bool,
}

fn validate(candles: &[Candle], name: &str, min: usize, max: usize) -> Result<()> {
    ensure!(
        (min..=max).contains(&candles.len()),
        "{name} requires {min}–{max} candles."
    );
    ensure!(
        candles.windows(2).all(|pair| pair[0].time < pair[1].time),
        "{name} candle starts must be in strictly increasing order."
    );
    for (index, candle) in candles.iter().enumerate() {
        ensure!(
            candle.time > 0 && candle.time <= 4_102_444_800 && candle.time % 60 == 0,
            "{name} candle {} needs a whole-minute Unix timestamp in seconds before 2100.",
            index + 1
        );
        ensure!(
            [candle.open, candle.high, candle.low, candle.close]
                .iter()
                .all(|price| (0.01..=100_000.0).contains(price))
                && candle.low <= candle.open.min(candle.close)
                && candle.high >= candle.open.max(candle.close),
            "{name} candle {} has invalid OHLC prices.",
            index + 1
        );
    }
    Ok(())
}

fn prepare(five_minute: &[Candle], hourly: &[Candle]) -> Result<VecDeque<ReplayCandle>> {
    validate(five_minute, "Five-minute history", 1, 12_000)?;
    validate(hourly, "Hourly history", 6, 8_000)?;
    ensure!(
        hourly
            .windows(2)
            .all(|bars| (bars[1].time - bars[0].time) % 3600 == 0),
        "Hourly candles must use a consistent one-hour start grid."
    );
    ensure!(
        hourly[5].time <= five_minute[0].time,
        "Include at least six hourly candle starts by the first five-minute candle for bias warm-up."
    );

    // As in the reference, a bias computed for one hourly bar becomes available at
    // the next observed hourly start. Equal timestamps use the now-available bias.
    let mut ema = hourly[0].close;
    let biases: Vec<_> = hourly
        .iter()
        .enumerate()
        .map(|(index, bar)| {
            ema += (bar.close - ema) * (2.0 / 21.0);
            if index < 5 {
                return Bias::Neutral;
            }
            let preceding = &hourly[index - 5..index];
            let high = preceding
                .iter()
                .map(|bar| bar.high)
                .fold(f64::NEG_INFINITY, f64::max);
            let low = preceding
                .iter()
                .map(|bar| bar.low)
                .fold(f64::INFINITY, f64::min);
            if bar.close > ema && (bar.high > high || bar.low > low) {
                Bias::Long
            } else if bar.close < ema && (bar.high < high || bar.low < low) {
                Bias::Short
            } else {
                Bias::Neutral
            }
        })
        .collect();

    let mut contexts: VecDeque<ReplayCandle> = VecDeque::new();
    let mut previous_day = None;
    let mut observed_hours = 0;
    for &candle in five_minute {
        let local = DateTime::<Utc>::from_timestamp(candle.time as i64, 0)
            .context("Invalid candle timestamp.")?
            .with_timezone(&New_York);
        let minute = local.hour() * 60 + local.minute();
        ensure!(
            (570..=955).contains(&minute) && minute % 5 == 0,
            "Five-minute candles must start on the regular New York session grid from 09:30 through 15:55."
        );
        let day = local.date_naive();
        let first = Some(day) != previous_day;
        if first && let Some(previous) = contexts.back_mut() {
            previous.last = true;
        }
        previous_day = Some(day);

        while hourly
            .get(observed_hours)
            .is_some_and(|hour| hour.time <= candle.time)
        {
            observed_hours += 1;
        }
        let bias = observed_hours
            .checked_sub(2)
            .map_or(Bias::Neutral, |index| biases[index]);
        contexts.push_back(ReplayCandle {
            candle,
            minute,
            bias,
            first,
            last: false,
        });
    }
    contexts
        .back_mut()
        .context("Missing five-minute candles.")?
        .last = true;
    Ok(contexts)
}

#[derive(Debug, Default)]
struct Session {
    bias: Option<Bias>,
    window: Vec<Candle>,
    extreme: Option<f64>,
    submitted: bool,
    stop_id: Option<ClientOrderId>,
    target_id: Option<ClientOrderId>,
}

#[derive(Debug)]
struct Amd {
    core: StrategyCore,
    bar_type: BarType,
    candles: VecDeque<ReplayCandle>,
    session: Session,
    report: Rc<RefCell<Replay>>,
}

impl Amd {
    fn setup(&mut self, context: &ReplayCandle) -> Option<(f64, f64, f64)> {
        let session = &mut self.session;
        let candle = context.candle;
        if context.minute == OPEN {
            session.bias = Some(context.bias);
        }
        let bias = session.bias.filter(|bias| *bias != Bias::Neutral)?;
        if !(OPEN..ENTRY_END - 5).contains(&context.minute) || session.submitted {
            return None;
        }
        session.window.push(candle);
        if session.window.len() < 4 || session.window[2].time - session.window[0].time != 600 {
            return None;
        }

        let range = &session.window[..3];
        let high = range
            .iter()
            .map(|bar| bar.high)
            .fold(f64::NEG_INFINITY, f64::max);
        let low = range
            .iter()
            .map(|bar| bar.low)
            .fold(f64::INFINITY, f64::min);
        if high <= low {
            return None;
        }
        let older = session.window[session.window.len() - 3];
        let (swept, extreme, gap, limit, stop, target) = match bias {
            Bias::Long => {
                let extreme = session
                    .extreme
                    .map_or(candle.low, |old| old.min(candle.low));
                (
                    candle.low < low,
                    extreme,
                    candle.low > older.high && candle.close > candle.open,
                    candle.low,
                    extreme * (1.0 - STOP_BUFFER),
                    high + TARGET_EXTENSION * (high - extreme),
                )
            }
            Bias::Short => {
                let extreme = session
                    .extreme
                    .map_or(candle.high, |old| old.max(candle.high));
                (
                    candle.high > high,
                    extreme,
                    candle.high < older.low && candle.close < candle.open,
                    candle.high,
                    extreme * (1.0 + STOP_BUFFER),
                    low - TARGET_EXTENSION * (extreme - low),
                )
            }
            Bias::Neutral => return None,
        };
        let previously_swept = session.extreme.is_some();
        if swept || previously_swept {
            session.extreme = Some(extreme);
        }
        (previously_swept && gap && candle.time - older.time == 600)
            .then_some((limit, stop, target))
    }

    fn enter(&mut self, context: &ReplayCandle, limit: f64, stop: f64, target: f64) -> Result<()> {
        let bias = self.session.bias.context("Missing locked session bias.")?;
        let side = if bias == Bias::Long {
            OrderSide::Buy
        } else {
            OrderSide::Sell
        };
        let (limit, stop, target) = (
            Price::new(limit, 2),
            Price::new(stop.max(0.01), 2),
            Price::new(target.max(0.01), 2),
        );
        let (limit_value, stop_value, target_value) =
            (limit.as_f64(), stop.as_f64(), target.as_f64());
        let valid = match bias {
            Bias::Long => stop_value < limit_value && limit_value < target_value,
            Bias::Short => target_value < limit_value && limit_value < stop_value,
            Bias::Neutral => false,
        };
        self.session.submitted = true;
        if !valid {
            return Ok(());
        }
        let equity = STARTING_CASH + self.report.borrow().realized_pnl;
        let shares = (equity * RISK_FRACTION / (limit_value - stop_value).abs())
            .min(equity / limit_value)
            .floor();
        if shares < 1.0 {
            return Ok(());
        }

        // The final 11:25 candle can fill through its close. The entry expires before later bars.
        let cutoff =
            (context.candle.time + u64::from((ENTRY_END - context.minute) * 60)) * SECOND_NS + 1;
        let orders = self
            .order()
            .bracket()
            .instrument_id(self.bar_type.instrument_id())
            .order_side(side)
            .quantity(Quantity::new(shares, 0))
            .entry_order_type(OrderType::Limit)
            .entry_price(limit)
            .time_in_force(TimeInForce::Gtd)
            .expire_time(cutoff.into())
            .tp_price(target)
            .tp_post_only(false)
            .sl_trigger_price(stop)
            .call();
        let order_id = orders[0].client_order_id();
        self.session.stop_id = Some(orders[1].client_order_id());
        self.session.target_id = Some(orders[2].client_order_id());
        self.submit_order_list(orders, None, None, None)?;
        self.report.borrow_mut().entries.push(Entry {
            signal_time: context.candle.time + 300,
            direction: bias.direction(),
            shares,
            limit: limit_value,
            stop: stop_value,
            target: target_value,
            order_status: String::new(),
            order_id,
        });
        Ok(())
    }
}

nautilus_strategy!(Amd, {
    fn on_position_closed(&mut self, event: PositionClosed) {
        let Some(pnl) = event.realized_pnl else {
            return;
        };
        let reason = match event.closing_order_id {
            Some(id) if Some(id) == self.session.stop_id => "Stop loss",
            Some(id) if Some(id) == self.session.target_id => "Target",
            _ => "Session close",
        };
        let mut report = self.report.borrow_mut();
        report.realized_pnl += pnl.as_f64();
        report.trades.push(Trade {
            direction: if event.entry == OrderSide::Buy {
                "Long"
            } else {
                "Short"
            },
            entry_time: event.ts_opened.as_u64() / SECOND_NS,
            exit_time: event.ts_event.as_u64() / SECOND_NS,
            shares: event.peak_quantity.as_f64(),
            entry_price: event.avg_px_open.to_string(),
            exit_price: event
                .avg_px_close
                .map_or_else(|| event.last_px.to_string(), |price| price.to_string()),
            reason,
            pnl: pnl.as_f64(),
        });
    }
});

impl DataActor for Amd {
    fn on_start(&mut self) -> Result<()> {
        self.subscribe_bars(self.bar_type, None, None);
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> Result<()> {
        let context = self
            .candles
            .pop_front()
            .context("Unexpected replay candle.")?;
        ensure!(
            bar.ts_event.as_u64() == (context.candle.time + 300) * SECOND_NS,
            "Unexpected candle order in AMD replay."
        );
        if context.first {
            self.session = Session::default();
        }
        if context.last {
            let instrument_id = self.bar_type.instrument_id();
            self.cancel_all_orders(instrument_id, None, None, true, None)?;
            return self.close_all_positions(
                instrument_id,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None,
            );
        }
        if let Some((limit, stop, target)) = self.setup(&context) {
            self.enter(&context, limit, stop, target)?;
        }
        Ok(())
    }
}

fn run(contexts: VecDeque<ReplayCandle>, synthetic: bool) -> Result<Replay> {
    let venue = Venue::from("AMD-SIM");
    let symbol = Symbol::from("SPY");
    let instrument_id = InstrumentId::new(symbol, venue);
    let currency = Currency::from("USD");
    let instrument = InstrumentAny::Equity(
        Equity::builder()
            .instrument_id(instrument_id)
            .raw_symbol(symbol)
            .currency(currency)
            .price_precision(2)
            .price_increment(Price::from("0.01"))
            .lot_size(Quantity::from(1))
            .ts_event(0.into())
            .ts_init(0.into())
            .build()?,
    );
    let mut engine = BacktestEngine::new(
        BacktestEngineConfig::builder()
            .bypass_logging(true)
            .run_analysis(false)
            .build(),
    )?;
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Margin)
            .book_type(BookType::L1_MBP)
            .starting_balances(vec![Money::new(STARTING_CASH, currency)])
            .fee_model(FeeModelAny::MakerTaker(MakerTakerFeeModel::zero()).into())
            .bar_execution(true)
            .support_contingent_orders(true)
            .support_gtd_orders(true)
            .build()?,
    )?;
    engine.add_instrument(&instrument)?;

    let bar_type = BarType::new(
        instrument_id,
        BarSpecification::new(5, BarAggregation::Minute, PriceType::Last),
        AggregationSource::External,
    );
    let data = contexts
        .iter()
        .map(|context| {
            let candle = context.candle;
            let close = ((candle.time + 300) * SECOND_NS).into();
            Data::Bar(Bar::new(
                bar_type,
                Price::new(candle.open, 2),
                Price::new(candle.high, 2),
                Price::new(candle.low, 2),
                Price::new(candle.close, 2),
                Quantity::from(candle.volume),
                close,
                close,
            ))
        })
        .collect();
    let report = Rc::new(RefCell::new(Replay {
        synthetic,
        starting_cash: STARTING_CASH,
        realized_pnl: 0.0,
        entries: Vec::new(),
        trades: Vec::new(),
    }));
    let result = (|| -> Result<()> {
        engine.add_strategy(Amd {
            core: StrategyCore::new(Default::default()),
            bar_type,
            candles: contexts,
            session: Session::default(),
            report: Rc::clone(&report),
        })?;
        engine.add_data(data, None, true, true)?;
        engine.run(None, None, None, false)?;

        let cache = engine.kernel().cache();
        let cache = cache.borrow();
        ensure!(
            cache.positions_open_count(None, Some(&instrument_id), None, None, None) == 0,
            "AMD replay ended with an open position."
        );
        for entry in &mut report.borrow_mut().entries {
            let order = cache
                .order(&entry.order_id)
                .context("Missing AMD entry order.")?;
            entry.order_status = order.status().to_string();
        }
        Ok(())
    })();
    engine.dispose();
    result?;
    // The registered strategy can still be retained by the thread-local actor registry.
    let mut report = report.borrow_mut();
    Ok(Replay {
        entries: std::mem::take(&mut report.entries),
        trades: std::mem::take(&mut report.trades),
        ..*report
    })
}

fn sample_history() -> (Vec<Candle>, Vec<Candle>) {
    let (mut five_minute, mut hourly) = fixture();

    let (mut stop, stop_hours) = fixture();
    (stop[7].high, stop[7].low, stop[7].close) = (104.0, 97.0, 98.0);

    let (mut short, mut short_hours) = fixture();
    short[7] = Candle {
        time: short[7].time,
        ..short[6]
    };
    short.truncate(8);
    for bar in short.iter_mut().chain(&mut short_hours) {
        (bar.open, bar.high, bar.low, bar.close) = (
            180.0 - bar.open,
            180.0 - bar.low,
            180.0 - bar.high,
            180.0 - bar.close,
        );
    }

    let (mut expired, expired_hours) = fixture();
    for (index, bar) in expired[6..].iter_mut().enumerate() {
        bar.time = SAMPLE_START + 95 * 60 + index as u64 * 300;
    }

    for (day, bars, hours) in [
        (1, stop, stop_hours),
        (2, short, short_hours),
        (5, expired, expired_hours),
    ] {
        let move_to_session = |bar: Candle| Candle {
            time: bar.time + day * 86_400,
            ..bar
        };
        five_minute.extend(bars.into_iter().map(move_to_session));
        hourly.extend(hours.into_iter().map(move_to_session));
    }
    (five_minute, hourly)
}

fn fixture() -> (Vec<Candle>, Vec<Candle>) {
    let start = SAMPLE_START;
    let five_minute = [
        (100.0, 101.0, 99.0, 100.0),
        (100.0, 101.5, 99.5, 101.0),
        (101.0, 102.0, 100.0, 101.0),
        (101.0, 101.5, 98.0, 100.0),
        (100.0, 102.0, 99.5, 101.5),
        (102.25, 104.0, 102.25, 103.5),
        (103.5, 104.0, 102.0, 103.0),
        (103.0, 111.0, 103.0, 110.0),
        (110.0, 111.0, 109.0, 110.0),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (open, high, low, close))| Candle {
        time: start + index as u64 * 300,
        open,
        high,
        low,
        close,
        volume: 100_000,
    })
    .collect();
    let hourly = (0..=6)
        .map(|index| {
            let close = 90.0 + index as f64;
            Candle {
                time: start - (6 - index) * 3600,
                open: close,
                high: close + 1.0,
                low: close - 1.0,
                close,
                volume: 100_000,
            }
        })
        .collect();
    (five_minute, hourly)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_spans_four_sessions_with_distinct_outcomes() -> Result<()> {
        let (five_minute, hourly) = sample_history();
        let report = run(prepare(&five_minute, &hourly)?, true)?;
        let entries: Vec<_> = report
            .entries
            .iter()
            .map(|entry| (entry.direction, entry.order_status.as_str()))
            .collect();
        assert_eq!(
            entries,
            [
                ("Long", "FILLED"),
                ("Long", "FILLED"),
                ("Short", "FILLED"),
                ("Long", "EXPIRED")
            ]
        );
        let exits: Vec<_> = report.trades.iter().map(|trade| trade.reason).collect();
        assert_eq!(exits, ["Target", "Stop loss", "Session close"]);
        Ok(())
    }

    #[test]
    fn synthetic_gap_retests_and_exits_through_nautilus() -> Result<()> {
        let (five_minute, hourly) = fixture();
        let report = run(prepare(&five_minute, &hourly)?, true)?;
        let [entry] = report.entries.as_slice() else {
            anyhow::bail!("Unexpected entries: {:?}", report.entries);
        };
        assert_eq!(entry.direction, "Long");
        assert_eq!(entry.limit, 102.25);
        assert_eq!(entry.target, 110.0);
        assert_eq!(entry.order_status, "FILLED");
        let [trade] = report.trades.as_slice() else {
            anyhow::bail!("Unexpected trades: {:?}", report.trades);
        };
        assert_eq!(trade.reason, "Target");
        assert_eq!(trade.exit_price.parse::<f64>()?, 110.0);
        assert!(trade.entry_time > entry.signal_time);
        assert_eq!(trade.pnl, 1_798.0);
        Ok(())
    }

    #[test]
    fn short_gap_closes_remaining_position_at_session_end() -> Result<()> {
        let (mut five_minute, mut hourly) = fixture();
        five_minute.truncate(7);
        let mut last = five_minute[6];
        last.time += 300;
        last.low = 102.50;
        five_minute.push(last);
        for bar in five_minute.iter_mut().chain(&mut hourly) {
            (bar.open, bar.high, bar.low, bar.close) = (
                200.0 - bar.open,
                200.0 - bar.low,
                200.0 - bar.high,
                200.0 - bar.close,
            );
        }
        let report = run(prepare(&five_minute, &hourly)?, true)?;
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].direction, "Short");
        assert_eq!(report.entries[0].order_status, "FILLED");
        assert_eq!(report.trades.len(), 1);
        let trade = &report.trades[0];
        assert_eq!(trade.reason, "Session close");
        assert_eq!(trade.exit_price.parse::<f64>()?, 97.0);
        assert!(trade.pnl > 0.0);
        Ok(())
    }

    #[test]
    fn entry_cannot_fill_after_the_setup_window() -> Result<()> {
        let (mut five_minute, hourly) = fixture();
        for (index, bar) in five_minute[6..].iter_mut().enumerate() {
            bar.time = SAMPLE_START + 95 * 60 + index as u64 * 300;
        }
        let report = run(prepare(&five_minute, &hourly)?, true)?;
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].order_status, "EXPIRED");
        assert!(report.trades.is_empty());
        Ok(())
    }

    #[test]
    fn stop_order_closes_the_bracket_at_a_loss() -> Result<()> {
        let (mut five_minute, hourly) = fixture();
        let stop_bar = &mut five_minute[7];
        (stop_bar.high, stop_bar.low, stop_bar.close) = (104.0, 97.0, 98.0);
        let report = run(prepare(&five_minute, &hourly)?, true)?;
        assert_eq!(report.trades.len(), 1);
        assert_eq!(report.trades[0].reason, "Stop loss");
        assert!(report.realized_pnl < 0.0);
        Ok(())
    }
}
