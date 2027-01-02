use serde_json::{Value, json};
use trend_buddy_strategy_core::replay::{
    CandleInput, NativeBroker, NativeCandle, NativeCosts, NativeEvent, NativeFrame, NativeSide,
    ReportModel, StockEvent, StockFrame, StockPoolFrame, report,
};

fn fill(side: NativeSide, price_paise: u64, cutoff: bool) -> StockEvent {
    StockEvent {
        symbol: "A".into(),
        event: NativeEvent::Fill {
            order_id: format!("{side:?}-{price_paise}"),
            side,
            shares: 1,
            price_paise,
            charges_paise: 1,
            charge_breakdown: None,
            slippage_paise: 0,
            execution_candle_time: 120,
            cutoff,
        },
    }
}

fn saved_result(events: Vec<StockEvent>, broker: Option<NativeBroker>) -> Value {
    let stocks = ["A", "B"].map(|symbol| CandleInput {
        symbol: symbol.into(),
        candles: vec![],
        windows: vec![0..180],
        source: "fixture".into(),
        adjustment: "raw".into(),
        calendar: "fixture".into(),
    });
    let frames = [(60, 900, 200), (120, 750, 50), (180, 1100, 400)]
        .into_iter()
        .map(|(time, equity_paise, mark)| {
            let stocks =
                [("A", 300, mark), ("B", 190, 200)].map(|(symbol, open, close)| StockFrame {
                    symbol: symbol.into(),
                    shares: u64::from(symbol == "A" && time < 180),
                    candle: Some(NativeCandle {
                        time: time - 60,
                        open_paise: open,
                        high_paise: open.max(close),
                        low_paise: open.min(close),
                        close_paise: close,
                        volume: 100,
                    }),
                });
            NativeFrame {
                time,
                equity_paise,
                candle: None,
                events: vec![],
                shares: stocks[0].shares,
                cash_paise: equity_paise - stocks[0].shares * mark,
                spendable_cash_paise: 700,
                stock_pool: Some(StockPoolFrame {
                    stocks: stocks.into(),
                    events: if time == 180 { events.clone() } else { vec![] },
                }),
            }
        })
        .collect();
    report::summarize(
        &stocks,
        frames,
        1000,
        NativeCosts {
            charge_paise: u64::from(broker.is_none()),
            slippage_paise: 0,
            broker,
        },
        ReportModel {
            name: "fixture",
            standard_benchmark: true,
            fill_event_uses_candle_time: false,
        },
    )
    .unwrap()
    .result
}

#[test]
fn missing_entry_cannot_be_reported_as_zero_wins() {
    assert!(saved_result(vec![fill(NativeSide::Sell, 400, false)], None)["wins"].is_null());
}

#[test]
fn net_wins_include_ties_in_denominator_and_keep_forced_exits_separate() {
    use NativeSide::{Buy, Sell};
    let events = vec![
        fill(Buy, 100, false),
        fill(Sell, 102, false),
        fill(Buy, 110, false),
        fill(Sell, 111, false),
        fill(Buy, 120, false),
        fill(Sell, 123, false),
        fill(Buy, 130, false),
        fill(Sell, 140, true),
    ];
    let saved = saved_result(events.clone(), None);
    assert_eq!(
        saved["wins"],
        json!({"strategy":1,"strategyClosed":3,"all":2,"allClosed":4})
    );
    let tariff = saved_result(events, Some(NativeBroker::ZerodhaNseCashV1));
    assert!(tariff["wins"].is_null() && tariff["benchmark"].is_null());
    assert_eq!(tariff["tradesClosed"], 4);
}

#[test]
fn marked_trough_is_not_lost_at_recovery_or_session_sampling() {
    let saved = saved_result(vec![], None);
    assert_eq!(
        saved["wins"],
        json!({"strategy":0,"strategyClosed":0,"all":0,"allClosed":0})
    );
    // 1 A, 2 B and 318 cash after entry fees. Joint trough 768; exit fees 2.
    assert_eq!(
        saved["equity"],
        json!([{"time":180,"strategyPaise":1100,"benchmarkPaise":1116}])
    );
    assert_eq!(saved["benchmark"]["pnlPaise"], 116);
    for (key, expected) in [("strategy", 25.0), ("benchmark", 23.2)] {
        assert!((saved[key]["drawdownPct"].as_f64().unwrap() - expected).abs() < 1e-10);
    }
}

#[test]
fn drawdown_tracks_new_peaks_and_total_loss() {
    assert!((report::drawdown_pct(1000, [1200, 960, 1500]) - 20.0).abs() < 1e-10);
    assert_eq!(report::drawdown_pct(1000, [0, 1100]), 100.0);
}

#[test]
fn only_the_last_share_closes_a_trade() {
    use NativeSide::{Buy, Sell};
    let events = vec![
        fill(Buy, 100, false),
        fill(Buy, 110, false),
        fill(Sell, 115, false),
        fill(Sell, 101, true),
    ];
    assert_eq!(
        saved_result(events, None)["wins"],
        json!({"strategy":0,"strategyClosed":0,"all":1,"allClosed":1})
    );
}
