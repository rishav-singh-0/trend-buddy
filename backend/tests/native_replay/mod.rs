pub mod infosys_gap;

use std::{cell::RefCell, rc::Rc};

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
    data::{Bar, BarSpecification, BarType, Data},
    enums::{
        AccountType, AggregationSource, BarAggregation, BookType, OmsType, OrderSide, PriceType,
    },
    events::order::any::OrderEventAny,
    identifiers::{ClientOrderId, InstrumentId, StrategyId},
    instruments::{Equity, Instrument},
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};

const PROBE_ORDER_ID: &str = "PROBE-ORDER";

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
        let close_ns = (self.start_ns + MINUTE_NS).into();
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
}

#[derive(Debug)]
pub struct Trace {
    pub records: Vec<Record>,
}

#[derive(Debug)]
pub enum Record {
    Decision {
        close_ns: u64,
        previous_close: Option<Price>,
        close: Price,
        submitted: bool,
    },
    Order(OrderEventAny),
}

impl Trace {
    pub fn expect_signal(&self, expected_close_ns: u64) {
        let signals: Vec<_> = self
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Decision {
                    close_ns,
                    submitted: true,
                    ..
                } => Some(*close_ns),
                _ => None,
            })
            .collect();
        assert_eq!(signals, [expected_close_ns], "{}", self.describe());
    }

    pub fn probe_order_events(&self) -> impl Iterator<Item = &OrderEventAny> {
        self.records.iter().filter_map(|record| match record {
            Record::Order(event)
                if event.client_order_id() == ClientOrderId::from(PROBE_ORDER_ID) =>
            {
                Some(event)
            }
            _ => None,
        })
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
                    submitted,
                } => {
                    let _ = writeln!(
                        output,
                        "decision at {close_ns}: previous={previous_close:?} close={close} submit={submitted}"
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
            }
        }
        output
    }
}

#[derive(Debug)]
struct ReplayStrategy {
    core: StrategyCore,
    bar_type: BarType,
    request: OrderRequest,
    previous_close: Option<Price>,
    events: Rc<RefCell<Vec<Record>>>,
}

nautilus_strategy!(ReplayStrategy, {
    fn on_order_event(&mut self, event: OrderEventAny) {
        self.events.borrow_mut().push(Record::Order(event));
    }
});

impl DataActor for ReplayStrategy {
    fn on_start(&mut self) -> anyhow::Result<()> {
        self.subscribe_bars(self.bar_type, None, None);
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
        };
        if !matches!(self.request, OrderRequest::MarketAt { .. }) || submit {
            self.events.borrow_mut().push(Record::Decision {
                close_ns,
                previous_close,
                close: bar.close,
                submitted: submit,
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
            let seed = self.order().market(
                bar.instrument_id(),
                OrderSide::Buy,
                Quantity::from(1),
                None,
                None,
                None,
                None,
                None,
                None,
                Some(ClientOrderId::from("SEED-HOLDING")),
            );
            self.submit_order(seed, None, None, None)?;
        }
        if submit {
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
                _ => self.order().market(
                    bar.instrument_id(),
                    OrderSide::Buy,
                    Quantity::from(1),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    order_id,
                ),
            };
            self.submit_order(order, None, None, None)?;
        }
        Ok(())
    }
}

pub fn run(candles: &[Candle], request: OrderRequest) -> anyhow::Result<Trace> {
    let instrument_id = InstrumentId::from("INFY.NSE");
    let bar_type = BarType::new(
        instrument_id,
        BarSpecification::new(1, BarAggregation::Minute, PriceType::Last),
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
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(instrument_id.venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .starting_balances(vec![Money::from("2000 INR")])
            .fill_model(FillModelHandle::new(DefaultFillModel::new(
                0.0,
                0.0,
                Some(0),
            )?))
            .fee_model(FeeModelHandle::new(MakerTakerFeeModel::zero()))
            .build()?,
    )?;
    engine.add_instrument(&instrument.into_any())?;
    let events = Rc::new(RefCell::new(Vec::new()));
    engine.add_strategy(ReplayStrategy {
        core: StrategyCore::new(StrategyConfig {
            strategy_id: Some(StrategyId::from("REPLAY-PROBE")),
            order_id_tag: Some("001".to_owned()),
            ..Default::default()
        }),
        bar_type,
        request,
        previous_close: None,
        events: Rc::clone(&events),
    })?;
    engine.add_data(
        candles.iter().map(|candle| candle.bar(bar_type)).collect(),
        None,
        true,
        true,
    )?;
    engine.run(None, None, None, false)?;

    let records = events.take();
    Ok(Trace { records })
}
