//! Replay scheduled NSE closes and execute resulting intents against simulated opening quotes.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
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
    fee::{FeeModel, FeeModelHandle, FixedFeeModel, MakerTakerFeeModel},
    fill::{DefaultFillModel, FillModelHandle},
};
use nautilus_model::{
    accounts::Account,
    data::{Bar, BarSpecification, BarType, Data, QuoteTick},
    enums::{
        AccountType, AggregationSource, BarAggregation, BookType, OmsType, OrderSide, PriceType,
        TimeInForce,
    },
    events::order::{any::OrderEventAny, filled::OrderFilled},
    identifiers::{ClientOrderId, InstrumentId, StrategyId},
    instruments::{Equity, Instrument, InstrumentAny},
    orders::{Order, OrderAny},
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};
use sma_crossover::backtest::Crossover;
use trend_buddy_strategy_core::scheduled_close::{CloseDecision, CloseRun, Side};

#[path = "native_costs.rs"]
pub(crate) mod native_costs;

use native_costs::{BrokerLedger, BrokerQuote, CashEquityTariff};

use trend_buddy_strategy_core::replay::*;

#[cfg(test)]
use trend_buddy_strategy_core::replay::NativeChargeBreakdown;
#[cfg(test)]
const INITIAL_CASH_PAISE: u64 = 1_000_000;
const MINUTE: i64 = 60;
const MAX_LOOKBACK_MINUTES: usize = 375;

pub fn validate_candles(costs: NativeCosts, candles: &[NativeCandle]) -> anyhow::Result<()> {
    costs.validate()?;
    for reference in candles
        .iter()
        .map(|candle| candle.open_paise)
        .chain(candles.last().map(|candle| candle.close_paise))
    {
        let (_, ask) = costs.bid_ask(reference)?;
        price(ask)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
#[cfg(test)]
pub struct NativeConfig {
    pub fast_period: usize,
    pub slow_period: usize,
}

#[cfg(test)]
impl Default for NativeConfig {
    fn default() -> Self {
        Self {
            fast_period: 2,
            slow_period: 5,
        }
    }
}

#[cfg(test)]
impl NativeConfig {
    fn run(self) -> CloseRun {
        let strategy = crate::strategies::scheduled_backtests()
            .find(|item| item.definition.id == crate::strategies::SMA)
            .unwrap();
        let parameters =
            serde_json::json!({"fastPeriod": self.fast_period, "slowPeriod": self.slow_period});
        (strategy.configure)(parameters.as_object().unwrap())
    }
}

fn order_side(side: NativeSide) -> OrderSide {
    match side {
        NativeSide::Buy => OrderSide::Buy,
        NativeSide::Sell => OrderSide::Sell,
    }
}

fn trading_date(time: i64) -> i64 {
    (time + 330 * MINUTE).div_euclid(24 * 60 * MINUTE)
}

pub fn validate_schedule(
    candles: &[NativeCandle],
    sessions: &[Range<i64>],
    lookback: usize,
) -> anyhow::Result<()> {
    ensure!(
        !sessions.is_empty(),
        "Native must contain a scheduled session"
    );
    let mut previous_end = None;
    for session in sessions {
        ensure!(
            session.start >= 0 && session.start % MINUTE == 0 && session.end % MINUTE == 0,
            "Native bounds must be aligned to whole minutes"
        );
        timestamp(session.end)?;
        ensure!(
            session.end > session.start && previous_end.is_none_or(|end| session.start > end),
            "Native sessions must be nonempty and in ascending order"
        );
        previous_end = Some(session.end);
    }
    ensure!(
        (1..=MAX_LOOKBACK_MINUTES).contains(&lookback),
        "Lookback is outside the supported range"
    );
    let mut windows = sessions.iter().peekable();
    let mut previous_time = None;
    for candle in candles {
        ensure!(
            candle.time % MINUTE == 0
                && previous_time.is_none_or(|previous| candle.time > previous),
            "Candles must be in ascending minute order within the backtest"
        );
        while windows
            .peek()
            .is_some_and(|window| candle.time >= window.end)
        {
            windows.next();
        }
        ensure!(
            windows
                .peek()
                .is_some_and(|window| window.contains(&candle.time)),
            "Candle at {} is outside the scheduled trading windows",
            chrono::DateTime::from_timestamp(candle.time, 0)
                .map_or_else(|| candle.time.to_string(), |time| time.to_rfc3339())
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

#[cfg(test)]
pub(crate) fn run_backtest(
    instrument_id: InstrumentId,
    candles: &[NativeCandle],
    start_time: i64,
    end_time: i64,
    config: NativeConfig,
) -> anyhow::Result<Vec<NativeFrame>> {
    run_scheduled_backtest(instrument_id, candles, &[start_time..end_time], config)
}

/// Produce a frame for each scheduled candle close. At a shared boundary the
/// candle decision precedes the next open's execution. The cutoff frame includes liquidation.
#[cfg(test)]
fn run_scheduled_backtest(
    instrument_id: InstrumentId,
    candles: &[NativeCandle],
    sessions: &[Range<i64>],
    config: NativeConfig,
) -> anyhow::Result<Vec<NativeFrame>> {
    run_scheduled_backtest_with_costs(
        instrument_id,
        candles,
        sessions,
        config,
        NativeCosts::default(),
    )
}

#[cfg(test)]
fn run_scheduled_backtest_with_costs(
    instrument_id: InstrumentId,
    candles: &[NativeCandle],
    sessions: &[Range<i64>],
    config: NativeConfig,
    costs: NativeCosts,
) -> anyhow::Result<Vec<NativeFrame>> {
    run_inputs(
        &[ReplayStock {
            instrument: instrument_id,
            candles,
            sessions,
            signal_bars: None,
            warmup: &[],
        }],
        config.run(),
        "SMA",
        false,
        OpeningFramePlacement::ByIntent,
        costs,
        INITIAL_CASH_PAISE,
    )
}

#[derive(Clone, Copy, Debug)]
enum OpeningFramePlacement {
    #[cfg(test)]
    ByIntent,
    BySession,
}

/// Evaluate stocks in the supplied order before processing each scheduled opening batch.
#[cfg(test)]
fn run_stock_pool(
    inputs: &[(InstrumentId, &[NativeCandle])],
    sessions: &[Range<i64>],
    config: NativeConfig,
    opening_frame: OpeningFramePlacement,
) -> anyhow::Result<Vec<NativeFrame>> {
    run_stock_pool_with_costs(
        inputs,
        sessions,
        config,
        opening_frame,
        NativeCosts::default(),
    )
}

#[cfg(test)]
fn run_stock_pool_with_costs(
    inputs: &[(InstrumentId, &[NativeCandle])],
    sessions: &[Range<i64>],
    config: NativeConfig,
    opening_frame: OpeningFramePlacement,
    costs: NativeCosts,
) -> anyhow::Result<Vec<NativeFrame>> {
    ensure!(
        inputs.len() >= 2,
        "The stock pool must have at least two inputs"
    );
    run_inputs(
        &inputs
            .iter()
            .map(|&(instrument, candles)| ReplayStock {
                instrument,
                candles,
                sessions,
                signal_bars: None,
                warmup: &[],
            })
            .collect::<Vec<_>>(),
        config.run(),
        "SMA",
        true,
        opening_frame,
        costs,
        INITIAL_CASH_PAISE,
    )
}

pub(super) struct ReplayStock<'a> {
    pub instrument: InstrumentId,
    pub candles: &'a [NativeCandle],
    pub sessions: &'a [Range<i64>],
    pub signal_bars: Option<&'a [Vec<Range<i64>>]>,
    pub warmup: &'a [u64],
}

pub(super) fn simulate(
    inputs: &[ReplayStock<'_>],
    run: CloseRun,
    order_tag: &'static str,
    costs: NativeCosts,
    starting_cash: u64,
) -> anyhow::Result<Vec<NativeFrame>> {
    run_inputs(
        inputs,
        run,
        order_tag,
        true,
        OpeningFramePlacement::BySession,
        costs,
        starting_cash,
    )
}

fn run_inputs(
    inputs: &[ReplayStock<'_>],
    run: CloseRun,
    order_tag: &'static str,
    stock_pool: bool,
    opening_frame: OpeningFramePlacement,
    costs: NativeCosts,
    starting_cash: u64,
) -> anyhow::Result<Vec<NativeFrame>> {
    let lookback = run.lookback;
    let venue = inputs[0].instrument.venue;
    let mut instruments = BTreeSet::new();
    for input in inputs {
        ensure!(
            input.instrument.venue == venue && instruments.insert(input.instrument),
            "Stock pool instruments must be distinct and share a venue"
        );
        validate_schedule(input.candles, input.sessions, lookback)?;
        validate_candles(costs, input.candles)?;
    }
    let mut windows = inputs
        .iter()
        .flat_map(|input| input.sessions.iter().cloned())
        .collect::<Vec<_>>();
    windows.sort_by_key(|window| window.start);
    let mut sessions: Vec<Range<i64>> = Vec::new();
    for window in windows {
        if let Some(last) = sessions.last_mut().filter(|last| window.start <= last.end) {
            last.end = last.end.max(window.end);
        } else {
            sessions.push(window);
        }
    }
    let mut engine = BacktestEngine::new(BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    })?;
    let trace = Rc::new(RefCell::new(Trace::new(starting_cash)));
    let fee_model = if costs.broker.is_some() {
        FeeModelHandle::new(BrokerFees(trace.clone()))
    } else if costs.charge_paise == 0 {
        FeeModelHandle::new(MakerTakerFeeModel::zero())
    } else {
        FeeModelHandle::new(FixedFeeModel::new(inr(costs.charge_paise), Some(true))?)
    };
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .bar_execution(false)
            .starting_balances(vec![inr(starting_cash)])
            .fill_model(FillModelHandle::new(DefaultFillModel::new(
                0.0,
                0.0,
                Some(0),
            )?))
            .fee_model(fee_model)
            .build()?,
    )?;
    let mut data = Vec::new();
    let mut states = BTreeMap::new();
    let mut close_batch_sizes = BTreeMap::new();
    for (index, input) in inputs.iter().enumerate() {
        let instrument_id = input.instrument;
        let candles = input.candles;
        let sessions = input.sessions;
        let end_time = sessions.last().expect("validated backtest schedule").end;
        let end_ns = timestamp(end_time)?;
        let Some(last_candle) = candles.last() else {
            continue;
        };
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
        engine.add_instrument(&instrument.into_any())?;
        let bar_type = BarType::new(
            instrument_id,
            BarSpecification::new(1, BarAggregation::Minute, PriceType::Last),
            AggregationSource::External,
        );
        let mut opens = BTreeSet::new();
        for candle in candles {
            let open_ns = timestamp(candle.time)?;
            let close_ns = timestamp(candle.time + MINUTE)?;
            *close_batch_sizes.entry(close_ns).or_insert(0) += 1;
            data.push((
                open_ns,
                true,
                index,
                quote(instrument_id, open_ns, candle.open_paise, costs)?,
            ));
            data.push((
                close_ns,
                false,
                index,
                Data::Bar(Bar::new_checked(
                    bar_type,
                    price(candle.open_paise)?,
                    price(candle.high_paise)?,
                    price(candle.low_paise)?,
                    price(candle.close_paise)?,
                    Quantity::from(candle.volume),
                    close_ns.into(),
                    close_ns.into(),
                )?),
            ));
            opens.insert(candle.time);
        }
        // The final quote executes any forced sale against this stock's last known close.
        data.push((
            end_ns,
            true,
            index,
            quote(instrument_id, end_ns, last_candle.close_paise, costs)?,
        ));
        let mut signal = Crossover::new(run);
        for &close in input.warmup {
            signal.evaluate(close, 0);
        }
        states.insert(
            instrument_id,
            StockState {
                bar_type,
                opens,
                last_candle_time: last_candle.time,
                signal,
                last_completed: (!input.warmup.is_empty() && input.signal_bars.is_none())
                    .then(|| input.sessions[0].start),
                signal_closes: input
                    .signal_bars
                    .map(|bars| super::signal_bars::complete_closes(bars, candles)),
                end_time,
                session_starts: sessions
                    .chunk_by(|left, right| trading_date(left.start) == trading_date(right.start))
                    .map(|day| day[0].start)
                    .collect(),
                next_session: sessions
                    .windows(2)
                    .map(|pair| (pair[0].end, pair[1].start))
                    .collect(),
                previous_session_close: sessions
                    .windows(2)
                    .map(|pair| (pair[1].start, pair[0].end))
                    .collect(),
                pending: None,
            },
        );
    }
    if data.is_empty() {
        return frames(
            inputs,
            &sessions,
            lookback,
            BTreeMap::new(),
            stock_pool,
            starting_cash,
        );
    }
    data.sort_by_key(|&(time, opening, index, _)| (time, opening, index));
    let expected_cutoffs = states.len();
    engine.add_strategy(SmaStrategy {
        core: StrategyCore::new(StrategyConfig {
            strategy_id: Some(StrategyId::from(format!("INFY-{order_tag}").as_str())),
            order_id_tag: Some("001".to_owned()),
            ..Default::default()
        }),
        run,
        order_tag,
        stocks: states,
        close_batch_sizes,
        completed_bars: Vec::with_capacity(inputs.len()),
        stock_pool,
        opening_frame,
        costs,
        trace: Rc::clone(&trace),
    })?;
    engine.add_data(
        data.into_iter().map(|(_, _, _, event)| event).collect(),
        None,
        true,
        true,
    )?;
    engine.run(None, None, None, false)?;

    let mut trace = trace.borrow_mut();
    if let Some(error) = trace.error.take() {
        anyhow::bail!("{error}");
    }
    ensure!(
        trace.cutoff_seen.len() == expected_cutoffs,
        "Native never processed a cutoff quote"
    );
    ensure!(
        trace.in_flight.is_none(),
        "Native ended with an unresolved market order"
    );
    ensure!(
        trace.shares.values().all(|&shares| shares == 0),
        "Native ended with unsettled shares"
    );
    let balance = engine
        .kernel()
        .cache
        .borrow()
        .account_for_venue(&venue)
        .and_then(|account| account.balance_total(Some(Currency::INR())));
    ensure!(
        balance == Some(inr(trace.cash_paise)),
        "Native cash balance differs from recorded backtest cash"
    );
    frames(
        inputs,
        &sessions,
        lookback,
        std::mem::take(&mut trace.events),
        stock_pool,
        starting_cash,
    )
}

fn inr(paise: u64) -> Money {
    Money::from(format!("{}.{:02} INR", paise / 100, paise % 100).as_str())
}

fn timestamp(seconds: i64) -> anyhow::Result<u64> {
    u64::try_from(seconds)?
        .checked_mul(1_000_000_000)
        .context("Native timestamp is outside the native engine's range")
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

fn quote(
    instrument_id: InstrumentId,
    ns: u64,
    paise: u64,
    costs: NativeCosts,
) -> anyhow::Result<Data> {
    let (bid, ask) = costs.bid_ask(paise)?;
    let depth = Quantity::from(2);
    Ok(Data::Quote(QuoteTick::new(
        instrument_id,
        price(bid)?,
        price(ask)?,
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
    shares: BTreeMap<InstrumentId, u64>,
    in_flight: Option<(Execution, QuotedCharges)>,
    broker_charges: BrokerLedger,
    events: BTreeMap<i64, FrameTrace>,
    error: Option<String>,
    cutoff_seen: BTreeSet<InstrumentId>,
}

impl Trace {
    fn new(starting_cash: u64) -> Self {
        Self {
            cash_paise: starting_cash,
            reserved_paise: 0,
            shares: BTreeMap::new(),
            in_flight: None,
            broker_charges: BrokerLedger::default(),
            events: BTreeMap::new(),
            error: None,
            cutoff_seen: BTreeSet::new(),
        }
    }
}

impl Trace {
    fn record(&mut self, instrument: InstrumentId, time: i64, event: NativeEvent) {
        let frame = self.events.entry(time).or_default();
        frame.events.push((instrument, event));
        frame.balance = Some((self.cash_paise, self.reserved_paise));
    }

    fn shares(&self, instrument: InstrumentId) -> u64 {
        self.shares.get(&instrument).copied().unwrap_or_default()
    }

    fn reserve_cash(&mut self, paise: u64) -> bool {
        if paise > self.cash_paise.saturating_sub(self.reserved_paise) {
            return false;
        }
        self.reserved_paise += paise;
        true
    }

    fn release_cash(&mut self, paise: u64) {
        self.reserved_paise -= paise;
    }

    fn settlement_cash(
        &self,
        side: NativeSide,
        price_paise: u64,
        charges_paise: i64,
    ) -> anyhow::Result<Option<u64>> {
        let turnover = i64::try_from(price_paise)?;
        let gross_cash_change = match side {
            NativeSide::Buy => -turnover,
            NativeSide::Sell => turnover,
        };
        let cash_change = gross_cash_change
            .checked_sub(charges_paise)
            .context("Fill cash change overflowed")?;
        Ok(self
            .cash_paise
            .checked_add_signed(cash_change)
            .filter(|cash| {
                side == NativeSide::Sell || *cash >= self.reserved_paise || cash_change >= 0
            }))
    }

    fn settle_fill(
        &mut self,
        side: NativeSide,
        price_paise: u64,
        charges_paise: i64,
    ) -> anyhow::Result<()> {
        let cash = self
            .settlement_cash(side, price_paise, charges_paise)?
            .context("Fill exceeded available cash or overflowed the cash balance")?;
        self.cash_paise = cash;
        Ok(())
    }
}

#[derive(Debug, Default)]
struct FrameTrace {
    events: Vec<(InstrumentId, NativeEvent)>,
    balance: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
struct Intent {
    id: String,
    side: NativeSide,
    due_time: i64,
    overnight: bool,
    reserved_paise: u64,
}

impl Intent {
    fn event(&self, status: IntentStatus) -> NativeEvent {
        NativeEvent::Intent {
            order_id: self.id.clone(),
            side: self.side,
            status,
        }
    }
}

#[derive(Debug)]
struct Execution {
    instrument: InstrumentId,
    intent: Intent,
    time: i64,
    frame_time: i64,
    execution_candle_time: i64,
    price_paise: u64,
    cutoff: bool,
}

#[derive(Debug)]
struct QuotedCharges {
    total_paise: i64,
    broker_charges: Option<BrokerQuote>,
}

impl QuotedCharges {
    fn commission(&self) -> Money {
        let amount = inr(self.total_paise.unsigned_abs());
        if self.total_paise < 0 {
            -amount
        } else {
            amount
        }
    }
}

// The single authorized IOC already has a funded quote. Only a confirmed fill
// commits its ledger changes, including refunds on same-day reclassification.
struct BrokerFees(Rc<RefCell<Trace>>);

impl FeeModel for BrokerFees {
    fn get_commission(
        &self,
        order: &OrderAny,
        fill_quantity: Quantity,
        fill_px: Price,
        _instrument: &InstrumentAny,
        _underlying_px: Option<Price>,
    ) -> anyhow::Result<Money> {
        let trace = self.0.try_borrow()?;
        let (execution, charges) = trace
            .in_flight
            .as_ref()
            .context("Missing broker fee quote")?;
        ensure!(
            order.client_order_id().as_str() == execution.intent.id
                && fill_quantity == Quantity::from(1)
                && price_paise(fill_px)? == execution.price_paise,
            "Native execution differs from funded broker quote"
        );
        Ok(charges.commission())
    }
}

#[derive(Debug)]
struct SmaStrategy {
    core: StrategyCore,
    run: CloseRun,
    order_tag: &'static str,
    stocks: BTreeMap<InstrumentId, StockState>,
    close_batch_sizes: BTreeMap<u64, usize>,
    completed_bars: Vec<Bar>,
    stock_pool: bool,
    opening_frame: OpeningFramePlacement,
    costs: NativeCosts,
    trace: Rc<RefCell<Trace>>,
}

#[derive(Debug)]
struct StockState {
    end_time: i64,
    session_starts: Vec<i64>,
    next_session: BTreeMap<i64, i64>,
    previous_session_close: BTreeMap<i64, i64>,
    bar_type: BarType,
    opens: BTreeSet<i64>,
    last_candle_time: i64,
    signal: Crossover,
    last_completed: Option<i64>,
    signal_closes: Option<BTreeMap<i64, Option<i64>>>,
    pending: Option<Intent>,
}

nautilus_strategy!(SmaStrategy, {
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

impl DataActor for SmaStrategy {
    fn on_start(&mut self) -> anyhow::Result<()> {
        let bar_types: Vec<_> = self.stocks.values().map(|stock| stock.bar_type).collect();
        for bar_type in bar_types {
            self.subscribe_bars(bar_type, None, None);
            self.subscribe_quotes(bar_type.instrument_id(), None, None);
        }
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> anyhow::Result<()> {
        let close = bar.ts_event.as_u64();
        let expected = self
            .close_batch_sizes
            .get(&close)
            .context("Unknown backtest close batch")?;
        self.completed_bars.push(*bar);
        if self.completed_bars.len() == *expected {
            self.close_batch_sizes.remove(&close);
            let mut completed = std::mem::take(&mut self.completed_bars);
            // Every completed input is available before the compiled strategy evaluates this close.
            for bar in &completed {
                self.evaluate_close(bar)?;
            }
            completed.clear();
            self.completed_bars = completed;
        }
        Ok(())
    }

    fn on_quote(&mut self, quote: &QuoteTick) -> anyhow::Result<()> {
        let instrument = quote.instrument_id;
        let stock = self
            .stocks
            .get_mut(&instrument)
            .context("Unknown backtest stock")?;
        let time = epoch_seconds(quote.ts_event.as_u64());
        let execution = if time == stock.end_time {
            let mut trace = self.trace.borrow_mut();
            trace.cutoff_seen.insert(instrument);
            if let Some(intent) = stock.pending.take() {
                trace.release_cash(intent.reserved_paise);
                trace.record(
                    instrument,
                    time,
                    intent.event(IntentStatus::CanceledAtCutoff),
                );
            }
            ensure!(
                trace.in_flight.is_none(),
                "Market order still active at cutoff"
            );
            if trace.shares(instrument) == 0 {
                return Ok(());
            }
            Execution {
                instrument,
                intent: Intent {
                    id: order_id(self.stock_pool, instrument, "CUTOFF", time),
                    side: NativeSide::Sell,
                    due_time: time,
                    overnight: false,
                    reserved_paise: 0,
                },
                time,
                frame_time: time,
                execution_candle_time: stock.last_candle_time,
                price_paise: price_paise(quote.bid_price)?,
                cutoff: true,
            }
        } else {
            let Some(intent) = stock.pending.take() else {
                return Ok(());
            };
            ensure!(
                intent.due_time == time || (intent.overnight && intent.due_time < time),
                "Missed the intent's scheduled opening quote"
            );
            // Session starts have no preceding frame at the quote time. A
            // deferred pool order uses the same frame as other fills at its quote.
            let first_candle_frame = match self.opening_frame {
                #[cfg(test)]
                OpeningFramePlacement::ByIntent => intent.overnight,
                OpeningFramePlacement::BySession => {
                    stock.previous_session_close.contains_key(&time)
                }
            };
            Execution {
                instrument,
                frame_time: if first_candle_frame {
                    time + MINUTE
                } else {
                    time
                },
                price_paise: price_paise(match intent.side {
                    NativeSide::Buy => quote.ask_price,
                    NativeSide::Sell => quote.bid_price,
                })?,
                intent,
                time,
                execution_candle_time: time,
                cutoff: false,
            }
        };
        let result = self.submit_checked(execution);
        if let Err(error) = &result {
            self.trace
                .borrow_mut()
                .error
                .get_or_insert_with(|| error.to_string());
        }
        result
    }
}

impl SmaStrategy {
    fn evaluate_close(&mut self, bar: &Bar) -> anyhow::Result<()> {
        let instrument = bar.bar_type.instrument_id();
        let stock = self
            .stocks
            .get_mut(&instrument)
            .context("Unknown backtest stock")?;
        let time = epoch_seconds(bar.ts_event.as_u64());
        let preceding_close = if let Some(closes) = &stock.signal_closes {
            let Some(previous) = closes.get(&time) else {
                return Ok(());
            };
            *previous
        } else {
            Some(
                stock
                    .previous_session_close
                    .get(&(time - MINUTE))
                    .copied()
                    .filter(|&close| trading_date(close - MINUTE) != trading_date(time - MINUTE))
                    .unwrap_or(time - MINUTE),
            )
        };
        if stock.last_completed != preceding_close {
            stock.signal = Crossover::new(self.run);
        }
        stock.last_completed = Some(time);
        let close = price_paise(bar.close)?;
        let mut trace = self.trace.borrow_mut();
        let (side, metrics) = match stock.signal.evaluate(close, trace.shares(instrument)) {
            CloseDecision::WarmingUp { consecutive } => {
                trace.record(
                    instrument,
                    time,
                    skipped(
                        self.run.lookback,
                        consecutive,
                        "Warming up after backtest start or a gap",
                    ),
                );
                return Ok(());
            }
            CloseDecision::Hold { reason, metrics } => {
                trace.record(
                    instrument,
                    time,
                    NativeEvent::Hold {
                        metrics,
                        reason: reason.to_owned(),
                    },
                );
                return Ok(());
            }
            CloseDecision::Order { side, metrics } => (
                match side {
                    Side::Buy => NativeSide::Buy,
                    Side::Sell => NativeSide::Sell,
                },
                metrics,
            ),
        };
        ensure!(
            trace.shares(instrument) == u64::from(side == NativeSide::Sell),
            "Strategy must buy from flat or sell its one share"
        );
        trace.record(instrument, time, NativeEvent::Signal { side, metrics });
        let overnight_open = stock.next_session.get(&time).copied();
        let due_time = overnight_open.unwrap_or(time);
        let reserved_paise = if side == NativeSide::Buy {
            let estimated_price = close + self.costs.slippage_paise;
            let charges = quote_charges(
                self.costs,
                &stock.session_starts,
                &trace,
                instrument,
                side,
                due_time,
                estimated_price,
            )?;
            // Rebuying a previously sold share can release provisional delivery charges.
            u64::try_from((i64::try_from(estimated_price)? + charges.total_paise).max(0))?
        } else {
            0
        };
        let intent = Intent {
            id: order_id(self.stock_pool, instrument, self.order_tag, time),
            side,
            due_time,
            overnight: overnight_open.is_some(),
            reserved_paise,
        };
        let status = if time == stock.end_time {
            IntentStatus::CanceledAtCutoff
        } else if !intent.overnight && !stock.opens.contains(&time) {
            IntentStatus::MissingOpen
        } else if !trace.reserve_cash(intent.reserved_paise) {
            IntentStatus::InsufficientCash
        } else {
            if intent.overnight && !stock.opens.contains(&intent.due_time) {
                let due_frame = intent.due_time + MINUTE;
                let event = NativeEvent::OpeningMissed {
                    order_id: intent.id.clone(),
                    scheduled_open_time: intent.due_time,
                };
                if self.stock_pool {
                    // The advance notice must not write a stale future account balance.
                    trace
                        .events
                        .entry(due_frame)
                        .or_default()
                        .events
                        .push((instrument, event));
                } else {
                    trace.record(instrument, due_frame, event);
                }
            }
            stock.pending = Some(intent.clone());
            IntentStatus::Queued
        };
        trace.record(instrument, time, intent.event(status));
        Ok(())
    }

    fn submit_checked(&mut self, execution: Execution) -> anyhow::Result<()> {
        let instrument = execution.instrument;
        let mut trace = self.trace.borrow_mut();
        ensure!(
            trace.in_flight.is_none(),
            "Only one market order can be active"
        );
        trace.release_cash(execution.intent.reserved_paise);
        let side = execution.intent.side;
        let stock = self
            .stocks
            .get(&instrument)
            .context("Unknown backtest stock")?;
        ensure!(
            trace.shares(instrument) == u64::from(side == NativeSide::Sell),
            "Strategy holdings do not match the requested order side"
        );
        let charges = quote_charges(
            self.costs,
            &stock.session_starts,
            &trace,
            instrument,
            side,
            execution.time,
            execution.price_paise,
        )?;
        if trace
            .settlement_cash(side, execution.price_paise, charges.total_paise)?
            .is_none()
        {
            ensure!(
                side == NativeSide::Buy,
                "Sale charges exceed available backtest cash"
            );
            trace.record(
                instrument,
                execution.frame_time,
                execution.intent.event(IntentStatus::InsufficientCash),
            );
            return Ok(());
        }

        let order = self.order().market(
            instrument,
            order_side(execution.intent.side),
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
        trace.record(
            instrument,
            execution.frame_time,
            execution.intent.event(status),
        );
        trace.in_flight = Some((execution, charges));
        drop(trace);
        self.submit_order(order, None, None, None)
    }

    fn record_fill(&self, fill: &OrderFilled) -> anyhow::Result<()> {
        let mut trace = self.trace.borrow_mut();
        let (execution, charges) = trace.in_flight.take().context("Unexpected native fill")?;
        let (time, price_paise) = (
            epoch_seconds(fill.ts_event.as_u64()),
            price_paise(fill.last_px)?,
        );
        ensure!(
            time == execution.time
                && fill.instrument_id == execution.instrument
                && price_paise == execution.price_paise
                && fill.client_order_id.as_str() == execution.intent.id
                && fill.order_side == order_side(execution.intent.side)
                && fill.last_qty == Quantity::from(1)
                && fill.commission == Some(charges.commission()),
            "Native fill did not match the authorized timing, price, side, size or commission"
        );
        let charges_paise = charges.total_paise;
        trace.settle_fill(execution.intent.side, price_paise, charges_paise)?;
        let charge_breakdown = charges.broker_charges.map(|quote| {
            let breakdown = quote.breakdown;
            trace.broker_charges.record(execution.instrument, quote);
            breakdown
        });
        trace.shares.insert(
            execution.instrument,
            u64::from(execution.intent.side == NativeSide::Buy),
        );
        trace.record(
            execution.instrument,
            execution.frame_time,
            NativeEvent::Fill {
                order_id: execution.intent.id,
                side: execution.intent.side,
                shares: 1,
                price_paise,
                charges_paise,
                charge_breakdown,
                slippage_paise: self.costs.slippage_paise,
                execution_candle_time: execution.execution_candle_time,
                cutoff: execution.cutoff,
            },
        );
        Ok(())
    }
}

fn quote_charges(
    costs: NativeCosts,
    session_starts: &[i64],
    trace: &Trace,
    instrument: InstrumentId,
    side: NativeSide,
    execution_time: i64,
    price_paise: u64,
) -> anyhow::Result<QuotedCharges> {
    let tariff = match costs.broker {
        Some(NativeBroker::ZerodhaNseCashV1) => Some(CashEquityTariff::Zerodha),
        Some(NativeBroker::GrowwNseCashV1) => Some(CashEquityTariff::Groww),
        _ => None,
    };
    if let Some(tariff) = tariff {
        let session = session_starts.partition_point(|&start| start <= execution_time);
        let quote = trace
            .broker_charges
            .quote(tariff, session, instrument, side, price_paise)?;
        Ok(QuotedCharges {
            total_paise: quote.breakdown.total(),
            broker_charges: Some(quote),
        })
    } else {
        Ok(QuotedCharges {
            total_paise: i64::try_from(costs.fixed_charge(side))?,
            broker_charges: None,
        })
    }
}

fn skipped(required_candles: usize, consecutive_candles: usize, reason: &str) -> NativeEvent {
    NativeEvent::Skipped {
        required_candles,
        consecutive_candles,
        reason: reason.to_owned(),
    }
}

fn order_id(stock_pool: bool, instrument: InstrumentId, kind: &str, time: i64) -> String {
    if stock_pool {
        format!("{kind}-{}-{time}", instrument.symbol)
    } else {
        format!("{kind}-{time}")
    }
}

fn frames(
    inputs: &[ReplayStock<'_>],
    sessions: &[Range<i64>],
    lookback: usize,
    mut events: BTreeMap<i64, FrameTrace>,
    stock_pool: bool,
    starting_cash: u64,
) -> anyhow::Result<Vec<NativeFrame>> {
    let mut cash_paise = starting_cash;
    let mut reserved_paise = 0;
    let mut marks = BTreeMap::new();
    let mut positions = BTreeMap::new();
    let mut candles: Vec<_> = inputs
        .iter()
        .map(|input| input.candles.iter().copied().peekable())
        .collect();
    let mut frames = Vec::new();
    let closes = sessions
        .iter()
        .flat_map(|session| (session.start + MINUTE..=session.end).step_by(MINUTE as usize));
    for time in closes {
        let frame = events.remove(&time).unwrap_or_default();
        if let Some(balance) = frame.balance {
            (cash_paise, reserved_paise) = balance;
        }
        for (instrument, event) in &frame.events {
            if let NativeEvent::Fill { side, .. } = event {
                positions.insert(*instrument, u64::from(*side == NativeSide::Buy));
            }
        }
        let mut missing = Vec::new();
        let stocks: Vec<_> = inputs
            .iter()
            .zip(&mut candles)
            .map(|(input, candles)| {
                let instrument = input.instrument;
                let candle = candles.next_if(|candle| candle.time == time - MINUTE);
                if let Some(candle) = candle {
                    marks.insert(instrument, candle.close_paise);
                } else if input
                    .sessions
                    .get(input.sessions.partition_point(|window| window.end < time))
                    .is_some_and(|window| window.start < time)
                {
                    missing.push((
                        instrument,
                        skipped(lookback, 0, "One-minute candle is missing"),
                    ));
                }
                StockFrame {
                    symbol: instrument.symbol.to_string(),
                    candle,
                    shares: positions.get(&instrument).copied().unwrap_or_default(),
                }
            })
            .collect();
        let events = missing.into_iter().chain(frame.events);
        let shares = stocks.iter().map(|stock| stock.shares).sum();
        let equity_paise = cash_paise
            + positions
                .iter()
                .map(|(instrument, shares)| {
                    marks.get(instrument).copied().unwrap_or_default() * shares
                })
                .sum::<u64>();
        let (candle, events, stock_pool) = if stock_pool {
            (
                None,
                Vec::new(),
                Some(StockPoolFrame {
                    stocks,
                    events: events
                        .map(|(instrument, event)| StockEvent {
                            symbol: instrument.symbol.to_string(),
                            event,
                        })
                        .collect(),
                }),
            )
        } else {
            (
                stocks[0].candle,
                events.map(|(_, event)| event).collect(),
                None,
            )
        };
        frames.push(NativeFrame {
            time,
            candle,
            events,
            cash_paise,
            spendable_cash_paise: cash_paise.saturating_sub(reserved_paise),
            shares,
            equity_paise,
            stock_pool,
        });
    }
    ensure!(
        events.is_empty(),
        "Native events fell outside the backtest frames"
    );
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_767_151_500;
    const CONFIG: NativeConfig = NativeConfig {
        fast_period: 1,
        slow_period: 2,
    };

    fn candle(minute: i64, open: u64, close: u64) -> NativeCandle {
        NativeCandle {
            time: START + minute * MINUTE,
            open_paise: open,
            high_paise: open.max(close),
            low_paise: open.min(close),
            close_paise: close,
            volume: 100,
        }
    }

    fn crossover() -> Vec<NativeCandle> {
        vec![candle(0, 100, 100), candle(1, 100, 90), candle(2, 100, 110)]
    }

    #[test]
    fn equality_holds_until_the_first_strict_cross_even_when_display_values_match()
    -> anyhow::Result<()> {
        let candles: Vec<_> = [101, 100, 100, 101]
            .into_iter()
            .enumerate()
            .map(|(i, price)| candle(i as i64, price, price))
            .collect();
        let frames = run_backtest(
            InstrumentId::from("INFY.NSE"),
            &candles,
            START,
            START + 4 * MINUTE,
            CONFIG,
        )?;
        assert!(
            matches!(&frames[2].events[..], [NativeEvent::Hold { metrics, .. }] if metrics["fastPaise"] == 100 && metrics["slowPaise"] == 100)
        );
        assert!(
            matches!(&frames[3].events[0], NativeEvent::Signal { side: NativeSide::Buy, metrics } if metrics["fastPaise"] == 101 && metrics["slowPaise"] == 101)
        );
        Ok(())
    }

    #[test]
    fn pre_range_closes_seed_sma_without_trading_before_scoring() -> anyhow::Result<()> {
        let sessions = [START..START + 2 * MINUTE];
        let candles = [candle(0, 100, 110), candle(1, 110, 110)];
        let replay = |warmup: &[u64]| {
            run_inputs(
                &[ReplayStock {
                    instrument: InstrumentId::from("INFY.NSE"),
                    candles: &candles,
                    sessions: &sessions,
                    signal_bars: None,
                    warmup,
                }],
                CONFIG.run(),
                "SMA",
                false,
                OpeningFramePlacement::ByIntent,
                NativeCosts::default(),
                INITIAL_CASH_PAISE,
            )
        };
        for warmup in [&[][..], &[90][..]] {
            let frames = replay(warmup)?;
            assert!(frames.iter().all(|frame| frame.shares == 0));
        }
        let frames = replay(&[100, 90])?;
        assert!(frames.iter().all(|frame| frame.time >= START));
        assert!(frames[0].events.iter().any(|event| matches!(
            event,
            NativeEvent::Signal {
                side: NativeSide::Buy,
                ..
            }
        )));
        Ok(())
    }

    #[test]
    fn mixed_session_closes_are_not_reported_as_missing_candles() -> anyhow::Result<()> {
        let early = [START..START + 4 * MINUTE];
        let regular = [START..START + 6 * MINUTE];
        let candles: Vec<_> = (0..6).map(|minute| candle(minute, 100, 100)).collect();
        let inputs = [
            ReplayStock {
                instrument: InstrumentId::from("ASIANPAINT.NSE"),
                candles: &candles[..4],
                sessions: &early,
                signal_bars: None,
                warmup: &[],
            },
            ReplayStock {
                instrument: InstrumentId::from("OTHER.NSE"),
                candles: &candles,
                sessions: &regular,
                signal_bars: None,
                warmup: &[],
            },
        ];
        let frames = simulate(
            &inputs,
            CONFIG.run(),
            "SMA",
            NativeCosts::default(),
            INITIAL_CASH_PAISE,
        )?;
        assert_eq!(frames.len(), 6);
        let final_frame = frames.last().unwrap().stock_pool.as_ref().unwrap();
        assert!(final_frame.stocks[0].candle.is_none());
        assert!(final_frame.stocks[1].candle.is_some());
        assert!(
            !final_frame
                .events
                .iter()
                .any(|event| event.symbol == "ASIANPAINT")
        );
        Ok(())
    }

    #[test]
    fn intraday_sma_uses_completed_bars_and_keeps_minute_fills() -> anyhow::Result<()> {
        use trend_buddy_strategy_core::settings::Timeframe::{FifteenMinutes, FiveMinutes};
        for (timeframe, minutes) in [(FiveMinutes, 5), (FifteenMinutes, 15)] {
            check_intraday_signal_bar(timeframe, minutes)?;
        }
        Ok(())
    }

    fn check_intraday_signal_bar(
        timeframe: trend_buddy_strategy_core::settings::Timeframe,
        minutes: i64,
    ) -> anyhow::Result<()> {
        let sessions = [START..START + 4 * minutes * MINUTE];
        let date = chrono::DateTime::from_timestamp(START, 0)
            .unwrap()
            .date_naive();
        let bars = crate::backtests::signal_bars::schedule(timeframe, &sessions, date, date);
        let candles = (0..4 * minutes)
            .map(|minute| {
                candle(
                    minute,
                    150,
                    [100, 90, 110, 120][(minute / minutes) as usize],
                )
            })
            .collect::<Vec<_>>();
        let run = |candles: &[NativeCandle]| {
            run_inputs(
                &[ReplayStock {
                    instrument: InstrumentId::from("INFY.NSE"),
                    candles,
                    sessions: &sessions,
                    signal_bars: Some(&bars),
                    warmup: &[],
                }],
                CONFIG.run(),
                "SMA",
                false,
                OpeningFramePlacement::ByIntent,
                NativeCosts::default(),
                INITIAL_CASH_PAISE,
            )
        };
        let frames = run(&candles)?;
        let buy = |event: &NativeEvent| {
            matches!(
                event,
                NativeEvent::Fill {
                    side: NativeSide::Buy,
                    ..
                }
            )
        };
        let signal_frame = (3 * minutes - 1) as usize;
        assert!(
            frames[..signal_frame]
                .iter()
                .all(|frame| !frame.events.iter().any(buy))
        );
        assert!(frames[signal_frame].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Buy,
                price_paise: 150,
                ..
            }
        )));
        let mut with_gap = candles;
        with_gap.remove((2 * minutes + 1) as usize);
        let frames = run(&with_gap)?;
        assert!(frames.iter().all(|frame| !frame.events.iter().any(buy)));
        Ok(())
    }

    #[test]
    fn custom_backtest_charges_each_side_and_settles_net_cash() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 1_000, 1_100));
        let frames = run_scheduled_backtest_with_costs(
            InstrumentId::from("INFY.NSE"),
            &candles,
            &[START..START + 4 * MINUTE],
            CONFIG,
            NativeCosts {
                broker: Some(NativeBroker::Custom {
                    buy_charge_paise: 23,
                    sell_charge_paise: 41,
                }),
                slippage_paise: 5,
                ..NativeCosts::default()
            },
        )?;
        assert!(frames[2].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Buy,
                charges_paise: 23,
                price_paise: 1_005,
                ..
            }
        )));
        assert!(frames[3].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Sell,
                charges_paise: 41,
                price_paise: 1_095,
                ..
            }
        )));
        assert_eq!(frames[2].cash_paise, 998_972);
        assert_eq!(frames[3].cash_paise, 1_000_026);
        Ok(())
    }

    #[test]
    fn custom_sale_can_use_available_cash_but_cannot_overdraw() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 997_000, 100));
        let instrument = InstrumentId::from("INFY.NSE");
        let sessions = [START..START + 4 * MINUTE];
        let costs = NativeCosts {
            broker: Some(NativeBroker::Custom {
                buy_charge_paise: 100,
                sell_charge_paise: 1_000,
            }),
            ..NativeCosts::default()
        };
        let frames =
            run_scheduled_backtest_with_costs(instrument, &candles, &sessions, CONFIG, costs)?;
        assert_eq!(frames.last().unwrap().cash_paise, 2_000);
        assert!(frames.last().unwrap().events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Sell,
                price_paise: 100,
                charges_paise: 1_000,
                ..
            }
        )));

        let legacy = NativeCosts {
            charge_paise: 1_000,
            ..NativeCosts::default()
        };
        let error =
            run_scheduled_backtest_with_costs(instrument, &candles, &sessions, CONFIG, legacy)
                .unwrap_err();
        assert_eq!(
            error.to_string(),
            "The fixed charge exceeds simulated sale proceeds"
        );

        candles[3] = candle(3, 999_500, 100);
        let error =
            run_scheduled_backtest_with_costs(instrument, &candles, &sessions, CONFIG, costs)
                .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Sale charges exceed available backtest cash"
        );
        Ok(())
    }

    #[test]
    fn same_fills_settle_each_profile_at_the_buy_and_cutoff() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 900_000, 500_000));
        for (broker, charge_paise, buy_cash, final_cash) in [
            (None, 0, 100_000, 600_000),
            (None, 16, 99_984, 599_968),
            (Some(NativeBroker::ZerodhaNseCashV1), 0, 98_931, 599_225),
            (Some(NativeBroker::GrowwNseCashV1), 0, 97_869, 598_069),
        ] {
            let frames = run_scheduled_backtest_with_costs(
                InstrumentId::from("INFY.NSE"),
                &candles,
                &[START..START + 4 * MINUTE],
                CONFIG,
                NativeCosts {
                    broker,
                    charge_paise,
                    slippage_paise: 0,
                },
            )?;
            assert_eq!(frames[2].cash_paise, buy_cash, "{broker:?}");
            assert_eq!(frames[3].cash_paise, final_cash, "{broker:?}");
        }
        Ok(())
    }

    #[test]
    fn zerodha_same_session_cutoff_reconciles_delivery_buy_to_intraday() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 900_000, 500_000));
        let frames = run_scheduled_backtest_with_costs(
            InstrumentId::from("INFY.NSE"),
            &candles,
            &[START..START + 4 * MINUTE],
            CONFIG,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        assert!(frames[2].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Buy,
                charges_paise: 1_069,
                ..
            }
        )));
        assert!(frames[3].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Sell,
                charges_paise: -294,
                charge_breakdown: Some(NativeChargeBreakdown {
                    stt_paise: -700,
                    dp_paise: 0,
                    ..
                }),
                cutoff: true,
                ..
            }
        )));
        assert_eq!(frames[2].cash_paise, 98_931);
        assert_eq!(frames[3].cash_paise, 599_225);
        Ok(())
    }

    #[test]
    fn reopening_has_no_halt_frames_and_keeps_same_day_charges() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 900_000, 500_000));
        candles.push(candle(60, 500_000, 500_000));
        let reopen = START + 60 * MINUTE;
        let sessions = [START..START + 4 * MINUTE, reopen..reopen + MINUTE];
        let frames = run_scheduled_backtest_with_costs(
            InstrumentId::from("INFY.NSE"),
            &candles,
            &sessions,
            CONFIG,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        assert_eq!(frames.len(), 5);
        assert_eq!(frames[4].time, reopen + MINUTE);
        assert!(frames[4].events.iter().any(|event| matches!(
            event,
            NativeEvent::Fill {
                side: NativeSide::Sell,
                charge_breakdown: Some(NativeChargeBreakdown {
                    stt_paise: -700,
                    dp_paise: 0,
                    ..
                }),
                cutoff: true,
                ..
            }
        )));
        Ok(())
    }

    #[test]
    fn zerodha_buyback_reconciles_delivery_sale_and_cutoff_charges_dp_once() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 900_000, 110));
        let second_day = START + 86_400;
        candles.extend([
            candle(1_440, 100, 100),
            candle(1_441, 500_000, 120),
            candle(1_442, 400_000, 120),
        ]);
        let frames = run_scheduled_backtest_with_costs(
            InstrumentId::from("INFY.NSE"),
            &candles,
            &[
                START..START + 4 * MINUTE,
                second_day..second_day + 3 * MINUTE,
            ],
            CONFIG,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        let fills: Vec<_> = frames
            .iter()
            .flat_map(|frame| &frame.events)
            .filter_map(|event| match event {
                NativeEvent::Fill {
                    side,
                    charges_paise,
                    charge_breakdown: Some(charges),
                    ..
                } => Some((*side, *charges_paise, charges.dp_paise, charges.stt_paise)),
                _ => None,
            })
            .collect();
        assert_eq!(
            fills,
            [
                (NativeSide::Buy, 1_069, 0, 900),
                (NativeSide::Sell, 2_053, 1_534, 500),
                (NativeSide::Buy, -1_588, -1_534, -400),
                (NativeSide::Sell, 1_834, 1_534, 300),
            ]
        );
        assert_eq!(frames.last().unwrap().cash_paise, 196_752);
        Ok(())
    }

    #[test]
    fn zerodha_buy_funding_includes_provisional_delivery_charges() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 999_900, 1_000));
        let frames = run_scheduled_backtest_with_costs(
            InstrumentId::from("INFY.NSE"),
            &candles,
            &[START..START + 4 * MINUTE],
            CONFIG,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        assert!(frames[2].events.iter().any(|event| matches!(
            event,
            NativeEvent::Intent {
                side: NativeSide::Buy,
                status: IntentStatus::InsufficientCash,
                ..
            }
        )));
        assert_eq!(frames[3].cash_paise, INITIAL_CASH_PAISE);
        Ok(())
    }

    #[test]
    fn groww_delivery_sell_applies_depository_waiver_below_one_hundred_rupees() -> anyhow::Result<()>
    {
        let second_day = START + 86_400;
        for (sale, dp, brokerage) in [
            (9_900, 413, 248),
            (10_000, 2_360, 250),
            (2_100_000, 2_360, 2_000),
        ] {
            let mut candles = crossover();
            candles.extend([candle(3, 10_000, 110), candle(1_440, sale, sale)]);
            let frames = run_scheduled_backtest_with_costs(
                InstrumentId::from("INFY.NSE"),
                &candles,
                &[
                    START..START + 4 * MINUTE,
                    second_day..second_day + 2 * MINUTE,
                ],
                CONFIG,
                NativeCosts {
                    broker: Some(NativeBroker::GrowwNseCashV1),
                    ..NativeCosts::default()
                },
            )?;
            assert!(frames.iter().flat_map(|frame| &frame.events).any(|event| matches!(
                event,
                NativeEvent::Fill {
                    side: NativeSide::Sell,
                    charge_breakdown: Some(NativeChargeBreakdown { dp_paise, brokerage_paise, .. }),
                    ..
                } if *dp_paise == dp && *brokerage_paise == brokerage
            )), "sale at {sale} paise");
        }
        Ok(())
    }

    #[test]
    fn zerodha_can_debit_cash_for_dp_when_sale_proceeds_are_smaller() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 997_000, 110));
        let second_day = START + 86_400;
        candles.push(candle(1_440, 1, 1));
        let sessions = [
            START..START + 4 * MINUTE,
            second_day..second_day + 2 * MINUTE,
        ];
        let costs = NativeCosts {
            broker: Some(NativeBroker::ZerodhaNseCashV1),
            ..NativeCosts::default()
        };
        let instrument = InstrumentId::from("INFY.NSE");
        let frames =
            run_scheduled_backtest_with_costs(instrument, &candles, &sessions, CONFIG, costs)?;
        assert_eq!(frames.last().unwrap().cash_paise, 279);

        candles[3] = candle(3, 998_500, 110);
        let error =
            run_scheduled_backtest_with_costs(instrument, &candles, &sessions, CONFIG, costs)
                .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Sale charges exceed available backtest cash"
        );
        Ok(())
    }

    #[test]
    fn zerodha_rounds_stt_across_the_stock_pool_each_session() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 40_000, 40_000));
        let frames = run_stock_pool_with_costs(
            &[
                (InstrumentId::from("TCS.NSE"), &candles),
                (InstrumentId::from("INFY.NSE"), &candles),
            ],
            &[START..START + 4 * MINUTE],
            CONFIG,
            OpeningFramePlacement::BySession,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        let session_stt: Vec<i64> = frames[2..]
            .iter()
            .map(|frame| {
                frame
                    .stock_pool
                    .as_ref()
                    .unwrap()
                    .events
                    .iter()
                    .filter_map(|entry| match &entry.event {
                        NativeEvent::Fill {
                            charge_breakdown: Some(charges),
                            ..
                        } => Some(charges.stt_paise),
                        _ => None,
                    })
                    .sum()
            })
            .collect();
        assert_eq!(session_stt, [100, -100]);
        Ok(())
    }

    #[test]
    fn zerodha_sale_can_reduce_cash_below_a_pending_buy_reservation() -> anyhow::Result<()> {
        let mut tcs = crossover();
        tcs.push(candle(3, 997_000, 110));
        tcs.extend([
            candle(1_440, 110, 110),
            candle(1_441, 110, 110),
            candle(1_442, 110, 100),
            candle(1_443, 1, 1),
        ]);
        let infy = [
            candle(1_440, 1_400, 1_400),
            candle(1_441, 1_400, 1_300),
            candle(1_442, 1_300, 1_500),
            candle(1_443, 1_500, 1_500),
        ];
        let second_day = START + 86_400;
        let frames = run_stock_pool_with_costs(
            &[
                (InstrumentId::from("TCS.NSE"), &tcs),
                (InstrumentId::from("INFY.NSE"), &infy),
            ],
            &[
                START..START + 4 * MINUTE,
                second_day..second_day + 4 * MINUTE,
            ],
            CONFIG,
            OpeningFramePlacement::BySession,
            NativeCosts {
                broker: Some(NativeBroker::ZerodhaNseCashV1),
                ..NativeCosts::default()
            },
        )?;
        let opening = &frames[6];
        let events = &opening.stock_pool.as_ref().unwrap().events;
        assert!(events.iter().any(|entry| entry.symbol == "INFY"
            && matches!(
                entry.event,
                NativeEvent::Intent {
                    status: IntentStatus::Queued,
                    ..
                }
            )));
        assert!(events.iter().any(|entry| entry.symbol == "TCS"
            && matches!(
                entry.event,
                NativeEvent::Fill {
                    side: NativeSide::Sell,
                    charges_paise: 1_534,
                    ..
                }
            )));
        assert!(events.iter().any(|entry| entry.symbol == "INFY"
            && matches!(
                entry.event,
                NativeEvent::Intent {
                    status: IntentStatus::InsufficientCash,
                    ..
                }
            )));
        assert_eq!(opening.cash_paise, 279);
        assert_eq!(opening.spendable_cash_paise, 279);
        Ok(())
    }

    #[test]
    fn costed_pool_rechecks_open_cash_and_charges_the_native_buy_and_cutoff_sale()
    -> anyhow::Result<()> {
        let mut first = crossover();
        first.push(candle(3, 499_980, 140));
        let mut second = crossover();
        second.push(candle(3, 499_980, 140));
        let frames = run_stock_pool_with_costs(
            &[
                (InstrumentId::from("TCS.NSE"), &first),
                (InstrumentId::from("INFY.NSE"), &second),
            ],
            &[START..START + 5 * MINUTE],
            CONFIG,
            OpeningFramePlacement::BySession,
            NativeCosts {
                charge_paise: 16,
                slippage_paise: 5,
                broker: None,
            },
        )?;
        let opening = &frames[2];
        let events = &opening.stock_pool.as_ref().unwrap().events;
        assert!(events.iter().any(|entry| entry.symbol == "TCS"
            && matches!(
                entry.event,
                NativeEvent::Fill {
                    side: NativeSide::Buy,
                    price_paise: 499_985,
                    charges_paise: 16,
                    slippage_paise: 5,
                    ..
                }
            )));
        assert!(events.iter().any(|entry| entry.symbol == "INFY"
            && matches!(
                entry.event,
                NativeEvent::Intent {
                    status: IntentStatus::InsufficientCash,
                    ..
                }
            )));
        assert_eq!(
            (opening.cash_paise, opening.spendable_cash_paise),
            (499_999, 499_999)
        );
        let final_frame = &frames[4];
        assert!(
            final_frame
                .stock_pool
                .as_ref()
                .unwrap()
                .events
                .iter()
                .any(|entry| entry.symbol == "TCS"
                    && matches!(
                        entry.event,
                        NativeEvent::Fill {
                            side: NativeSide::Sell,
                            cutoff: true,
                            price_paise: 135,
                            charges_paise: 16,
                            slippage_paise: 5,
                            ..
                        }
                    ))
        );
        assert_eq!(
            (final_frame.cash_paise, final_frame.equity_paise),
            (500_118, 500_118)
        );
        Ok(())
    }

    #[test]
    fn stock_pool_evaluates_both_closes_before_competing_for_shared_cash() -> anyhow::Result<()> {
        let first = InstrumentId::from("TCS.NSE");
        let second = InstrumentId::from("INFY.NSE");
        let tcs = [
            candle(0, 330_000, 330_000),
            candle(1, 330_000, 320_000),
            candle(2, 320_000, 340_000),
            candle(3, 650_000, 680_000),
        ];
        let infy = [
            candle(0, 350_000, 350_000),
            candle(1, 350_000, 310_000),
            candle(2, 310_000, 350_000),
            candle(3, 650_000, 620_000),
        ];
        let frames = run_stock_pool(
            &[(first, &tcs), (second, &infy)],
            &[START..START + 6 * MINUTE],
            CONFIG,
            OpeningFramePlacement::BySession,
        )?;
        let competitive_open = frames[2]
            .stock_pool
            .as_ref()
            .context("missing stock pool")?;
        let relevant: Vec<_> = competitive_open
            .events
            .iter()
            .filter_map(|entry| match entry.event {
                NativeEvent::Signal { .. } => Some((entry.symbol.as_str(), "signal")),
                NativeEvent::Fill { .. } => Some((entry.symbol.as_str(), "fill")),
                NativeEvent::Intent {
                    status: IntentStatus::InsufficientCash,
                    ..
                } => Some((entry.symbol.as_str(), "insufficient cash")),
                _ => None,
            })
            .collect();
        assert_eq!(
            relevant,
            [
                ("TCS", "signal"),
                ("INFY", "signal"),
                ("TCS", "fill"),
                ("INFY", "insufficient cash"),
            ]
        );
        assert_eq!(frames[2].cash_paise, 350_000);
        assert_eq!(competitive_open.stocks[0].shares, 1);
        assert_eq!(competitive_open.stocks[1].shares, 0);
        assert_eq!(frames[5].equity_paise, 1_030_000);
        assert!(
            frames[5]
                .stock_pool
                .as_ref()
                .unwrap()
                .events
                .iter()
                .any(|entry| {
                    entry.symbol == "TCS"
                        && matches!(entry.event, NativeEvent::Fill {
                cutoff: true, execution_candle_time, price_paise: 680_000, ..
            } if execution_candle_time == START + 3 * MINUTE)
                })
        );
        Ok(())
    }

    #[test]
    fn stock_pool_records_fills_and_cash_together_at_a_shared_open() -> anyhow::Result<()> {
        let next_day = 24 * 60;
        let next_open = START + next_day * MINUTE;
        let mut tcs = crossover();
        tcs.push(candle(next_day + 1, 150, 150));
        let infy = [
            candle(0, 100, 100),
            candle(1, 100, 100),
            candle(2, 100, 90),
            candle(next_day, 90, 100),
            candle(next_day + 1, 160, 160),
        ];
        let frames = run_stock_pool(
            &[
                (InstrumentId::from("TCS.NSE"), &tcs),
                (InstrumentId::from("INFY.NSE"), &infy),
            ],
            &[START..START + 3 * MINUTE, next_open..next_open + 3 * MINUTE],
            CONFIG,
            OpeningFramePlacement::BySession,
        )?;

        let frame = &frames[3];
        assert_eq!(frame.time, next_open + MINUTE);
        assert_eq!(frame.cash_paise, 999_690);
        assert_eq!(frame.spendable_cash_paise, 999_690);
        assert_eq!(frame.shares, 2);
        // At this boundary TCS is still marked at the previous close of 110
        // and INFY at the first close of 100.
        assert_eq!(frame.equity_paise, 999_900);
        let pool = frame.stock_pool.as_ref().context("missing stock pool")?;
        let fills: Vec<_> = pool
            .events
            .iter()
            .filter_map(|entry| match entry.event {
                NativeEvent::Fill {
                    execution_candle_time,
                    price_paise,
                    ..
                } => Some((entry.symbol.as_str(), execution_candle_time, price_paise)),
                _ => None,
            })
            .collect();
        assert_eq!(fills, [("TCS", frame.time, 150), ("INFY", frame.time, 160)]);
        assert_eq!(frames[4].equity_paise, 1_000_000);
        assert_eq!(frames[4].cash_paise, frame.cash_paise);
        Ok(())
    }

    #[test]
    fn stock_pool_uses_first_candle_frame_after_a_session_without_quotes() -> anyhow::Result<()> {
        let next_day = 24 * 60;
        let missed_open = START + next_day * MINUTE;
        let fill_open = START + 2 * next_day * MINUTE;
        let mut tcs = crossover();
        tcs.push(candle(2 * next_day, 150, 160));
        let infy = [candle(2 * next_day, 200, 200)];
        let frames = run_stock_pool(
            &[
                (InstrumentId::from("TCS.NSE"), &tcs),
                (InstrumentId::from("INFY.NSE"), &infy),
            ],
            &[
                START..START + 3 * MINUTE,
                missed_open..missed_open + 3 * MINUTE,
                fill_open..fill_open + 3 * MINUTE,
            ],
            CONFIG,
            OpeningFramePlacement::BySession,
        )?;
        assert_eq!(frames[5].cash_paise, INITIAL_CASH_PAISE);
        assert_eq!(frames[5].shares, 0);

        let frame = &frames[6];
        assert_eq!(frame.time, fill_open + MINUTE);
        assert_eq!(frame.cash_paise, 999_850);
        assert_eq!(frame.shares, 1);
        assert_eq!(frame.equity_paise, 1_000_010);
        let pool = frame.stock_pool.as_ref().context("missing stock pool")?;
        assert!(pool.events.iter().any(|entry| {
            entry.symbol == "TCS"
                && matches!(
                    entry.event,
                    NativeEvent::Fill { execution_candle_time, .. } if execution_candle_time == fill_open
                )
        }));
        Ok(())
    }

    #[test]
    fn stock_pool_keeps_each_position_over_a_closure_and_uses_its_own_cutoff_mark()
    -> anyhow::Result<()> {
        let next_day = 3 * 24 * 60;
        let mut tcs = crossover();
        tcs.extend([candle(3, 150, 180), candle(next_day, 170, 160)]);
        let mut infy = vec![
            candle(0, 250, 250),
            candle(1, 250, 220),
            candle(2, 220, 260),
        ];
        infy.extend([candle(3, 300, 310), candle(next_day + 1, 320, 340)]);
        let second_start = START + next_day * MINUTE;
        let frames = run_stock_pool(
            &[
                (InstrumentId::from("TCS.NSE"), &tcs),
                (InstrumentId::from("INFY.NSE"), &infy),
            ],
            &[
                START..START + 5 * MINUTE,
                second_start..second_start + 3 * MINUTE,
            ],
            CONFIG,
            OpeningFramePlacement::BySession,
        )?;
        for frame in [&frames[4], &frames[5]] {
            let stocks = &frame
                .stock_pool
                .as_ref()
                .context("missing stock pool")?
                .stocks;
            assert_eq!(
                stocks.iter().map(|stock| stock.shares).collect::<Vec<_>>(),
                [1, 1]
            );
        }
        let final_frame = &frames[7];
        let cutoff: Vec<_> = final_frame
            .stock_pool
            .as_ref()
            .context("missing stock pool")?
            .events
            .iter()
            .filter_map(|entry| match entry.event {
                NativeEvent::Fill {
                    cutoff: true,
                    price_paise,
                    execution_candle_time,
                    ..
                } => Some((entry.symbol.as_str(), price_paise, execution_candle_time)),
                _ => None,
            })
            .collect();
        assert_eq!(
            cutoff,
            [
                ("TCS", 160, second_start),
                ("INFY", 340, second_start + MINUTE)
            ]
        );
        assert_eq!(final_frame.shares, 0);
        assert_eq!(final_frame.cash_paise, 1_000_050);
        Ok(())
    }

    #[test]
    fn native_next_open_and_cutoff_across_a_tail_gap() -> anyhow::Result<()> {
        let mut candles = crossover();
        candles.push(candle(3, 150, 180));
        let end = START + 6 * MINUTE;
        let frames = run_backtest(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;

        assert!(matches!(
            &frames[2].events[..],
            [
                NativeEvent::Signal {
                    side: NativeSide::Buy,
                    ..
                },
                NativeEvent::Intent {
                    status: IntentStatus::Queued,
                    ..
                },
                NativeEvent::Intent {
                    status: IntentStatus::Submitted,
                    ..
                },
                NativeEvent::Fill {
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
                NativeEvent::Skipped { .. },
                NativeEvent::Intent {
                    status: IntentStatus::LiquidatingAtCutoff,
                    ..
                },
                NativeEvent::Fill {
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
            &run_backtest(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?[..3]
        );
        Ok(())
    }

    #[test]
    fn open_reprice_and_missing_open_and_cutoff_stay_unfilled() -> anyhow::Result<()> {
        let mut candles = crossover();
        let cutoff = run_backtest(
            InstrumentId::from("INFY.NSE"),
            &candles,
            START,
            START + 3 * MINUTE,
            CONFIG,
        )?;
        assert!(matches!(
            cutoff[2].events.last(),
            Some(NativeEvent::Intent {
                status: IntentStatus::CanceledAtCutoff,
                ..
            })
        ));

        candles.push(candle(4, 100, 110));
        let end = START + 5 * MINUTE;
        let gap = run_backtest(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;
        assert!(matches!(
            gap[2].events.last(),
            Some(NativeEvent::Intent {
                status: IntentStatus::MissingOpen,
                ..
            })
        ));
        assert!(matches!(
            gap[4].events.last(),
            Some(NativeEvent::Skipped {
                consecutive_candles: 1,
                ..
            })
        ));

        candles.insert(3, candle(3, INITIAL_CASH_PAISE + 1, 120));
        let over_budget =
            run_backtest(InstrumentId::from("INFY.NSE"), &candles, START, end, CONFIG)?;
        assert!(matches!(
            over_budget[2].events.last(),
            Some(NativeEvent::Intent {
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
                    .all(|event| !matches!(event, NativeEvent::Fill { .. }))
        }));
        Ok(())
    }
}
