//! One native cash venue per filter scenario. Only opening actions see an open quote;
//! resting exits see a complete, liquid five-minute window at its closing timestamp.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anyhow::{Context, ensure};
use nautilus_backtest::{
    config::{BacktestEngineConfig, SimulatedVenueConfig},
    engine::BacktestEngine,
};
use nautilus_common::actor::DataActor;
use nautilus_execution::models::{
    fee::{FeeModelHandle, FixedFeeModel, MakerTakerFeeModel},
    fill::{FillModel, FillModelHandle},
};
use nautilus_model::{
    accounts::Account,
    data::{BookOrder, Data, QuoteTick},
    enums::{AccountType, BookType, OmsType, OrderSide, OrderType},
    events::order::{any::OrderEventAny, filled::OrderFilled},
    identifiers::{InstrumentId, StrategyId},
    instruments::{Equity, Instrument, InstrumentAny},
    orderbook::OrderBook,
    orders::{Order, OrderAny},
    types::{Currency, Money, Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};
use trend_buddy_strategy_core::{
    Trade,
    intraday::BAR_MINUTES,
    replay::{CandleInput, NativeCandle, NativeCosts, NativeEvent, NativeSide},
};

use super::historical_backtest::{fill, note};

fn units(q: Quantity) -> u64 {
    // The instrument has whole-share lots, and each order was sized as a u64.
    (q.raw() / Quantity::from(1).raw()) as u64
}

fn price(paise: u64) -> anyhow::Result<Price> {
    format!("{}.{:02}", paise / 100, paise % 100)
        .parse()
        .map_err(anyhow::Error::msg)
}

fn inr(paise: u64) -> anyhow::Result<Money> {
    Money::from_str_exact(&format!("{}.{:02} INR", paise / 100, paise % 100))
        .map_err(anyhow::Error::msg)
}

struct WindowLiquidity {
    bar: Rc<Cell<Option<NativeCandle>>>,
    costs: NativeCosts,
}

impl FillModel for WindowLiquidity {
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
        bid: Option<Price>,
        ask: Option<Price>,
    ) -> anyhow::Result<Option<OrderBook>> {
        let mut book = OrderBook::new(instrument.id(), BookType::L2_MBP);
        let (side, px) = match order.order_side() {
            OrderSide::Buy => (OrderSide::Sell, ask.context("Missing entry ask")?),
            OrderSide::Sell => {
                let bid = bid.context("Missing sale bid")?;
                let px = if let Some(bar) = self.bar.get() {
                    if let Some(stop) = order.trigger_price() {
                        stop.min(price(self.costs.bid_ask(bar.open_paise)?.0)?)
                    } else {
                        let target = order.price().context("Missing target limit")?;
                        if bid <= target || Quantity::from(bar.volume) < order.leaves_qty() {
                            return Ok(Some(book));
                        }
                        target
                    }
                } else {
                    bid
                };
                (OrderSide::Buy, px)
            }
        };
        // Entry sizing already uses historical participation. Only the target
        // requires enough observed volume; the stop and flatten use a nonzero gate.
        book.add(
            BookOrder::new(side, px, order.leaves_qty(), 1),
            0,
            0,
            order.ts_init(),
        );
        Ok(Some(book))
    }
}

#[derive(Debug, Default)]
struct Trace {
    entry: Option<Trade>,
    fills: Vec<OrderFilled>,
    error: Option<String>,
}

#[derive(Debug)]
struct Breakout {
    core: StrategyCore,
    instruments: Vec<InstrumentId>,
    costs: NativeCosts,
    bar: Rc<Cell<Option<NativeCandle>>>,
    trace: Rc<RefCell<Trace>>,
}

nautilus_strategy!(Breakout, {
    fn on_order_event(&mut self, event: OrderEventAny) {
        let mut trace = self.trace.borrow_mut();
        match event {
            OrderEventAny::Filled(f) => trace.fills.push(f),
            OrderEventAny::Denied(_) | OrderEventAny::Rejected(_) | OrderEventAny::Expired(_) => {
                trace.error = Some(format!("Native breakout order: {event:?}"))
            }
            _ => {}
        }
    }
});

impl DataActor for Breakout {
    fn on_start(&mut self) -> anyhow::Result<()> {
        for id in self.instruments.clone() {
            self.subscribe_quotes(id, None, None);
        }
        Ok(())
    }

    fn on_quote(&mut self, q: &QuoteTick) -> anyhow::Result<()> {
        if self.bar.get().is_some() {
            return Ok(());
        }
        let id = q.instrument_id;
        let entry = self.trace.borrow_mut().entry.take();
        if let Some(trade) = entry {
            let stop = self
                .costs
                .bid_ask((trade.stop.context("No breakout stop")? * 100.).floor() as u64)?
                .0;
            let target = self
                .costs
                .bid_ask((trade.target.context("No breakout target")? * 100.).floor() as u64)?
                .0;
            let orders = self
                .order()
                .bracket()
                .instrument_id(id)
                .order_side(OrderSide::Buy)
                .quantity(Quantity::from(trade.legs[0].quantity))
                .tp_price(price(target)?)
                .sl_trigger_price(price(stop)?)
                .call();
            self.submit_order_list(orders, None, None, None)
        } else {
            self.cancel_all_orders(id, None, None, true, None)?;
            self.close_all_positions(id, None, None, None, None, None, None, None)
        }
    }
}

pub(super) struct Replay {
    engine: BacktestEngine,
    instruments: Vec<InstrumentId>,
    costs: NativeCosts,
    bar: Rc<Cell<Option<NativeCandle>>>,
    trace: Rc<RefCell<Trace>>,
    started: bool,
}

impl Replay {
    pub fn new(stocks: &[CandleInput], costs: NativeCosts, cash: u64) -> anyhow::Result<Self> {
        let mut engine = BacktestEngine::new(BacktestEngineConfig {
            bypass_logging: true,
            ..Default::default()
        })?;
        let instruments: Vec<InstrumentId> = stocks
            .iter()
            .map(|s| format!("{}.NSE", s.symbol).parse())
            .collect::<Result<_, _>>()?;
        let fee = if costs.charge_paise == 0 {
            FeeModelHandle::new(MakerTakerFeeModel::zero())
        } else {
            FeeModelHandle::new(FixedFeeModel::new(inr(costs.charge_paise)?, Some(true))?)
        };
        let bar = Rc::new(Cell::new(None));
        engine.add_venue(
            SimulatedVenueConfig::builder()
                .venue(instruments[0].venue)
                .oms_type(OmsType::Netting)
                .account_type(AccountType::Cash)
                .book_type(BookType::L1_MBP)
                .bar_execution(false)
                .starting_balances(vec![inr(cash)?])
                .fill_model(FillModelHandle::new(WindowLiquidity {
                    bar: bar.clone(),
                    costs,
                }))
                .fee_model(fee)
                .build()?,
        )?;
        for &id in &instruments {
            let stock = Equity::builder()
                .instrument_id(id)
                .raw_symbol(id.symbol)
                .currency(Currency::INR())
                .price_precision(2)
                .price_increment(price(1)?)
                .lot_size(Quantity::from(1))
                .ts_event(0.into())
                .ts_init(0.into())
                .build()?;
            engine.add_instrument(&stock.into_any())?;
        }
        let trace = Rc::new(RefCell::new(Trace::default()));
        engine.add_strategy(Breakout {
            core: StrategyCore::new(StrategyConfig {
                strategy_id: Some(StrategyId::from("OPENING-RANGE")),
                order_id_tag: Some("001".into()),
                ..Default::default()
            }),
            instruments: instruments.clone(),
            costs,
            bar: bar.clone(),
            trace: trace.clone(),
        })?;
        Ok(Self {
            engine,
            instruments,
            costs,
            bar,
            trace,
            started: false,
        })
    }

    pub fn shares(&self, i: usize) -> u64 {
        let cache = self.engine.kernel().cache.borrow();
        cache
            .positions_open(None, Some(&self.instruments[i]), None, None, None)
            .iter()
            .map(|p| units(p.quantity))
            .sum()
    }

    pub fn replay(
        &mut self,
        i: usize,
        c: NativeCandle,
        complete: bool,
        entry: Option<Trade>,
        cash: &mut u64,
        record: &mut impl FnMut(usize, NativeEvent),
    ) -> anyhow::Result<()> {
        let time = if complete {
            c.time + 60 * i64::from(BAR_MINUTES)
        } else {
            c.time
        };
        let ts = u64::try_from(time)?
            .checked_mul(1_000_000_000)
            .context("Timestamp overflow")?
            .into();
        let quote = |reference: u64| -> anyhow::Result<Data> {
            // Extremes only trigger the resting bracket. A low below the spread
            // is not a sale at that low: the book prices the stop at min(stop, open).
            let (bid, ask) = if complete {
                (
                    reference.saturating_sub(self.costs.slippage_paise).max(1),
                    reference,
                )
            } else {
                self.costs.bid_ask(reference)?
            };
            let size = Quantity::from(c.volume);
            Ok(Data::Quote(QuoteTick::new(
                self.instruments[i],
                price(bid)?,
                price(ask)?,
                size,
                size,
                ts,
                ts,
            )))
        };
        // Both quotes have the close timestamp. Low first preserves stop
        // priority without leaking a later open to the resting bracket.
        let data = if complete {
            vec![quote(c.low_paise)?, quote(c.high_paise)?]
        } else {
            vec![quote(c.open_paise)?]
        };
        self.bar.set(complete.then_some(c));
        let expected_buy = entry.is_some();
        self.trace.borrow_mut().entry = entry;
        self.engine.add_data(data, None, true, true)?;
        self.engine.run(None, None, None, true)?;
        self.started = true;
        self.engine.clear_data();
        let mut trace = self.trace.borrow_mut();
        if let Some(error) = trace.error.take() {
            anyhow::bail!("{error}");
        }
        ensure!(
            trace.fills.len() == 1 || (complete && trace.fills.is_empty()),
            "Unexpected native breakout fills: {:?}",
            trace.fills
        );
        for f in trace.fills.drain(..) {
            ensure!(
                (f.order_side == OrderSide::Buy) == expected_buy
                    && f.ts_event == ts
                    && f.instrument_id == self.instruments[i]
                    && f.commission == Some(inr(self.costs.charge_paise)?),
                "Unexpected native breakout fill: {f:?}"
            );
            if complete {
                record(
                    i,
                    note(if f.order_type == OrderType::Limit {
                        "target"
                    } else {
                        "stop"
                    }),
                );
            }
            let side = if f.order_side == OrderSide::Buy {
                NativeSide::Buy
            } else {
                NativeSide::Sell
            };
            let px = u64::try_from(f.last_px.raw() / price(1)?.raw())?;
            record(i, fill(time, side, px, units(f.last_qty), self.costs));
            let balance = self
                .engine
                .kernel()
                .cache
                .borrow()
                .account_for_venue(&f.instrument_id.venue)
                .and_then(|a| a.balance_total(Some(Currency::INR())))
                .context("Missing native breakout account")?;
            *cash = u64::try_from(balance.raw() / inr(1)?.raw())?;
        }
        Ok(())
    }

    pub fn finish(&mut self) -> anyhow::Result<()> {
        if self.started {
            self.engine.end()?;
        }
        Ok(())
    }
}
