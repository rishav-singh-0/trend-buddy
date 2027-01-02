//! Replay only tradable opening quotes. Native exchange status changes also drive
//! ex-date entitlement, close payments and native balance snapshots on gap days.

use super::*;
use nautilus_backtest::{
    config::{BacktestEngineConfig, SimulatedVenueConfig},
    engine::BacktestEngine,
    modules::{
        AccountAdjustmentOutcome, ExchangeContext, SimulationModule, SimulationModuleHandle,
        SimulationModuleResult,
    },
};
use nautilus_common::actor::DataActor;
use nautilus_core::UnixNanos;
use nautilus_execution::models::fee::{FeeModelHandle, FixedFeeModel, MakerTakerFeeModel};
use nautilus_model::{
    accounts::Account,
    data::{Data, InstrumentStatus, QuoteTick},
    enums::{AccountType, BookType, MarketStatusAction, OmsType, OrderSide, TimeInForce},
    events::order::any::OrderEventAny,
    identifiers::{ClientOrderId, InstrumentId, StrategyId},
    instruments::{Equity, Instrument},
    types::{Currency, Money, Price, Quantity, quantity::QUANTITY_MAX},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{Strategy, StrategyConfig, StrategyCore},
};
use std::{cell::RefCell, rc::Rc};

fn inr(paise: u64) -> anyhow::Result<Money> {
    Money::from_str_exact(&format!("{}.{:02} INR", paise / 100, paise % 100))
        .map_err(anyhow::Error::msg)
}

fn price(paise: u64) -> anyhow::Result<Price> {
    format!("{}.{:02}", paise / 100, paise % 100)
        .parse()
        .map_err(anyhow::Error::msg)
}

fn balance(money: Option<Money>) -> anyhow::Result<u64> {
    let amount = money.context("Missing native INR balance")?.as_decimal();
    ensure!(
        amount.scale() == 2,
        "Expected native INR at paise precision"
    );
    Ok(amount.mantissa().try_into()?)
}

fn paise(price: Price) -> anyhow::Result<u64> {
    let value = price.as_decimal();
    ensure!(
        value.scale() == 2,
        "Expected native ETF price at paise precision"
    );
    Ok(value.mantissa().try_into()?)
}

#[derive(Default)]
struct Evidence {
    events: BTreeMap<i64, NativeEvent>,
    snapshots: BTreeMap<u64, Snapshot>,
    error: Option<anyhow::Error>,
    pending: Option<(ClientOrderId, Quantity)>,
}
#[derive(Clone, Copy)]
struct Snapshot {
    cash: u64,
    shares: u64,
    unpaid: u64,
}

struct Distributions {
    schedule: BTreeMap<u64, (NaiveDate, MarketStatusAction)>,
    observations: Rc<Observations>,
    unpaid: RefCell<BTreeMap<NaiveDate, u64>>,
    evidence: Rc<RefCell<Evidence>>,
}

impl SimulationModule for Distributions {
    fn pre_process(&self, _: &Data) -> anyhow::Result<()> {
        Ok(())
    }

    fn process(
        &self,
        now: UnixNanos,
        ctx: &ExchangeContext,
    ) -> anyhow::Result<SimulationModuleResult> {
        let Some(&(day, action)) = self.schedule.get(&now.as_u64()) else {
            return Ok(SimulationModuleResult::NotReady);
        };
        let shares = ctx
            .cache
            .positions_open(None, None, None, None, None)
            .first()
            .map_or(Ok(0u64), |p| u64::try_from(p.quantity.as_decimal()))?;
        let mut unpaid = self.unpaid.borrow_mut();
        if action == MarketStatusAction::PreOpen {
            for d in self
                .observations
                .distributions
                .iter()
                .filter(|d| d.ex_date == day)
            {
                let amount = shares
                    .checked_mul(d.paise_per_unit)
                    .context("Distribution overflow")?;
                let entry = unpaid.entry(d.payment_date).or_default();
                *entry = entry.checked_add(amount).context("Distribution overflow")?;
            }
        }
        if matches!(
            action,
            MarketStatusAction::PreOpen | MarketStatusAction::Close
        ) {
            let mut adjustments = Vec::new();
            while unpaid.first_key_value().is_some_and(|(&date, _)| {
                date < day || (date == day && action == MarketStatusAction::Close)
            }) {
                let amount = unpaid.pop_first().unwrap().1;
                if amount > 0 {
                    adjustments.push(inr(amount)?);
                }
            }
            return Ok(SimulationModuleResult::Completed(adjustments));
        }
        let cash = balance(
            ctx.cache
                .account_for_venue(&ctx.venue)
                .and_then(|a| a.balance_total(Some(Currency::INR()))),
        )?;
        self.evidence.borrow_mut().snapshots.insert(
            now.as_u64(),
            Snapshot {
                cash,
                shares,
                unpaid: unpaid
                    .values()
                    .try_fold(0u64, |n, v| n.checked_add(*v))
                    .context("Distribution overflow")?,
            },
        );
        Ok(SimulationModuleResult::NotReady)
    }

    fn acknowledge(&self, outcomes: &[AccountAdjustmentOutcome]) -> anyhow::Result<()> {
        ensure!(
            outcomes
                .iter()
                .all(|o| matches!(o, AccountAdjustmentOutcome::Applied)),
            "Distribution adjustment failed: {outcomes:?}"
        );
        Ok(())
    }

    fn log_diagnostics(&self) -> anyhow::Result<()> {
        Ok(())
    }

    fn reset(&self) -> anyhow::Result<()> {
        self.unpaid.borrow_mut().clear();
        Ok(())
    }
}

struct CalendarStrategy {
    core: StrategyCore,
    instrument: InstrumentId,
    observations: Rc<Observations>,
    settings: Rc<Settings>,
    costs: NativeCosts,
    scenario: Scenario,
    due: Option<NaiveDate>,
    missing: BTreeMap<i64, NaiveDate>,
    evidence: Rc<RefCell<Evidence>>,
}

impl std::fmt::Debug for CalendarStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalendarStrategy")
            .field("instrument", &self.instrument)
            .field("due", &self.due)
            .finish_non_exhaustive()
    }
}

nautilus_strategy!(CalendarStrategy, {
    fn on_order_event(&mut self, event: OrderEventAny) {
        let result = match event {
            OrderEventAny::Filled(fill) => self.fill(fill),
            OrderEventAny::Denied(_)
            | OrderEventAny::Canceled(_)
            | OrderEventAny::Rejected(_)
            | OrderEventAny::Expired(_) => Err(anyhow::anyhow!("Unfilled ETF order: {event:?}")),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.evidence.borrow_mut().error.get_or_insert(error);
        }
    }
});

impl DataActor for CalendarStrategy {
    fn on_start(&mut self) -> anyhow::Result<()> {
        self.subscribe_instrument_status(self.instrument, None, None);
        self.subscribe_quotes(self.instrument, None, None);
        Ok(())
    }

    fn on_instrument_status(&mut self, status: &InstrumentStatus) -> anyhow::Result<()> {
        if status.action == MarketStatusAction::Trading {
            let time = (status.ts_event.as_u64() / 1_000_000_000) as i64;
            if let Some(day) = self.missing.remove(&time) {
                self.evidence.borrow_mut().events.insert(
                    time,
                    NativeEvent::Skipped {
                        required_candles: 1,
                        consecutive_candles: 0,
                        reason: if self.due.is_some_and(|d| d <= day) {
                            "Exit delayed: no tradable opening"
                        } else {
                            "No tradable opening"
                        }
                        .into(),
                    },
                );
            }
        }
        Ok(())
    }

    fn on_quote(&mut self, quote: &QuoteTick) -> anyhow::Result<()> {
        if let Err(error) = self.open(quote) {
            self.evidence.borrow_mut().error.get_or_insert(error);
        }
        Ok(())
    }
}

impl CalendarStrategy {
    fn fill(&self, fill: nautilus_model::events::order::filled::OrderFilled) -> anyhow::Result<()> {
        let mut evidence = self.evidence.borrow_mut();
        ensure!(
            evidence.pending.take() == Some((fill.client_order_id, fill.last_qty)),
            "Unexpected or partial ETF fill"
        );
        let time = (fill.ts_event.as_u64() / 1_000_000_000) as i64;
        let charges = fill.commission.map_or(Ok(0), |m| balance(Some(m)))?;
        ensure!(charges == self.costs.charge_paise, "Incorrect ETF charge");
        evidence.events.insert(
            time,
            NativeEvent::Fill {
                order_id: fill.client_order_id.to_string(),
                side: if fill.order_side == OrderSide::Buy {
                    NativeSide::Buy
                } else {
                    NativeSide::Sell
                },
                shares: fill.last_qty.as_decimal().try_into()?,
                price_paise: paise(fill.last_px)?,
                charges_paise: charges.try_into()?,
                charge_breakdown: None,
                slippage_paise: self.costs.slippage_paise,
                execution_candle_time: time,
                cutoff: false,
            },
        );
        Ok(())
    }

    fn open(&mut self, quote: &QuoteTick) -> anyhow::Result<()> {
        let time = (quote.ts_event.as_u64() / 1_000_000_000) as i64;
        let session_date = date(time)?;
        let opening = self.observations.opening(time)?;
        let settings = &self.settings;
        let costs = self.costs;
        let due = self.due;
        let scenario = self.scenario;
        let cash = balance(
            self.cache()
                .account_for_venue(&self.instrument.venue)
                .and_then(|a| a.balance_free(Some(Currency::INR()))),
        )?;
        let shares = self
            .cache()
            .positions_open(None, None, None, None, None)
            .first()
            .map_or(Ok(0u64), |p| u64::try_from(p.quantity.as_decimal()))?;
        let ask: u64 = paise(quote.ask_price)?;
        let calendar: Vec<_> = opening
            .calendar
            .sessions
            .iter()
            .enumerate()
            .map(|(index, day)| Session {
                date: day.date,
                ordinal: index as u32,
                shortened: day.shortened,
            })
            .collect();
        let view = EtfOpen::new(
            ask as f64,
            cash as f64,
            opening.median_turnover_paise,
            costs.charge_paise as f64,
            true,
        );
        let decision = match scenario {
            Scenario::Strategy => {
                evaluate_open(opening.index as u32, &calendar, &view, due, settings)
            }
            Scenario::BuyAndHold if shares == 0 => trend_buddy_strategy_core::etf::buy(
                &EtfOpen::new(
                    ask as f64,
                    cash as f64,
                    cash as f64,
                    costs.charge_paise as f64,
                    true,
                ),
                1.0,
                None,
                1.0,
            ),
            Scenario::MidMonth if due.is_some_and(|date| session_date >= date) => {
                trend_buddy_strategy_core::exit(
                    vec![ETF.into()],
                    Execution::Now,
                    "calendar control exit",
                )
            }
            Scenario::MidMonth if due.is_none() => {
                let index = opening.index;
                let session_in_month = calendar[..=index]
                    .iter()
                    .rev()
                    .take_while(|day| day.date.month() == session_date.month())
                    .count();
                match calendar.get(index + settings.count(&MONTH_EXIT)) {
                    Some(exit) if session_in_month == CONTROL_ENTRY_SESSION && !exit.shortened => {
                        trend_buddy_strategy_core::etf::buy(
                            &view,
                            1.0,
                            Some(Execution::DateOpen(exit.date)),
                            settings.number(&PARTICIPATION),
                        )
                    }
                    _ => trend_buddy_strategy_core::hold("outside the control window"),
                }
            }
            _ => trend_buddy_strategy_core::hold("position retained"),
        };
        let (side, qty) = match decision {
            Decision::Enter { trades } => {
                let trade = &trades[0];
                self.due = match trade.exit_at {
                    Some(Execution::DateOpen(d)) => Some(d),
                    None if matches!(scenario, Scenario::BuyAndHold) => None,
                    _ => anyhow::bail!("ETF strategy returned no dated exit"),
                };
                (
                    OrderSide::Buy,
                    trade.legs[0]
                        .quantity
                        .min(cash.saturating_sub(costs.charge_paise) / ask),
                )
            }
            Decision::Exit { .. } => {
                self.due = None;
                (OrderSide::Sell, shares)
            }
            Decision::Skip { reason } => {
                self.evidence.borrow_mut().events.insert(
                    time,
                    NativeEvent::Skipped {
                        required_candles: 0,
                        consecutive_candles: 0,
                        reason: reason.into(),
                    },
                );
                return Ok(());
            }
            _ => return Ok(()),
        };
        ensure!(qty > 0, "ETF order cannot be funded");
        let id = ClientOrderId::from(format!("ETF-{time}").as_str());
        ensure!(
            qty <= QUANTITY_MAX as u64,
            "ETF quantity exceeds native limits"
        );
        let quantity = Quantity::from(qty);
        let order = self.order().market(
            self.instrument,
            side,
            quantity,
            Some(TimeInForce::Ioc),
            None,
            None,
            None,
            None,
            None,
            Some(id),
        );
        self.evidence.borrow_mut().pending = Some((id, quantity));
        self.submit_order(order, None, None, None)
    }
}

fn ns(time: i64) -> anyhow::Result<u64> {
    u64::try_from(time)?
        .checked_mul(1_000_000_000)
        .context("ETF timestamp overflow")
}

pub(super) fn simulate(
    stock: &CandleInput,
    observations: &Rc<Observations>,
    settings: &Rc<Settings>,
    costs: NativeCosts,
    cash: u64,
    scenario: Scenario,
) -> anyhow::Result<Vec<NativeFrame>> {
    let instrument = InstrumentId::from("NIFTYBEES.NSE");
    let mut engine = BacktestEngine::new(BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    })?;
    let evidence = Rc::new(RefCell::new(Evidence::default()));
    let mut schedule = BTreeMap::new();
    let mut data = Vec::new();
    let mut missing = BTreeMap::new();
    for window in &stock.windows {
        let day = date(window.start)?;
        let open = ns(window.start)?;
        let close = ns(window.end)?;
        // Establish entitlement before matching. Read back native cash after the
        // close adjustment, including sessions without a tradable opening.
        for (ts, action) in [
            (
                open.checked_sub(1).context("Invalid open")?,
                MarketStatusAction::PreOpen,
            ),
            (open, MarketStatusAction::Trading),
            (close, MarketStatusAction::Close),
            (close + 1, MarketStatusAction::PostClose),
        ] {
            schedule.insert(ts, (day, action));
            data.push(Data::InstrumentStatus(InstrumentStatus::new(
                instrument,
                action,
                ts.into(),
                ts.into(),
                None,
                None,
                None,
                None,
                None,
            )));
        }
        let candle = stock
            .candles
            .binary_search_by_key(&window.start, |c| c.time)
            .ok()
            .map(|i| stock.candles[i]);
        if let Some(c) = candle.filter(|c| c.volume > 0) {
            let (bid, ask) = costs.bid_ask(c.open_paise)?;
            // Opening liquidity is a gate; prior turnover, not this minute's volume, caps units.
            let depth = Quantity::from(QUANTITY_MAX as u64);
            data.push(Data::Quote(QuoteTick::new(
                instrument,
                price(bid)?,
                price(ask)?,
                depth,
                depth,
                open.into(),
                open.into(),
            )));
        } else {
            missing.insert(window.start, day);
        }
    }
    let module = Distributions {
        schedule,
        observations: observations.clone(),
        unpaid: RefCell::default(),
        evidence: evidence.clone(),
    };
    let fees = if costs.charge_paise == 0 {
        FeeModelHandle::new(MakerTakerFeeModel::zero())
    } else {
        FeeModelHandle::new(FixedFeeModel::new(inr(costs.charge_paise)?, Some(true))?)
    };
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(instrument.venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .starting_balances(vec![inr(cash)?])
            .modules(vec![SimulationModuleHandle::new(module)])
            .fee_model(fees)
            .build()?,
    )?;
    let equity = Equity::builder()
        .instrument_id(instrument)
        .raw_symbol(instrument.symbol)
        .currency(Currency::INR())
        .price_precision(2)
        .price_increment(price(1)?)
        .lot_size(Quantity::from(1))
        .ts_event(0.into())
        .ts_init(0.into())
        .build()?;
    engine.add_instrument(&equity.into_any())?;
    engine.add_strategy(CalendarStrategy {
        core: StrategyCore::new(StrategyConfig {
            strategy_id: Some(StrategyId::from("ETF-001")),
            order_id_tag: Some("001".into()),
            ..Default::default()
        }),
        instrument,
        observations: observations.clone(),
        settings: settings.clone(),
        costs,
        scenario,
        due: None,
        evidence: evidence.clone(),
        missing,
    })?;
    engine.add_data(data, None, true, true)?;
    engine.run(None, None, None, false)?;
    let mut trace = evidence.borrow_mut();
    if let Some(error) = trace.error.take() {
        return Err(error);
    }
    ensure!(trace.pending.is_none(), "Unresolved ETF order");
    let mut frames = Vec::new();
    let mut mark = 0;
    let mut candles = stock.candles.iter().copied().peekable();
    for window in &stock.windows {
        let mut events = trace
            .events
            .remove(&window.start)
            .into_iter()
            .collect::<Vec<_>>();
        let opening = trace
            .snapshots
            .get(&ns(window.start)?)
            .context("Missing opening balance")?;
        let closing = trace
            .snapshots
            .get(&(ns(window.end)? + 1))
            .context("Missing closing balance")?;
        for time in (window.start + 60..=window.end).step_by(60) {
            let candle = candles.next_if(|c| c.time == time - 60);
            if let Some(c) = candle {
                mark = c.close_paise;
            }
            let Snapshot {
                cash,
                shares,
                unpaid,
            } = if time == window.end {
                *closing
            } else {
                *opening
            };
            let equity =
                u128::from(cash) + u128::from(shares) * u128::from(mark) + u128::from(unpaid);
            frames.push(NativeFrame {
                time,
                candle: None,
                events: Vec::new(),
                cash_paise: cash,
                spendable_cash_paise: cash,
                shares,
                equity_paise: equity.try_into()?,
                stock_pool: Some(StockPoolFrame {
                    stocks: vec![StockFrame {
                        symbol: ETF.into(),
                        candle,
                        shares,
                    }],
                    events: std::mem::take(&mut events)
                        .into_iter()
                        .map(|event| StockEvent {
                            symbol: ETF.into(),
                            event,
                        })
                        .collect(),
                }),
            });
        }
    }
    ensure!(
        trace.events.is_empty(),
        "ETF event outside opening schedule"
    );
    Ok(frames)
}
