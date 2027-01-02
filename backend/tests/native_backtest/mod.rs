pub mod infosys_gap;

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use nautilus_backtest::{
    config::{BacktestEngineConfig, SimulatedVenueConfig},
    engine::BacktestEngine,
};
use nautilus_common::{actor::DataActor, clock::Clock, timer::TimeEvent};
use nautilus_execution::models::{
    fee::{FeeModelHandle, MakerTakerFeeModel},
    fill::{DefaultFillModel, FillModel, FillModelHandle},
};
use nautilus_model::data::HasTsInit;
use nautilus_model::{
    accounts::Account,
    data::{Bar, BarSpecification, BarType, BookOrder, Data, QuoteTick},
    enums::{
        AccountType, AggregationSource, BarAggregation, BookType, OmsType, OrderSide, PriceType,
    },
    events::order::any::OrderEventAny,
    identifiers::{ClientOrderId, InstrumentId, StrategyId},
    instruments::{Equity, Instrument, InstrumentAny},
    orderbook::OrderBook,
    orders::{Order, OrderAny},
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};

const PROBE_ORDER_ID: &str = "PROBE-ORDER";
const REQUIRED_CANDLE_WINDOW: &str = "Five consecutive one-minute candles";

pub const MINUTE_NS: u64 = 60_000_000_000;
const SESSION_OPEN_NS: u64 = 1_795_751_100_000_000_000;

#[derive(Clone, Copy)]
pub struct Candle {
    pub start_ns: u64,
    pub open_paise: u64,
    pub high_paise: u64,
    pub low_paise: u64,
    pub close_paise: u64,
    pub volume: u64,
}

impl Candle {
    pub fn new(minute: u64, open: u64, high: u64, low: u64, close: u64) -> Self {
        Self {
            start_ns: minute_start(minute),
            open_paise: open * 100,
            high_paise: high * 100,
            low_paise: low * 100,
            close_paise: close * 100,
            volume: 1_000,
        }
    }

    fn bar(self, bar_type: BarType) -> Data {
        let close_ns = (self.start_ns + MINUTE_NS * bar_type.spec().step.get() as u64).into();
        Data::Bar(Bar::new(
            bar_type,
            price(self.open_paise),
            price(self.high_paise),
            price(self.low_paise),
            price(self.close_paise),
            Quantity::from(self.volume),
            close_ns,
            close_ns,
        ))
    }

    fn quote(self, bar_type: BarType, time_ns: u64, paise: u64) -> Data {
        let ts = time_ns.into();
        let price = price(paise);
        let size = Quantity::from(self.volume);
        Data::Quote(QuoteTick::new(
            bar_type.instrument_id(),
            price,
            price,
            size,
            size,
            ts,
            ts,
        ))
    }
}

pub fn minute_start(minute: u64) -> u64 {
    SESSION_OPEN_NS + minute * MINUTE_NS
}

pub fn price(paise: u64) -> Price {
    Price::from(format!("{}.{:02}", paise / 100, paise % 100))
}

#[derive(Clone, Copy, Debug)]
pub enum OrderRequest {
    MarketOnCloseCross,
    MarketAt { close_ns: u64 },
    RestingLimit { side: OrderSide },
    Breakout { adaptive: bool },
    MovingAverageHold,
    FiveConsecutiveCandles,
}

#[derive(Debug)]
pub struct Trace {
    pub records: Vec<Record>,
    pub cash: Option<Money>,
    pub open_units: Vec<Quantity>,
}

#[derive(Debug)]
pub enum Record {
    Decision {
        close_ns: u64,
        previous_close: Option<Price>,
        close: Price,
        signal: bool,
    },
    MarketIntent {
        due_open_ns: u64,
        outcome: MarketIntentOutcome,
    },
    Hold {
        close_ns: u64,
        fast: Price,
        slow: Price,
        reason: &'static str,
    },
    Skipped {
        close_ns: u64,
        required_input: &'static str,
    },
    Order(OrderEventAny),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketIntentOutcome {
    SubmittedAtOpen,
    MissingOpen,
    BacktestCutoff,
}

impl Trace {
    pub fn expect_market_intent(
        &self,
        expected_open_ns: u64,
        expected_outcome: MarketIntentOutcome,
    ) {
        let intents: Vec<_> = self
            .records
            .iter()
            .filter_map(|record| match record {
                Record::MarketIntent {
                    due_open_ns,
                    outcome,
                } => Some((*due_open_ns, *outcome)),
                _ => None,
            })
            .collect();
        assert_eq!(
            intents,
            [(expected_open_ns, expected_outcome)],
            "{}",
            self.describe()
        );
    }

    pub fn expect_signal(&self, expected_close_ns: u64) {
        let signals: Vec<_> = self
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Decision {
                    close_ns,
                    signal: true,
                    ..
                } => Some(*close_ns),
                _ => None,
            })
            .collect();
        assert_eq!(signals, [expected_close_ns], "{}", self.describe());
    }

    pub fn order_events(&self) -> impl Iterator<Item = &OrderEventAny> {
        self.records.iter().filter_map(|record| match record {
            Record::Order(event) => Some(event),
            _ => None,
        })
    }

    pub fn probe_order_events(&self) -> impl Iterator<Item = &OrderEventAny> {
        self.order_events()
            .filter(|event| event.client_order_id() == ClientOrderId::from(PROBE_ORDER_ID))
    }

    pub fn expect_fill(&self, expected: Option<(u64, u64)>) {
        let fills: Vec<_> = self
            .probe_order_events()
            .filter_map(|event| match event {
                OrderEventAny::Filled(event) => Some((
                    event.ts_event.as_u64(),
                    event.last_px,
                    event.last_qty,
                    event.commission,
                )),
                _ => None,
            })
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(ts, paise)| {
                (
                    ts,
                    price(paise),
                    Quantity::from(1),
                    Some(Money::from("0.00 INR")),
                )
            })
            .collect();
        assert_eq!(fills, expected, "{}", self.describe());
    }

    pub fn describe(&self) -> String {
        use std::fmt::Write as _;

        let mut output = String::new();
        for record in &self.records {
            match record {
                Record::Decision {
                    close_ns,
                    previous_close,
                    close,
                    signal,
                } => {
                    let _ = writeln!(
                        output,
                        "decision at {close_ns}: previous={previous_close:?} close={close} signal={signal}"
                    );
                }
                Record::Order(event) => {
                    let _ = writeln!(
                        output,
                        "{:?} at {} for {}",
                        event.event_type(),
                        event.ts_event().as_u64(),
                        event.client_order_id()
                    );
                    match event {
                        OrderEventAny::Filled(fill) => {
                            let _ = writeln!(
                                output,
                                "  price={} quantity={} commission={:?}",
                                fill.last_px, fill.last_qty, fill.commission
                            );
                        }
                        OrderEventAny::Rejected(rejection) => {
                            let _ = writeln!(output, "  reason={}", rejection.reason);
                        }
                        OrderEventAny::Denied(denial) => {
                            let _ = writeln!(output, "  reason={}", denial.reason);
                        }
                        _ => {}
                    }
                }
                Record::MarketIntent {
                    due_open_ns,
                    outcome,
                } => {
                    let _ = writeln!(output, "market intent due at {due_open_ns}: {outcome:?}");
                }
                Record::Hold {
                    close_ns,
                    fast,
                    slow,
                    reason,
                } => {
                    let _ = writeln!(
                        output,
                        "hold at {close_ns}: fast={fast} slow={slow}: {reason}"
                    );
                }
                Record::Skipped {
                    close_ns,
                    required_input,
                } => {
                    let _ = writeln!(output, "skipped evaluation at {close_ns}: {required_input}");
                }
            }
        }
        output
    }
}

#[derive(Debug)]
struct FixtureStrategy {
    core: StrategyCore,
    bar_type: BarType,
    request: OrderRequest,
    previous_close: Option<Price>,
    events: Rc<RefCell<Vec<Record>>>,
    schedule: Option<MarketSchedule>,
    consecutive_candles: usize,
}

#[derive(Debug)]
struct MarketSchedule {
    present_opens: BTreeSet<u64>,
    first_open_ns: u64,
    cutoff_ns: u64,
    pending_open_ns: Option<u64>,
}

struct QuoteFillModel {
    clock: Rc<RefCell<dyn Clock>>,
    present_opens: BTreeSet<u64>,
    breakout_bars: Vec<Candle>,
}

impl FillModel for QuoteFillModel {
    fn is_limit_filled(&mut self) -> anyhow::Result<bool> {
        Ok(false)
    }

    fn is_slipped(&mut self) -> anyhow::Result<bool> {
        Ok(false)
    }

    fn get_orderbook_for_fill_simulation(
        &mut self,
        instrument: &InstrumentAny,
        order: &OrderAny,
        best_bid: Option<Price>,
        best_ask: Option<Price>,
    ) -> anyhow::Result<Option<OrderBook>> {
        let ts = self.clock.borrow().timestamp_ns();
        if !self.breakout_bars.is_empty() && order.order_side() == OrderSide::Sell {
            // A gap quote cannot settle a five-minute exit before its bar completes.
            let mut book = OrderBook::new(instrument.id(), BookType::L2_MBP);
            let completed = self.breakout_bars.iter().find(|bar| {
                bar.start_ns + 5 * MINUTE_NS == ts.as_u64()
                    && best_bid.is_some_and(|bid| {
                        (price(bar.low_paise)..=price(bar.high_paise)).contains(&bid)
                    })
            });
            let Some(bar) = completed else {
                return Ok(Some(book));
            };
            if let Some(stop) = order.trigger_price() {
                let bid = stop.min(price(bar.open_paise));
                book.add(
                    BookOrder::new(OrderSide::Buy, bid, order.leaves_qty(), 1),
                    0,
                    0,
                    ts,
                );
                return Ok(Some(book));
            }
        }
        let Some(limit) = order.price() else {
            return Ok(None);
        };
        let (liquidity_side, crossed_price) = match order.order_side() {
            OrderSide::Buy => (OrderSide::Sell, best_ask.filter(|ask| *ask < limit)),
            OrderSide::Sell => (OrderSide::Buy, best_bid.filter(|bid| *bid > limit)),
        };
        let mut book = OrderBook::new(instrument.id(), BookType::L2_MBP);
        if let Some(crossed_price) = crossed_price {
            let fill_price = if self.present_opens.contains(&ts.as_u64()) {
                crossed_price
            } else {
                limit
            };
            book.add(
                BookOrder::new(liquidity_side, fill_price, order.leaves_qty(), 1),
                0,
                0,
                ts,
            );
        }
        Ok(Some(book))
    }
}

nautilus_strategy!(FixtureStrategy, {
    fn on_order_event(&mut self, event: OrderEventAny) {
        self.events.borrow_mut().push(Record::Order(event));
    }
});

impl DataActor for FixtureStrategy {
    fn on_start(&mut self) -> anyhow::Result<()> {
        self.subscribe_bars(self.bar_type, None, None);
        if self.schedule.is_some() || matches!(self.request, OrderRequest::Breakout { .. }) {
            self.subscribe_quotes(self.bar_type.instrument_id(), None, None);
        }
        if let Some(schedule) = &self.schedule {
            if matches!(self.request, OrderRequest::FiveConsecutiveCandles) {
                for open_ns in
                    (schedule.first_open_ns..schedule.cutoff_ns).step_by(MINUTE_NS as usize)
                {
                    if !schedule.present_opens.contains(&open_ns) {
                        self.clock().set_time_alert_ns(
                            &format!("missing-candle-{open_ns}"),
                            (open_ns + MINUTE_NS).into(),
                            None,
                            Some(false),
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    fn on_time_event(&mut self, event: &TimeEvent) -> anyhow::Result<()> {
        self.consecutive_candles = 0;
        self.skip_evaluation(event.ts_event.as_u64());
        Ok(())
    }

    fn on_quote(&mut self, quote: &QuoteTick) -> anyhow::Result<()> {
        if matches!(self.request, OrderRequest::Breakout { .. })
            && quote.ts_event.as_u64() == minute_start(10)
        {
            let orders = self
                .order()
                .bracket()
                .instrument_id(quote.instrument_id)
                .order_side(OrderSide::Buy)
                .quantity(Quantity::from(19))
                .tp_price(price(50_900))
                .sl_trigger_price(price(50_000))
                .call();
            return self.submit_order_list(orders, None, None, None);
        }
        let Some(schedule) = &mut self.schedule else {
            return Ok(());
        };
        if schedule.pending_open_ns == Some(quote.ts_event.as_u64()) {
            schedule.pending_open_ns = None;
            self.events.borrow_mut().push(Record::MarketIntent {
                due_open_ns: quote.ts_event.as_u64(),
                outcome: MarketIntentOutcome::SubmittedAtOpen,
            });
            let order = self.market_order(quote.instrument_id, PROBE_ORDER_ID);
            self.submit_order(order, None, None, None)?;
        }
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> anyhow::Result<()> {
        let previous_close = self.previous_close.replace(bar.close);
        let close_ns = bar.ts_event.as_u64();
        let submit = match self.request {
            OrderRequest::MarketOnCloseCross => {
                let threshold = price(10_000);
                previous_close.is_some_and(|previous| previous < threshold)
                    && bar.close >= threshold
            }
            OrderRequest::MarketAt { close_ns: target } => close_ns == target,
            OrderRequest::RestingLimit { .. } => close_ns == minute_start(2),
            OrderRequest::Breakout { .. } => return Ok(()),
            OrderRequest::MovingAverageHold => {
                let Some(previous) = previous_close else {
                    return Ok(());
                };
                let fast = bar.close;
                let slow = Price::from_raw((previous.raw() + fast.raw()) / 2, 2);
                if fast <= slow {
                    self.events.borrow_mut().push(Record::Hold {
                        close_ns,
                        fast,
                        slow,
                        reason: "Fast average did not exceed the slow average",
                    });
                    return Ok(());
                }
                true
            }
            OrderRequest::FiveConsecutiveCandles => {
                self.consecutive_candles += 1;
                if self.consecutive_candles < 5 {
                    self.skip_evaluation(close_ns);
                    return Ok(());
                }
                false
            }
        };
        if !matches!(self.request, OrderRequest::MarketAt { .. }) || submit {
            self.events.borrow_mut().push(Record::Decision {
                close_ns,
                previous_close,
                close: bar.close,
                signal: submit,
            });
        }

        // Seed ownership using a native fill before submitting a sell limit on a cash account.
        if matches!(
            self.request,
            OrderRequest::RestingLimit {
                side: OrderSide::Sell
            }
        ) && close_ns == minute_start(1)
        {
            let seed = self.market_order(bar.instrument_id(), "SEED-HOLDING");
            self.submit_order(seed, None, None, None)?;
        }
        if submit {
            if let Some(schedule) = &mut self.schedule
                && !matches!(self.request, OrderRequest::RestingLimit { .. })
            {
                let outcome = if close_ns >= schedule.cutoff_ns {
                    MarketIntentOutcome::BacktestCutoff
                } else if !schedule.present_opens.contains(&close_ns) {
                    MarketIntentOutcome::MissingOpen
                } else {
                    schedule.pending_open_ns = Some(close_ns);
                    return Ok(());
                };
                self.events.borrow_mut().push(Record::MarketIntent {
                    due_open_ns: close_ns,
                    outcome,
                });
                return Ok(());
            }
            let order_id = Some(ClientOrderId::from(PROBE_ORDER_ID));
            let order = match self.request {
                OrderRequest::RestingLimit { side } => self.order().limit(
                    bar.instrument_id(),
                    side,
                    Quantity::from(1),
                    price(10_000),
                    None,
                    None,
                    Some(true),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    order_id,
                ),
                _ => self.market_order(bar.instrument_id(), PROBE_ORDER_ID),
            };
            self.submit_order(order, None, None, None)?;
        }
        Ok(())
    }
}

impl FixtureStrategy {
    fn skip_evaluation(&self, close_ns: u64) {
        self.events.borrow_mut().push(Record::Skipped {
            close_ns,
            required_input: REQUIRED_CANDLE_WINDOW,
        });
    }

    fn market_order(
        &mut self,
        instrument_id: InstrumentId,
        id: &str,
    ) -> nautilus_model::orders::OrderAny {
        self.order().market(
            instrument_id,
            OrderSide::Buy,
            Quantity::from(1),
            None,
            None,
            None,
            None,
            None,
            None,
            Some(ClientOrderId::from(id)),
        )
    }
}

pub fn run(candles: &[Candle], request: OrderRequest) -> anyhow::Result<Trace> {
    run_probe(candles, request, None, false)
}

fn run_probe(
    candles: &[Candle],
    request: OrderRequest,
    cutoff_ns: Option<u64>,
    step: bool,
) -> anyhow::Result<Trace> {
    let instrument_id = InstrumentId::from("INFY.NSE");
    let breakout = matches!(request, OrderRequest::Breakout { .. });
    let minutes = if breakout { 5 } else { 1 };
    let bar_type = BarType::new(
        instrument_id,
        BarSpecification::new(minutes, BarAggregation::Minute, PriceType::Last),
        AggregationSource::External,
    );
    let instrument = Equity::builder()
        .instrument_id(instrument_id)
        .raw_symbol(instrument_id.symbol)
        .currency(Currency::INR())
        .price_precision(2)
        .price_increment(price(5))
        .lot_size(Quantity::from(1))
        .ts_event(0.into())
        .ts_init(0.into())
        .build()?;
    let mut engine = BacktestEngine::new(BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    })?;
    let present_opens: BTreeSet<_> = candles.iter().map(|candle| candle.start_ns).collect();
    let first_open_ns = candles
        .first()
        .ok_or_else(|| anyhow::anyhow!("expected candles"))?
        .start_ns;
    let fill_model = if cutoff_ns.is_some() {
        FillModelHandle::new(QuoteFillModel {
            clock: Rc::clone(&engine.kernel().clock),
            present_opens: present_opens.clone(),
            breakout_bars: if breakout { candles.to_vec() } else { vec![] },
        })
    } else {
        FillModelHandle::new(DefaultFillModel::new(0.0, 0.0, Some(0))?)
    };
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(instrument_id.venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .bar_execution(cutoff_ns.is_none())
            .bar_adaptive_high_low_ordering(matches!(
                request,
                OrderRequest::Breakout { adaptive: true }
            ))
            .starting_balances(vec![Money::from(if breakout {
                "100000 INR"
            } else {
                "2000 INR"
            })])
            .fill_model(fill_model)
            .fee_model(FeeModelHandle::new(MakerTakerFeeModel::zero()))
            .build()?,
    )?;
    engine.add_instrument(&instrument.into_any())?;
    let events = Rc::new(RefCell::new(Vec::new()));
    engine.add_strategy(FixtureStrategy {
        core: StrategyCore::new(StrategyConfig {
            strategy_id: Some(StrategyId::from("REPLAY-PROBE")),
            order_id_tag: Some("001".to_owned()),
            ..Default::default()
        }),
        bar_type,
        request,
        previous_close: None,
        events: Rc::clone(&events),
        schedule: cutoff_ns.map(|cutoff_ns| MarketSchedule {
            present_opens,
            first_open_ns,
            cutoff_ns,
            pending_open_ns: None,
        }),
        consecutive_candles: 0,
    })?;
    let mut data = Vec::new();
    if breakout && cutoff_ns.is_none() {
        data.push(candles[0].quote(bar_type, first_open_ns, candles[0].open_paise));
    }
    for candle in candles {
        if cutoff_ns.is_some() {
            let close_ns = candle.start_ns + minutes as u64 * MINUTE_NS;
            data.push(candle.quote(bar_type, candle.start_ns, candle.open_paise));
            data.push(candle.quote(
                bar_type,
                if breakout { close_ns } else { close_ns - 2 },
                candle.low_paise,
            ));
            data.push(candle.quote(
                bar_type,
                if breakout { close_ns } else { close_ns - 1 },
                candle.high_paise,
            ));
            data.push(candle.quote(bar_type, close_ns, candle.close_paise));
        }
        data.push(candle.bar(bar_type));
    }
    if step {
        // A completed bar and the following open can share a simulation timestamp.
        // Submit them together so the engine can finalize that timestamp once.
        let mut remaining = data.as_slice();
        for candle in candles {
            let close_ns = candle.start_ns + minutes as u64 * MINUTE_NS;
            let boundary = remaining.partition_point(|row| row.ts_init().as_u64() <= close_ns);
            let (batch, rest) = remaining.split_at(boundary);
            engine.add_data(batch.to_vec(), None, true, true)?;
            engine.run(None, None, None, true)?;
            engine.clear_data();
            remaining = rest;
        }
        engine.end()?;
    } else {
        engine.add_data(data, None, true, true)?;
        engine.run(None, None, None, false)?;
    }

    let records = events.take();
    let cache = engine.kernel().cache.borrow();
    let cash = cache
        .account_for_venue(&instrument_id.venue)
        .and_then(|account| account.balance_total(Some(Currency::INR())));
    let open_units = cache
        .positions_open(None, None, None, None, None)
        .iter()
        .map(|p| p.quantity)
        .collect();
    Ok(Trace {
        records,
        cash,
        open_units,
    })
}

pub fn run_with_execution_quotes(
    candles: &[Candle],
    request: OrderRequest,
    cutoff_ns: u64,
) -> anyhow::Result<Trace> {
    run_probe(candles, request, Some(cutoff_ns), false)
}

pub fn step_with_execution_quotes(
    candles: &[Candle],
    request: OrderRequest,
    cutoff_ns: u64,
) -> anyhow::Result<Trace> {
    run_probe(candles, request, Some(cutoff_ns), true)
}
