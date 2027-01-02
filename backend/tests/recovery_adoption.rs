//! Offline venue evidence only: no execution client or network.
use nautilus_core::{UUID4, UnixNanos};
use nautilus_execution::reconciliation::generate_reconciliation_order_events;
use nautilus_model::{
    enums::{OrderSide, OrderStatus, OrderType, TimeInForce},
    events::{OrderEventAny, OrderSubmitted},
    identifiers::{AccountId, ClientOrderId, InstrumentId, StrategyId, TraderId, VenueOrderId},
    orders::{MarketOrder, Order, OrderAny},
    reports::OrderStatusReport,
    types::Quantity,
};

#[test]
fn uncertain_ack_replays_original_submission_and_accepts_one_mock_venue_report()
-> anyhow::Result<()> {
    let trader = TraderId::from("PAPER-001");
    let account = AccountId::from("SIM-001");
    let strategy = StrategyId::new("SMA-7");
    let instrument = InstrumentId::from("BEL.SIM");
    let id = ClientOrderId::new("RUN-7-ORDER-3");
    let venue = VenueOrderId::new("SIM-101");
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
