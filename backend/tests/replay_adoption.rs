mod native_replay;

use native_replay::{Candle, OrderRequest, Trace, infosys_gap, minute_start, run};

use nautilus_model::{enums::OrderSide, events::order::any::OrderEventAny};

fn crossover_trace(include_next_bar: bool) -> anyhow::Result<Trace> {
    let candles = [
        Candle::new(0, 99, 99, 99, 99),
        Candle::new(1, 99, 101, 99, 100),
        Candle::new(2, 103, 106, 102, 105),
    ];
    run(
        &candles[..if include_next_bar { 3 } else { 2 }],
        OrderRequest::MarketOnCloseCross,
    )
}

#[test]
#[ignore = "adoption criterion; native baseline fills on the signal close"]
fn market_order_from_close_fills_at_next_open() -> anyhow::Result<()> {
    let trace = crossover_trace(true)?;
    trace.expect_signal(minute_start(2));
    trace.expect_fill(Some((minute_start(2), 10_300)));
    Ok(())
}

#[test]
fn native_market_order_fills_at_signal_close() -> anyhow::Result<()> {
    let trace = crossover_trace(true)?;
    trace.expect_signal(minute_start(2));
    trace.expect_fill(Some((minute_start(2), 10_000)));
    Ok(())
}

#[test]
#[ignore = "adoption criterion; native baseline also fills on the final close"]
fn final_candle_signal_remains_visible_and_unfilled() -> anyhow::Result<()> {
    let trace = crossover_trace(false)?;
    trace.expect_signal(minute_start(2));
    trace.expect_fill(None);
    Ok(())
}

#[test]
fn native_market_order_fills_even_on_final_close() -> anyhow::Result<()> {
    let trace = crossover_trace(false)?;
    trace.expect_signal(minute_start(2));
    trace.expect_fill(Some((minute_start(2), 10_000)));
    Ok(())
}

fn resting_limit_trace(side: OrderSide, test_bar: Candle) -> anyhow::Result<Trace> {
    let passive_price = match side {
        OrderSide::Buy => 102,
        OrderSide::Sell => 98,
    };
    let trace = run(
        &[
            Candle::new(
                0,
                passive_price,
                passive_price,
                passive_price,
                passive_price,
            ),
            Candle::new(
                1,
                passive_price,
                passive_price,
                passive_price,
                passive_price,
            ),
            test_bar,
        ],
        OrderRequest::RestingLimit { side },
    )?;
    trace.expect_signal(minute_start(2));
    assert!(
        trace.probe_order_events().any(|event| matches!(event, OrderEventAny::Accepted(event) if event.ts_event.as_u64() == minute_start(2))),
        "{}",
        trace.describe()
    );
    Ok(trace)
}

#[test]
fn buy_limit_remains_open_on_touch() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Buy, Candle::new(2, 102, 103, 100, 102))?;
    trace.expect_fill(None);
    assert_limit_has_no_terminal_event(&trace);
    Ok(())
}

#[test]
fn sell_limit_remains_open_on_touch() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Sell, Candle::new(2, 98, 100, 97, 98))?;
    trace.expect_fill(None);
    assert_limit_has_no_terminal_event(&trace);
    Ok(())
}

fn assert_limit_has_no_terminal_event(trace: &Trace) {
    assert!(
        !trace.probe_order_events().any(|event| matches!(
            event,
            OrderEventAny::Canceled(_)
                | OrderEventAny::Expired(_)
                | OrderEventAny::Rejected(_)
                | OrderEventAny::Denied(_)
        )),
        "{}",
        trace.describe()
    );
}

#[test]
fn buy_limit_fills_at_limit_on_strict_crossing() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Buy, Candle::new(2, 102, 103, 99, 102))?;
    trace.expect_fill(Some((minute_start(3), 10_000)));
    Ok(())
}

#[test]
fn sell_limit_fills_at_limit_on_strict_crossing() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Sell, Candle::new(2, 98, 101, 97, 98))?;
    trace.expect_fill(Some((minute_start(3), 10_000)));
    Ok(())
}

#[test]
#[ignore = "adoption criterion; the native bar engine does not improve the resting buy to the open"]
fn resting_buy_fills_at_better_open() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Buy, Candle::new(2, 98, 101, 97, 101))?;
    trace.expect_fill(Some((minute_start(2), 9_800)));
    Ok(())
}

#[test]
#[ignore = "adoption criterion; the native bar engine does not improve the resting sell to the open"]
fn resting_sell_fills_at_better_open() -> anyhow::Result<()> {
    let trace = resting_limit_trace(OrderSide::Sell, Candle::new(2, 102, 103, 97, 98))?;
    trace.expect_fill(Some((minute_start(2), 10_200)));
    Ok(())
}

const FIRST_MISSING_OPEN_NS: u64 = 1_795_772_760_000_000_000;

fn missing_minute_trace() -> anyhow::Result<Trace> {
    let candles: Vec<_> = infosys_gap::observed_candles()
        .map(|candle| Candle {
            start_ns: candle.start_ns,
            open_paise: candle.open_paise,
            high_paise: candle.high_paise,
            low_paise: candle.low_paise,
            close_paise: candle.close_paise,
            volume: candle.volume,
        })
        .collect();
    let trace = run(
        &candles,
        OrderRequest::MarketAt {
            close_ns: FIRST_MISSING_OPEN_NS,
        },
    )?;
    trace.expect_signal(FIRST_MISSING_OPEN_NS);
    Ok(trace)
}

#[test]
#[ignore = "adoption criterion; the native baseline fills at the close before the gap"]
fn market_order_expires_when_due_open_is_missing() -> anyhow::Result<()> {
    let trace = missing_minute_trace()?;
    trace.expect_fill(None);
    assert!(
        trace.probe_order_events().any(|event| matches!(event, OrderEventAny::Expired(event) if event.ts_event.as_u64() == FIRST_MISSING_OPEN_NS)),
        "{}",
        trace.describe()
    );
    Ok(())
}

#[test]
fn native_market_order_fills_at_close_before_gap() -> anyhow::Result<()> {
    let trace = missing_minute_trace()?;
    trace.expect_fill(Some((FIRST_MISSING_OPEN_NS, 150_010)));
    Ok(())
}
