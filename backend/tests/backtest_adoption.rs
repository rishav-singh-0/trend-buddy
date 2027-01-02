mod native_backtest;

use native_backtest::{
    Candle, MarketIntentOutcome, OrderRequest, Record, Trace, infosys_gap, minute_start, price,
    run, run_with_execution_quotes, step_with_execution_quotes,
};

use nautilus_model::{
    enums::OrderSide,
    events::order::any::OrderEventAny,
    types::{Money, Price, Quantity},
};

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
fn scheduled_market_order_fills_at_next_open() -> anyhow::Result<()> {
    let trace = run_with_execution_quotes(
        &[
            Candle::new(0, 99, 99, 99, 99),
            Candle::new(1, 99, 101, 99, 100),
            Candle::new(2, 103, 106, 102, 105),
        ],
        OrderRequest::MarketOnCloseCross,
        minute_start(3),
    )?;
    trace.expect_signal(minute_start(2));
    trace.expect_market_intent(minute_start(2), MarketIntentOutcome::SubmittedAtOpen);
    trace.expect_fill(Some((minute_start(2), 10_300)));
    Ok(())
}

#[test]
fn stepping_preserves_decision_and_execution_sequence() -> anyhow::Result<()> {
    let candles = [
        Candle::new(0, 99, 99, 99, 99),
        Candle::new(1, 99, 101, 99, 100),
        Candle::new(2, 103, 106, 102, 105),
    ];
    let continuous =
        run_with_execution_quotes(&candles, OrderRequest::MarketOnCloseCross, minute_start(3))?;
    let stepped =
        step_with_execution_quotes(&candles, OrderRequest::MarketOnCloseCross, minute_start(3))?;
    assert_eq!(stepped.describe(), continuous.describe());
    stepped.expect_fill(Some((minute_start(2), 10_300)));
    Ok(())
}

#[test]
fn moving_average_hold_records_inputs_and_reason_without_order() -> anyhow::Result<()> {
    let trace = run_with_execution_quotes(
        &[
            Candle::new(0, 101, 101, 101, 101),
            Candle::new(1, 99, 99, 99, 99),
        ],
        OrderRequest::MovingAverageHold,
        minute_start(2),
    )?;
    assert!(
        trace.records.iter().any(|record| matches!(
            record,
            Record::Hold { close_ns, fast, slow, reason }
                if *close_ns == minute_start(2)
                    && *fast == price(9_900)
                    && *slow == price(10_000)
                    && *reason == "Fast average did not exceed the slow average"
        )),
        "{}",
        trace.describe()
    );
    assert_eq!(trace.order_events().count(), 0, "{}", trace.describe());
    Ok(())
}

#[test]
fn scheduled_market_intent_on_final_candle_remains_visible_and_unsubmitted() -> anyhow::Result<()> {
    let trace = run_with_execution_quotes(
        &[
            Candle::new(0, 99, 99, 99, 99),
            Candle::new(1, 99, 101, 99, 100),
        ],
        OrderRequest::MarketOnCloseCross,
        minute_start(2),
    )?;
    trace.expect_signal(minute_start(2));
    trace.expect_market_intent(minute_start(2), MarketIntentOutcome::BacktestCutoff);
    assert_eq!(trace.order_events().count(), 0, "{}", trace.describe());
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
    limit_trace(side, test_bar, run)
}

fn limit_trace(
    side: OrderSide,
    test_bar: Candle,
    run_probe: impl FnOnce(&[Candle], OrderRequest) -> anyhow::Result<Trace>,
) -> anyhow::Result<Trace> {
    let passive_price = match side {
        OrderSide::Buy => 102,
        OrderSide::Sell => 98,
    };
    let trace = run_probe(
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
fn quote_execution_resting_limits_use_better_open_and_ignore_touches() -> anyhow::Result<()> {
    for (side, bar, expected_fill) in [
        (OrderSide::Buy, Candle::new(2, 102, 103, 100, 102), None),
        (OrderSide::Sell, Candle::new(2, 98, 100, 97, 98), None),
        (
            OrderSide::Buy,
            Candle::new(2, 102, 103, 99, 102),
            Some((minute_start(3) - 2, 10_000)),
        ),
        (
            OrderSide::Sell,
            Candle::new(2, 98, 101, 97, 98),
            Some((minute_start(3) - 1, 10_000)),
        ),
        (
            OrderSide::Buy,
            Candle::new(2, 98, 101, 97, 101),
            Some((minute_start(2), 9_800)),
        ),
        (
            OrderSide::Sell,
            Candle::new(2, 102, 103, 97, 98),
            Some((minute_start(2), 10_200)),
        ),
    ] {
        let trace = limit_trace(side, bar, |candles, request| {
            run_with_execution_quotes(candles, request, minute_start(3))
        })?;
        trace.expect_fill(expected_fill);
        if expected_fill.is_none() {
            assert_limit_has_no_terminal_event(&trace);
        }
    }
    Ok(())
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

fn infosys_candles() -> Vec<Candle> {
    infosys_gap::observed_candles()
        .map(|candle| Candle {
            start_ns: candle.start_ns,
            open_paise: candle.open_paise,
            high_paise: candle.high_paise,
            low_paise: candle.low_paise,
            close_paise: candle.close_paise,
            volume: candle.volume,
        })
        .collect()
}

fn missing_minute_trace() -> anyhow::Result<Trace> {
    let trace = run(
        &infosys_candles(),
        OrderRequest::MarketAt {
            close_ns: FIRST_MISSING_OPEN_NS,
        },
    )?;
    trace.expect_signal(FIRST_MISSING_OPEN_NS);
    Ok(trace)
}

#[test]
fn scheduled_market_intent_expires_at_missing_open_with_no_native_order() -> anyhow::Result<()> {
    let cutoff_ns = minute_start(375);
    let trace = run_with_execution_quotes(
        &infosys_candles(),
        OrderRequest::MarketAt {
            close_ns: FIRST_MISSING_OPEN_NS,
        },
        cutoff_ns,
    )?;
    trace.expect_signal(FIRST_MISSING_OPEN_NS);
    trace.expect_market_intent(FIRST_MISSING_OPEN_NS, MarketIntentOutcome::MissingOpen);
    assert_eq!(trace.order_events().count(), 0, "{}", trace.describe());
    Ok(())
}

#[test]
fn five_consecutive_candle_rule_waits_through_gap() -> anyhow::Result<()> {
    let candles = infosys_candles();
    let trace = run_with_execution_quotes(
        &candles,
        OrderRequest::FiveConsecutiveCandles,
        minute_start(375),
    )?;
    let stepped = step_with_execution_quotes(
        &candles,
        OrderRequest::FiveConsecutiveCandles,
        minute_start(375),
    )?;
    assert_eq!(stepped.describe(), trace.describe());
    let expected_skips: Vec<_> = (362..=375)
        .map(minute_start)
        .map(|close_ns| (close_ns, "Five consecutive one-minute candles"))
        .collect();
    let skipped: Vec<_> = trace
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Skipped {
                close_ns,
                required_input,
            } if *close_ns >= minute_start(362) => Some((*close_ns, *required_input)),
            _ => None,
        })
        .collect();
    assert_eq!(skipped, expected_skips, "{}", trace.describe());
    assert!(trace.records.iter().any(|record| matches!(
        record,
        Record::Decision { close_ns, .. } if *close_ns == minute_start(361)
    )));
    assert!(!trace.records.iter().any(|record| matches!(
        record,
        Record::Decision { close_ns, .. } if *close_ns > minute_start(361)
    )));
    Ok(())
}

#[test]
fn five_consecutive_candle_rule_resumes_when_the_window_is_complete() -> anyhow::Result<()> {
    let trace = run_with_execution_quotes(
        &[
            Candle::new(0, 100, 100, 100, 100),
            Candle::new(2, 100, 100, 100, 100),
            Candle::new(3, 100, 100, 100, 100),
            Candle::new(4, 100, 100, 100, 100),
            Candle::new(5, 100, 100, 100, 100),
            Candle::new(6, 100, 100, 100, 100),
        ],
        OrderRequest::FiveConsecutiveCandles,
        minute_start(7),
    )?;
    let evaluated: Vec<_> = trace
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Decision { close_ns, .. } => Some(*close_ns),
            _ => None,
        })
        .collect();
    assert_eq!(evaluated, [minute_start(7)], "{}", trace.describe());
    Ok(())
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

fn breakout_fills(trace: &Trace) -> Vec<(u64, Price, Quantity)> {
    trace
        .order_events()
        .filter_map(|e| match e {
            OrderEventAny::Filled(f) => Some((f.ts_event.as_u64(), f.last_px, f.last_qty)),
            _ => None,
        })
        .collect()
}

#[test]
fn breakout_bracket_ambiguous_bar() -> anyhow::Result<()> {
    let candles = [Candle::new(10, 503, 510, 495, 503)];
    let qty = Quantity::from(19);
    let buy = (minute_start(10), price(50300), qty);
    for adaptive in [false, true] {
        let trace = run(&candles, OrderRequest::Breakout { adaptive })?;
        assert_eq!(
            breakout_fills(&trace),
            [buy, (minute_start(15), price(50900), qty)]
        );
    }
    let trace = run_with_execution_quotes(
        &candles,
        OrderRequest::Breakout { adaptive: false },
        minute_start(15),
    )?;
    assert_eq!(
        breakout_fills(&trace),
        [buy, (minute_start(15), price(50000), qty)]
    );
    Ok(())
}

#[test]
fn breakout_bracket_ambiguous_gap() -> anyhow::Result<()> {
    let candles = [
        Candle::new(10, 503, 504, 502, 503),
        Candle::new(15, 510, 515, 495, 503),
    ];
    let qty = Quantity::from(19);
    let trace = run_with_execution_quotes(
        &candles,
        OrderRequest::Breakout { adaptive: false },
        minute_start(20),
    )?;
    assert_eq!(
        breakout_fills(&trace),
        [
            (minute_start(10), price(50300), qty),
            (minute_start(20), price(50000), qty)
        ]
    );
    Ok(())
}

#[test]
fn breakout_gap_cancels_native_bracket() -> anyhow::Result<()> {
    let qty = Quantity::from(19);
    let trace = stop_gap()?;
    assert_eq!(trace.cash, Some(Money::from("90443.00 INR")));
    assert_eq!(trace.open_units, [qty]);
    assert_eq!(
        trace
            .order_events()
            .filter(
                |e| matches!(e,OrderEventAny::Canceled(c) if c.ts_event.as_u64()==minute_start(15))
            )
            .count(),
        2
    );
    assert_eq!(
        breakout_fills(&trace),
        [(minute_start(10), price(50300), qty)]
    );
    Ok(())
}

#[test]
#[ignore = "rc12 cancels the bracket on a stop gap before the bar completes"]
fn breakout_stop_gap_parity() -> anyhow::Result<()> {
    let trace = stop_gap()?;
    let qty = Quantity::from(19);
    assert_eq!(
        breakout_fills(&trace),
        [
            (minute_start(10), price(50300), qty),
            (minute_start(20), price(49800), qty)
        ]
    );
    Ok(())
}

fn stop_gap() -> anyhow::Result<Trace> {
    let candles = [
        Candle::new(10, 503, 504, 502, 503),
        Candle::new(15, 498, 515, 495, 503),
    ];
    run_with_execution_quotes(
        &candles,
        OrderRequest::Breakout { adaptive: false },
        minute_start(20),
    )
}
