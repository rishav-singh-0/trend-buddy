use nautilus_indicators::{average::sma::SimpleMovingAverage, indicator::MovingAverage};

#[test]
fn equal_closes_after_a_drop_are_not_a_buy() {
    let mut slow = SimpleMovingAverage::new(2, None);
    for close in [101, 100, 100] {
        slow.update_raw(close as f64);
    }
    assert_eq!(slow.value, 100.0);
}

#[test]
fn distinct_averages_do_not_collapse_to_a_hold_at_high_precision() {
    use sma_crossover::backtest::{Crossover, configure};
    use trend_buddy_strategy_core::scheduled_close::{CloseDecision, Side};
    let mut signal = Crossover::new(configure(10, 11));
    let price = 1_000_000_000_000_000;
    for _ in 0..11 {
        signal.evaluate(price, 0);
    }
    // 1/10 > 1/11 paise, although both round to the same f64 at this price.
    assert!(matches!(
        signal.evaluate(price + 1, 0),
        CloseDecision::Order {
            side: Side::Buy,
            ..
        }
    ));
}
