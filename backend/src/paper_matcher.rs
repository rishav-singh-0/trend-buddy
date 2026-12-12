use std::{cell::RefCell, rc::Rc, thread};

use anyhow::{Context, Result, bail, ensure};
use nautilus_common::{
    cache::Cache,
    clients::ExecutionClient,
    clock::VirtualClock,
    live::set_exec_event_sender,
    messages::{ExecutionEvent, execution::SubmitOrder},
};
use nautilus_core::{UUID4, UnixNanos};
use nautilus_execution::{
    client::core::ExecutionClientCore,
    models::fee::{FeeModelAny, MakerTakerFeeModel},
};
use nautilus_model::{
    data::QuoteTick,
    enums::{AccountType, BookType, CurrencyType, OrderSide, OrderStatus, TimeInForce},
    events::OrderEventAny,
    identifiers::{AccountId, ClientId, ClientOrderId, InstrumentId, StrategyId, Symbol, TraderId},
    instruments::{Equity, InstrumentAny},
    orders::{MarketOrder, Order, OrderAny},
    types::{
        Currency, Price, Quantity, fixed::FIXED_PRECISION, price::PriceRaw, quantity::QuantityRaw,
    },
};
use nautilus_sandbox::{SandboxExecutionClient, SandboxExecutionClientConfig};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

/// The current bid and offer, with the whole shares still available to match on each side.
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

/// Matches one authorized paper market order against the supplied remaining quote.
/// The caller serializes consumption, checks quote freshness and account authorization,
/// and commits the resulting fills and cancellation together. IOC prevents the L1
/// engine from generating simulated liquidity for a market order's remainder.
pub fn match_ioc(side: Side, shares: u64, quote: Quote) -> Result<Match> {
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
    let instrument_id = InstrumentId::from("PAPER-EQUITY.SIM");
    let tick = QuoteTick::new_checked(
        instrument_id,
        price(quote.bid_paise)?,
        price(quote.ask_paise)?,
        quantity(quote.bid_shares)?,
        quantity(quote.ask_shares)?,
        UnixNanos::from(1),
        UnixNanos::from(1),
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

    // Nautilus uses thread-local event routing. A short-lived thread keeps this
    // one-command sandbox independent of callers and other Nautilus runtimes.
    let result = thread::Builder::new()
        .name("paper-ioc".into())
        .spawn(move || match_native(order_side, requested, tick))?
        .join()
        .map_err(|_| anyhow::anyhow!("paper sandbox matching thread panicked"))??;

    let expected_shares = shares.min(capacity);
    ensure!(
        result.canceled_shares == shares - expected_shares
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

fn match_native(side: OrderSide, quantity: Quantity, quote: QuoteTick) -> Result<Match> {
    let instrument_id = quote.instrument_id;
    let currency = Currency::new("INR", 2, 356, "Indian Rupee", CurrencyType::Fiat);
    let trader_id = TraderId::from("PAPER-001");
    let account_id = AccountId::from("SIM-001");
    let client_id = ClientId::new("PAPER-SANDBOX");
    let config = SandboxExecutionClientConfig::builder()
        .account_id(account_id)
        .venue(instrument_id.venue)
        .base_currency(currency)
        // The durable caller authorizes cash and inventory. This isolated
        // sandbox does price/quantity matching without loading an account ledger.
        .account_type(AccountType::Margin)
        .book_type(BookType::L1_MBP)
        .fee_model(FeeModelAny::MakerTaker(MakerTakerFeeModel::zero()))
        .bar_execution(false)
        .trade_execution(false)
        .liquidity_consumption(true)
        .build();
    let instrument = Equity::builder()
        .instrument_id(instrument_id)
        .raw_symbol(Symbol::new("PAPER-EQUITY"))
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
    let cache = Rc::new(RefCell::new(Cache::default()));
    cache
        .borrow_mut()
        .add_instrument(InstrumentAny::Equity(instrument))?;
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
    let _ = clock.borrow_mut().advance_time(quote.ts_init, true);
    client.process_quote_tick(&quote)?;

    let ts_arrival = UnixNanos::from(2);
    let _ = clock.borrow_mut().advance_time(ts_arrival, true);
    let order = OrderAny::Market(MarketOrder::new_checked(
        trader_id,
        StrategyId::new("PAPER-001"),
        instrument_id,
        ClientOrderId::new("PAPER-IOC"),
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
    client.submit_order(command)?;

    let mut fills = Vec::new();
    while let Ok(event) = events.try_recv() {
        let ExecutionEvent::Order(event) = event else {
            continue;
        };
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
    client.stop()?;
    Ok(Match {
        fills,
        canceled_shares: u64::try_from(order.leaves_qty().raw() / QUANTITY_SCALE)?,
    })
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
