use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::mpsc as sync, thread};

use anyhow::{Context, Result, bail, ensure};
use nautilus_common::{
    cache::Cache,
    clients::ExecutionClient,
    clock::VirtualClock,
    live::set_exec_event_sender,
    messages::{
        ExecutionEvent,
        execution::{SubmitOrder, TradingCommand},
    },
    msgbus::{self, MessagingSwitchboard, TypedIntoHandler},
    throttler::RateLimit,
};
use nautilus_core::{DurationNanos, UUID4, UnixNanos};
use nautilus_execution::{
    client::core::ExecutionClientCore,
    models::fee::{FeeModelAny, MakerTakerFeeModel},
};
use nautilus_model::{
    accounts::{AccountAny, CashAccount},
    data::QuoteTick,
    enums::{AccountType, BookType, CurrencyType, OrderSide, OrderStatus, TimeInForce},
    events::{AccountState, OrderEventAny},
    identifiers::{
        AccountId, ClientId, ClientOrderId, InstrumentId, StrategyId, Symbol, TraderId, Venue,
    },
    instruments::{Equity, InstrumentAny},
    orders::{MarketOrder, Order, OrderAny},
    types::{
        AccountBalance, Currency, Money, Price, Quantity, fixed::FIXED_PRECISION, price::PriceRaw,
        quantity::QuantityRaw,
    },
};
use nautilus_portfolio::Portfolio;
use nautilus_risk::engine::{RiskEngine, config::RiskEngineConfig};
use nautilus_sandbox::{SandboxExecutionClient, SandboxExecutionClientConfig};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

/// The current bid and offer, with the original displayed size on each side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    pub bid_paise: u64,
    pub ask_paise: u64,
    pub bid_shares: u64,
    pub ask_shares: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub price_paise: u64,
    pub shares: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub fills: Vec<Fill>,
    pub canceled_shares: u64,
}

const PRICE_PRECISION: u8 = 2;
const PRICE_SCALE: PriceRaw = PriceRaw::pow(10, (FIXED_PRECISION - PRICE_PRECISION) as u32);
const QUANTITY_SCALE: QuantityRaw = QuantityRaw::pow(10, FIXED_PRECISION as u32);

#[derive(Default)]
pub struct Matcher {
    worker: Option<Worker>,
    frame: u64,
}

struct Worker {
    commands: sync::Sender<Request>,
    responses: sync::Receiver<Result<Match>>,
}

struct Request {
    tick: QuoteTick,
    side: OrderSide,
    requested: Quantity,
    buying_power: i64,
}

impl Matcher {
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    pub fn match_ioc(
        &mut self,
        instrument: &str,
        side: Side,
        shares: u64,
        quote: Quote,
        buying_power: i64,
    ) -> Result<Match> {
        ensure!(shares > 0, "paper order must request at least one share");
        ensure!(
            quote.bid_paise > 0 && quote.bid_paise <= quote.ask_paise,
            "paper quote must have positive, uncrossed bid and ask prices"
        );
        let price = |paise| -> Result<Price> {
            Ok(Price::from_mantissa_exponent_checked(
                i64::try_from(paise).context("paper price exceeds the native range")?,
                -(PRICE_PRECISION as i8),
                PRICE_PRECISION,
            )?)
        };
        let quantity = |shares| -> Result<Quantity> {
            Ok(Quantity::from_mantissa_exponent_checked(shares, 0, 0)?)
        };
        let requested = quantity(shares)?;
        let instrument_id = InstrumentId::new(Symbol::new_checked(instrument)?, Venue::new("SIM"));
        let tick = QuoteTick::new_checked(
            instrument_id,
            price(quote.bid_paise)?,
            price(quote.ask_paise)?,
            quantity(quote.bid_shares)?,
            quantity(quote.ask_shares)?,
            UnixNanos::from(self.frame + 1),
            UnixNanos::from(self.frame + 1),
        )?;
        let (order_side, expected_price, capacity) = match side {
            Side::Buy => (OrderSide::Buy, quote.ask_paise, quote.ask_shares),
            Side::Sell => (OrderSide::Sell, quote.bid_paise, quote.bid_shares),
        };
        if capacity == 0 {
            return Ok(Match {
                fills: Vec::new(),
                canceled_shares: shares,
            });
        }

        // Each account owns its thread-local Nautilus event routing.
        if self.worker.is_none() {
            let (commands, requests) = sync::channel();
            let (results, responses) = sync::channel();
            thread::Builder::new()
                .name("paper-ioc".into())
                .spawn(move || {
                    if let Err(error) = serve(requests, &results) {
                        let _ = results.send(Err(error));
                    }
                })?;
            self.worker = Some(Worker {
                commands,
                responses,
            });
        }
        let worker = self.worker.as_ref().unwrap();
        worker
            .commands
            .send(Request {
                tick,
                side: order_side,
                requested,
                buying_power,
            })
            .map_err(|_| anyhow::anyhow!("paper sandbox stopped"))?;
        let result = worker.responses.recv()??;
        let expected_shares = shares
            .checked_sub(result.canceled_shares)
            .context("invalid canceled shares")?;
        ensure!(
            expected_shares <= capacity
                && result
                    .fills
                    .iter()
                    .all(|fill| fill.price_paise == expected_price)
                && result
                    .fills
                    .iter()
                    .try_fold(0u64, |total, fill| total.checked_add(fill.shares))
                    == Some(expected_shares),
            "native IOC result exceeds or differs from executable quote liquidity"
        );
        Ok(result)
    }
}

fn serve(requests: sync::Receiver<Request>, results: &sync::Sender<Result<Match>>) -> Result<()> {
    let currency = Currency::new("INR", 2, 356, "Indian Rupee", CurrencyType::Fiat);
    let trader_id = TraderId::from("PAPER-001");
    let account_id = AccountId::from("SIM-001");
    let client_id = ClientId::new("PAPER-SANDBOX");
    let config = SandboxExecutionClientConfig::builder()
        .account_id(account_id)
        .venue(Venue::new("SIM"))
        .base_currency(currency)
        // Matching alone must not settle a second ledger. Risk checks the
        // durable cash snapshot; the run owns and authorizes its inventory.
        .account_type(AccountType::Margin)
        .book_type(BookType::L1_MBP)
        .fee_model(FeeModelAny::MakerTaker(MakerTakerFeeModel::zero()))
        .bar_execution(false)
        .trade_execution(false)
        .liquidity_consumption(true)
        .build();
    let cache = Rc::new(RefCell::new(Cache::default()));
    let core = ExecutionClientCore::new(
        trader_id,
        client_id,
        config.venue,
        config.oms_type,
        account_id,
        config.account_type,
        config.base_currency,
        cache.clone(),
    );
    let (sender, mut events) = mpsc::unbounded_channel();
    set_exec_event_sender(sender);
    let clock = Rc::new(RefCell::new(VirtualClock::new()));
    let mut client = SandboxExecutionClient::new(core, config, clock.clone(), cache.clone())?;
    client.start()?;

    // Paper IOCs are synchronous. Give each dispatch its own risk tick;
    // the matching clock counts shared quote frames, not wall-clock seconds.
    let risk_clock = Rc::new(RefCell::new(VirtualClock::new()));
    let portfolio = Portfolio::new(risk_clock.clone(), cache.clone(), None);
    let config = RiskEngineConfig::builder()
        .max_order_submit(RateLimit::new(1, DurationNanos::new(1)))
        .build()?;
    let mut risk = RiskEngine::new(config, portfolio, risk_clock.clone(), cache.clone());
    let (approved, decisions) = sync::channel();
    let denied = approved.clone();
    msgbus::register_trading_command_endpoint(
        MessagingSwitchboard::exec_engine_queue_execute(),
        TypedIntoHandler::from(move |cmd: TradingCommand| {
            let _ = approved.send(Ok(cmd));
        }),
    );
    msgbus::register_order_event_endpoint(
        MessagingSwitchboard::exec_engine_process(),
        TypedIntoHandler::from(move |event: OrderEventAny| {
            let _ = denied.send(Err(event));
        }),
    );
    cache.borrow_mut().add_client_account(client_id, account_id);
    let mut frame = None;
    let mut seen = HashSet::new();
    for (index, request) in requests.into_iter().enumerate() {
        let quote = request.tick;
        let instrument_id = quote.instrument_id;
        let side = request.side;
        let quantity = request.requested;
        if frame != Some(quote.ts_init) {
            // rc12 retains consumed L1 size at unchanged prices. Every new
            // recording frame is an independent snapshot; all IOCs are final.
            if frame.is_some() {
                client.reset();
            }
            let _ = clock.borrow_mut().advance_time(quote.ts_init, true);
            seen.clear();
            frame = Some(quote.ts_init);
        }
        if cache.borrow().instrument(&instrument_id).is_none() {
            let instrument = Equity::builder()
                .instrument_id(instrument_id)
                .raw_symbol(instrument_id.symbol)
                .currency(currency)
                .price_precision(PRICE_PRECISION)
                .price_increment(Price::from_mantissa_exponent_checked(
                    1,
                    -(PRICE_PRECISION as i8),
                    PRICE_PRECISION,
                )?)
                .lot_size(Quantity::from(1))
                .ts_event(quote.ts_event)
                .ts_init(quote.ts_init)
                .build()?;
            cache
                .borrow_mut()
                .add_instrument(InstrumentAny::Equity(instrument))?;
        }
        if seen.insert(instrument_id) {
            cache.borrow_mut().add_quote(quote)?;
            client.process_quote_tick(&quote)?;
        }
        let ts_arrival = quote.ts_init;
        let order = OrderAny::Market(MarketOrder::new_checked(
            trader_id,
            StrategyId::new("PAPER-001"),
            instrument_id,
            ClientOrderId::new(UUID4::new().to_string()),
            side,
            quantity,
            TimeInForce::Ioc,
            UUID4::new(),
            ts_arrival,
            false,
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )?);
        let command = SubmitOrder::from_order(
            &order,
            trader_id,
            Some(client_id),
            None,
            UUID4::new(),
            ts_arrival,
        );
        let order_id = order.client_order_id();
        cache
            .borrow_mut()
            .add_order(order, None, Some(client_id), false)?;
        let command = if side == OrderSide::Buy {
            // The account snapshot already excludes other pending buys. Do not
            // accumulate native account events or apply IOC fills a second time.
            let free = Money::from_raw_checked(
                PriceRaw::from(request.buying_power)
                    .checked_mul(PRICE_SCALE)
                    .context("paper cash out of range")?,
                currency,
            )?;
            let state = AccountState::new(
                account_id,
                AccountType::Cash,
                vec![AccountBalance::new(free, Money::zero(currency), free)],
                vec![],
                true,
                UUID4::new(),
                ts_arrival,
                ts_arrival,
                Some(currency),
            );
            cache
                .borrow_mut()
                .update_account_owned(AccountAny::Cash(CashAccount::new(state, true, false)))?;
            let _ = risk_clock
                .borrow_mut()
                .advance_time(UnixNanos::from(index as u64 + 1), true);
            risk.execute(TradingCommand::SubmitOrder(command));
            match decisions.try_recv()? {
                Ok(TradingCommand::SubmitOrder(approved))
                    if approved.client_order_id == order_id =>
                {
                    approved
                }
                Err(OrderEventAny::Denied(event)) if event.client_order_id == order_id => {
                    cache.borrow_mut().purge_order(order_id, false)?;
                    results.send(Err(anyhow::Error::msg(event)))?;
                    continue;
                }
                _ => bail!("unexpected native risk decision"),
            }
        } else {
            command
        };
        client.submit_order(command)?;

        let mut fills = Vec::new();
        while let Ok(event) = events.try_recv() {
            let ExecutionEvent::Order(event) = event else {
                continue;
            };
            ensure!(
                event.client_order_id() == order_id,
                "unexpected native order event"
            );
            match &event {
                OrderEventAny::Filled(fill) => {
                    ensure!(
                        fill.last_px.raw() % PRICE_SCALE == 0
                            && fill.last_qty.raw() % QUANTITY_SCALE == 0,
                        "native IOC fill did not preserve whole paise and shares"
                    );
                    fills.push(Fill {
                        price_paise: u64::try_from(fill.last_px.raw() / PRICE_SCALE)?,
                        shares: u64::try_from(fill.last_qty.raw() / QUANTITY_SCALE)?,
                    });
                }
                OrderEventAny::Rejected(rejected) => {
                    bail!("native paper order rejected: {}", rejected.reason)
                }
                _ => {}
            }
            cache.borrow_mut().update_order(&event)?;
        }
        let order = cache.borrow().try_order_owned(&order_id)?;
        ensure!(
            matches!(order.status(), OrderStatus::Filled | OrderStatus::Canceled),
            "native IOC order did not reach a terminal fill or cancellation"
        );
        cache.borrow_mut().purge_order(order_id, false)?;
        let result = Match {
            fills,
            canceled_shares: u64::try_from(order.leaves_qty().raw() / QUANTITY_SCALE)?,
        };
        if results.send(Ok(result)).is_err() {
            break;
        }
    }
    client.stop()
}

#[cfg(test)]
fn match_ioc(side: Side, shares: u64, quote: Quote) -> Result<Match> {
    Matcher::default().match_ioc("PAPER", side, shares, quote, 10_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUOTE: Quote = Quote {
        bid_paise: 10_003,
        ask_paise: 10_007,
        bid_shares: 2,
        ask_shares: 3,
    };

    #[test]
    fn ioc_buy_uses_displayed_offer_and_cancels_remainder() {
        assert_eq!(
            match_ioc(Side::Buy, 5, QUOTE).unwrap(),
            Match {
                fills: vec![Fill {
                    price_paise: 10_007,
                    shares: 3
                }],
                canceled_shares: 2,
            }
        );
    }

    #[test]
    fn ioc_sell_uses_displayed_bid() {
        assert_eq!(
            match_ioc(Side::Sell, 2, QUOTE).unwrap(),
            Match {
                fills: vec![Fill {
                    price_paise: 10_003,
                    shares: 2
                }],
                canceled_shares: 0,
            }
        );
    }

    #[test]
    fn no_available_ask_cancels_whole_order() {
        assert_eq!(
            match_ioc(
                Side::Buy,
                5,
                Quote {
                    ask_shares: 0,
                    ..QUOTE
                }
            )
            .unwrap(),
            Match {
                fills: Vec::new(),
                canceled_shares: 5
            }
        );
    }

    #[test]
    fn invalid_quote_and_order_are_rejected() {
        assert!(match_ioc(Side::Buy, 0, QUOTE).is_err());
        assert!(
            match_ioc(
                Side::Buy,
                1,
                Quote {
                    bid_paise: 0,
                    ..QUOTE
                }
            )
            .is_err()
        );
        assert!(
            match_ioc(
                Side::Buy,
                1,
                Quote {
                    ask_paise: 1,
                    ..QUOTE
                }
            )
            .is_err()
        );
        assert!(
            match_ioc(
                Side::Buy,
                1,
                Quote {
                    ask_paise: u64::MAX,
                    ..QUOTE
                }
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod adoption {
    use super::*;

    #[test]
    fn native_cash_risk_denies_one_paise_short_before_consuming_liquidity() -> Result<()> {
        let mut account = Matcher::default();
        let quote = Quote {
            bid_paise: 2_499_999,
            ask_paise: 2_500_000,
            bid_shares: 1,
            ask_shares: 1,
        };
        let error = account
            .match_ioc("BEL", Side::Buy, 1, quote, 2_499_999)
            .unwrap_err();
        assert!(
            error.to_string().contains(
                "NOTIONAL_EXCEEDS_FREE_BALANCE: free=24999.99 INR, notional=25000.00 INR"
            ),
            "{error}"
        );
        assert_eq!(
            account
                .match_ioc("BEL", Side::Buy, 1, quote, 2_500_000)?
                .fills[0]
                .shares,
            1
        );
        Ok(())
    }

    #[test]
    fn recorded_orders_share_only_their_accounts_instrument_and_quote() -> Result<()> {
        let mut account = Matcher::default();
        let quote = Quote {
            bid_paise: 999,
            ask_paise: 1000,
            bid_shares: 3,
            ask_shares: 10,
        };
        let buy = |matcher: &mut Matcher, instrument| {
            matcher.match_ioc(instrument, Side::Buy, 8, quote, 10_000_000)
        };
        let full = Match {
            fills: vec![Fill {
                price_paise: 1000,
                shares: 8,
            }],
            canceled_shares: 0,
        };
        assert_eq!(buy(&mut account, "BEL")?, full);
        assert_eq!(buy(&mut account, "ITC")?, full);
        assert_eq!(buy(&mut Matcher::default(), "BEL")?, full);
        assert_eq!(
            buy(&mut account, "BEL")?,
            Match {
                fills: vec![Fill {
                    price_paise: 1000,
                    shares: 2
                }],
                canceled_shares: 6
            }
        );
        assert_eq!(
            buy(&mut account, "BEL")?,
            Match {
                fills: vec![],
                canceled_shares: 8
            }
        );
        assert_eq!(
            account.match_ioc("BEL", Side::Sell, 4, quote, 0)?,
            Match {
                fills: vec![Fill {
                    price_paise: 999,
                    shares: 3
                }],
                canceled_shares: 1
            }
        );
        account.next_frame();
        assert_eq!(buy(&mut account, "BEL")?, full);
        account.next_frame();
        assert_eq!(
            account.match_ioc(
                "BEL",
                Side::Buy,
                8,
                Quote {
                    ask_paise: 1200,
                    ..quote
                },
                10_000_000
            )?,
            Match {
                fills: vec![Fill {
                    price_paise: 1200,
                    shares: 8
                }],
                canceled_shares: 0
            }
        );
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn recorded_workload() -> Result<()> {
    let start = std::time::Instant::now();
    let quote = Quote {
        bid_paise: 999,
        ask_paise: 1000,
        bid_shares: 3,
        ask_shares: 10,
    };
    let mut matcher = Matcher::default();
    for _ in 0..1000 {
        matcher.next_frame();
        assert_eq!(
            matcher
                .match_ioc("PAPER", Side::Buy, 8, quote, 10_000_000)?
                .fills[0]
                .shares,
            8
        );
    }
    eprintln!("1000 IOCs: {:?}", start.elapsed());
    Ok(())
}
