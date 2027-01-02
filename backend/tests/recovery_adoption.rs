//! Offline venue evidence only: no execution client or network.
use anyhow::ensure;
use nautilus_core::{UUID4, UnixNanos};
use nautilus_execution::reconciliation::generate_reconciliation_order_events;
use nautilus_model::{
    enums::{LiquiditySide, OrderSide, OrderStatus, OrderType, TimeInForce},
    events::{OrderAccepted, OrderEventAny, OrderFilled, OrderSubmitted},
    identifiers::{
        AccountId, ClientOrderId, InstrumentId, StrategyId, TradeId, TraderId, VenueOrderId,
    },
    orders::{MarketOrder, Order, OrderAny},
    reports::OrderStatusReport,
    types::{Currency, Price, Quantity},
};
use sha2::{Digest, Sha256};
use sma_crossover::backtest::{Crossover, configure};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{path::Path, time::Instant};
use trend_buddy_strategy_core::scheduled_close::{CloseDecision, Metrics, Side};

fn submitted_order() -> anyhow::Result<OrderAny> {
    let trader = TraderId::from("PAPER-001");
    let account = AccountId::from("SIM-001");
    let strategy = StrategyId::new("SMA-7");
    let instrument = InstrumentId::from("BEL.SIM");
    let id = ClientOrderId::new("RUN-7-ORDER-3");
    let quantity = Quantity::from(8);
    let time = UnixNanos::from(100_u64);
    let mut order = OrderAny::Market(MarketOrder::new_checked(
        trader,
        strategy,
        instrument,
        id,
        OrderSide::Buy,
        quantity,
        TimeInForce::Ioc,
        UUID4::new(),
        time,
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
    order.apply(OrderEventAny::Submitted(OrderSubmitted::new(
        trader,
        strategy,
        instrument,
        id,
        account,
        UUID4::new(),
        time,
        time,
    )))?;
    Ok(order)
}

#[test]
fn uncertain_ack_replays_original_submission_and_accepts_one_mock_venue_report()
-> anyhow::Result<()> {
    let order = submitted_order()?;
    let strategy = order.strategy_id();
    let account = order.account_id().unwrap();
    let instrument = order.instrument_id();
    let id = order.client_order_id();
    let venue = VenueOrderId::new("SIM-101");
    let quantity = order.quantity();
    let time = order.ts_init();
    let journal = serde_json::to_vec(order.events_ref())?;
    drop(order);

    // Crash after dispatch but before an acknowledgement was persisted.
    let mut restored = OrderAny::from_events(serde_json::from_slice(&journal)?)?;
    assert_eq!(restored.status(), OrderStatus::Submitted);
    let report = OrderStatusReport::new(
        account,
        instrument,
        Some(id),
        venue,
        Some(OrderSide::Buy),
        OrderType::Market,
        TimeInForce::Ioc,
        OrderStatus::Accepted,
        quantity,
        Quantity::from(0),
        time,
        time,
        time,
        None,
    );
    assert_eq!(report.client_order_id, Some(restored.client_order_id()));
    for _ in 0..2 {
        for event in generate_reconciliation_order_events(&restored, &report, None, time) {
            restored.apply(event)?;
        }
        restored = OrderAny::from_events(restored.events_ref().to_vec())?;
    }
    assert_eq!(restored.status(), OrderStatus::Accepted);
    assert_eq!(restored.client_order_id(), id);
    assert_eq!(restored.venue_order_id(), Some(venue));
    assert_eq!(restored.strategy_id(), strategy);
    assert_eq!(restored.events_ref().len(), 3);
    assert_eq!(restored.filled_qty(), Quantity::from(0));
    Ok(())
}

#[tokio::test]
async fn offline_restart_matches_next_sell_after_partial_fill() -> anyhow::Result<()> {
    let path = std::env::temp_dir().join(format!("{}.sqlite", UUID4::new()));
    let expected = interrupt(&path).await?;
    let started = Instant::now();
    let recovered = restart(
        &path,
        |pin| {
            assert_eq!(pin, "mock/BEL.SIM/1m/r7");
            provider()
        },
        (4, 9000),
        3,
    )
    .await?;
    eprintln!(
        "offline recovery {:?}, SQLite {} bytes",
        started.elapsed(),
        path.metadata()?.len()
    );
    assert_eq!(
        expected,
        (
            Side::Sell,
            [("fastPaise".into(), 9000), ("slowPaise".into(), 10000)].into(),
            3,
            5
        )
    );
    assert_eq!(recovered, expected);
    std::fs::remove_file(path)?;
    Ok(())
}

// A single immutable provider window before one order. The fill is the last
// event before interruption; no historical close can imply a venue fill.
struct History {
    revision: &'static str,
    closes: Vec<(u64, u64)>,
}

fn provider() -> History {
    History {
        revision: "mock/BEL.SIM/1m/r7",
        closes: vec![(1, 10000), (2, 9000), (3, 11000)],
    }
}

impl History {
    fn digest(&self) -> Vec<u8> {
        Sha256::digest(serde_json::to_vec(&self.closes).unwrap()).to_vec()
    }
}

type Outcome = (Side, Metrics, u64, u64);

fn next(signal: &mut Crossover, price: u64, shares: u64, reserved: u64) -> anyhow::Result<Outcome> {
    let CloseDecision::Order { side, metrics } = signal.evaluate(price, shares) else {
        anyhow::bail!("no crossover after partial fill")
    };
    Ok((side, metrics, shares, reserved))
}

async fn interrupt(path: &Path) -> anyhow::Result<Outcome> {
    let original = provider();
    let mut signal = Crossover::new(configure(1, 2));
    let mut decision = None;
    for &(_, price) in &original.closes {
        decision = Some(signal.evaluate(price, 0));
    }
    assert!(matches!(
        decision,
        Some(CloseDecision::Order {
            side: Side::Buy,
            ..
        })
    ));
    let mut order = submitted_order()?;
    let trader = order.trader_id();
    let strategy = order.strategy_id();
    let instrument = order.instrument_id();
    let id = order.client_order_id();
    let account = order.account_id().unwrap();
    let venue = VenueOrderId::new("SIM-101");
    let time = UnixNanos::from(101_u64);
    order.apply(OrderEventAny::Accepted(OrderAccepted::new(
        trader,
        strategy,
        instrument,
        id,
        venue,
        account,
        UUID4::new(),
        time,
        time,
        false,
    )))?;
    let fill = UnixNanos::from(102_u64);
    order.apply(OrderEventAny::Filled(OrderFilled::new(
        trader,
        strategy,
        instrument,
        id,
        venue,
        account,
        TradeId::new("FILL-1"),
        OrderSide::Buy,
        OrderType::Market,
        Quantity::from(3),
        Price::new(110., 2),
        Currency::INR(),
        LiquiditySide::Taker,
        UUID4::new(),
        fill,
        fill,
        false,
        None,
        None,
        None,
    )))?;
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await?;
    sqlx::query("CREATE TABLE journal(revision TEXT, digest BLOB, events BLOB, owned INTEGER, reserved INTEGER)").execute(&mut db).await?;
    sqlx::query("INSERT INTO journal VALUES (?, ?, ?, ?, ?)")
        .bind(original.revision)
        .bind(original.digest())
        .bind(serde_json::to_vec(order.events_ref())?)
        .bind(order.filled_qty().as_f64() as i64)
        .bind(order.leaves_qty().as_f64() as i64)
        .execute(&mut db)
        .await?;
    db.close().await?;
    // Uninterrupted control consumes the next close only after the commit.
    next(
        &mut signal,
        9000,
        order.filled_qty().as_f64() as u64,
        order.leaves_qty().as_f64() as u64,
    )
}

async fn restart(
    path: &Path,
    fetch: impl FnOnce(&str) -> History,
    (feed_minute, price): (u64, u64),
    venue_shares: u64,
) -> anyhow::Result<Outcome> {
    let mut db =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path).read_only(true))
            .await?;
    let (revision, digest, events, owned, reserved): (String, Vec<u8>, Vec<u8>, i64, i64) =
        sqlx::query_as("SELECT revision,digest,events,owned,reserved FROM journal")
            .fetch_one(&mut db)
            .await?;
    db.close().await?;
    let mut signal = Crossover::new(configure(1, 2));
    let source = fetch(&revision);
    ensure!(source.revision == revision, "paused: revision unavailable");
    ensure!(
        source.closes.iter().map(|&(minute, _)| minute).eq(1..=3),
        "paused: history incomplete"
    );
    ensure!(source.digest() == digest, "paused: history revised");
    ensure!(feed_minute == 4, "paused: stale or gapped feed");
    for &(_, price) in &source.closes {
        let _ = signal.evaluate(price, 0);
    }
    let order = OrderAny::from_events(serde_json::from_slice(&events)?)?;
    let owned = u64::try_from(owned)?;
    let reserved = u64::try_from(reserved)?;
    ensure!(
        order.status() == OrderStatus::PartiallyFilled
            && order.account_id() == Some(AccountId::from("SIM-001"))
            && order.strategy_id() == StrategyId::new("SMA-7")
            && order.instrument_id() == InstrumentId::from("BEL.SIM")
            && order.client_order_id() == ClientOrderId::new("RUN-7-ORDER-3")
            && order.venue_order_id() == Some(VenueOrderId::new("SIM-101"))
            && order.filled_qty() == Quantity::from(owned)
            && order.leaves_qty() == Quantity::from(reserved)
            && venue_shares == owned,
        "paused: ownership mismatch"
    );
    next(&mut signal, price, owned, reserved)
}

#[tokio::test]
async fn offline_restart_pauses_before_deciding_on_unverified_inputs() -> anyhow::Result<()> {
    let path = std::env::temp_dir().join(format!("{}.sqlite", UUID4::new()));
    interrupt(&path).await?;
    let mut incomplete = provider();
    incomplete.closes.remove(1);
    let mut revised = provider();
    revised.closes[0].1 += 1;
    let mut wrong_revision = provider();
    wrong_revision.revision = "mock/BEL.SIM/1m/r8";
    for (source, minute, shares, reason) in [
        (incomplete, 4, 3, "history incomplete"),
        (revised, 4, 3, "history revised"),
        (wrong_revision, 4, 3, "revision unavailable"),
        (provider(), 3, 3, "stale or gapped feed"),
        (provider(), 5, 3, "stale or gapped feed"),
        (provider(), 4, 4, "ownership mismatch"),
    ] {
        let pause = restart(&path, |_| source, (minute, 9000), shares)
            .await
            .unwrap_err();
        assert_eq!(pause.to_string(), format!("paused: {reason}"));
    }
    std::fs::remove_file(path)?;
    Ok(())
}
