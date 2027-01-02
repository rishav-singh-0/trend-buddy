use chrono::{Days, NaiveDate};
use opening_range_breakout::historical_backtest::BACKTEST;
use serde_json::json;
use trend_buddy_strategy_core::{
    intraday::regular_open,
    replay::{CandleInput, NativeCandle, NativeCosts, Simulation, historical::HistoricalInput},
};

fn session(
    symbols: &[&str],
    costs: NativeCosts,
    edit: impl Fn(&str, &mut Vec<NativeCandle>),
) -> anyhow::Result<Simulation> {
    let from = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
    let mut stocks = vec![];
    let mut observations = json!({"source":"fixture","historyFrom":"2026-10-30","stocks":{}});
    for symbol in symbols {
        let mut stock = CandleInput {
            symbol: symbol.to_string(),
            candles: vec![],
            windows: vec![],
            source: "fixture".into(),
            adjustment: "raw".into(),
            calendar: "nse-cm-fixture".into(),
        };
        // Twenty earlier weekday sessions supply turnover and slot history.
        for i in (0..=20).rev() {
            let date = from - Days::new((i / 5) * 7 + i % 5);
            let start = regular_open(date).timestamp();
            stock.windows.push(start..start + 375 * 60);
            observations["stocks"][symbol][date.to_string()] =
                json!({"eligible":true,"action":false,"turnoverPaise":10000000000u64});
            let mut minutes: Vec<_> = (0..15)
                .map(|i| {
                    let (open, high, low) = match i {
                        0..=4 => (50000, 50200, 49800),
                        5..=9 => (50300, 50300, 50200),
                        _ => (50300, 51000, 49500),
                    };
                    NativeCandle {
                        time: start + i * 60,
                        open_paise: open,
                        high_paise: high,
                        low_paise: low,
                        close_paise: open,
                        volume: if date == from && (5..10).contains(&i) {
                            300
                        } else {
                            200
                        },
                    }
                })
                .collect();
            if date == from {
                edit(symbol, &mut minutes);
            }
            stock.candles.extend(minutes);
        }
        stocks.push(stock);
    }
    let plan = (BACKTEST.prepare)(HistoricalInput {
        from,
        to: from,
        parameters: serde_json::from_value(json!({"rangeBars":1,"volumeLookback":1}))?,
        observations: serde_json::from_value(observations)?,
        costs,
        starting_cash_paise: 10000000,
    })?;
    (plan.bind)(stocks)?()
}

#[test]
fn breakout_ambiguous_bar_saves_the_stop() -> anyhow::Result<()> {
    let run = session(&["ACC"], NativeCosts::default(), |_, _| {})?;
    let fills: Vec<_> = run
        .events
        .iter()
        .filter(|e| e["kind"] == "fill")
        .map(|e| {
            let d = &e["decision"];
            json!([
                e["time"],
                d["side"],
                d["pricePaise"],
                d["shares"],
                d["chargesPaise"]
            ])
        })
        .collect();
    assert_eq!(
        fills,
        [
            json!([1795751700, "buy", 50300, 19, 0]),
            json!([1795752000, "sell", 50000, 19, 0])
        ]
    );
    assert_eq!(run.result["tradesClosed"], 1);
    assert_eq!(run.result["openUnits"], 0);
    assert_eq!(run.result["strategy"]["finalEquityPaise"], 9994300);
    Ok(())
}

#[test]
fn breakout_ranks_ties_by_symbol_and_preserves_pool_order() -> anyhow::Result<()> {
    let run = session(
        &["ZEN", "B", "ACC", "D"],
        NativeCosts {
            charge_paise: 25,
            slippage_paise: 5,
            broker: None,
        },
        |symbol, m| {
            if symbol == "D" {
                for c in &mut m[5..10] {
                    c.volume = 200;
                }
            }
            if symbol == "B" {
                m[10].volume = 0;
            }
            if symbol == "ZEN" {
                m.remove(6);
            }
        },
    )?;
    let symbols: Vec<_> = run.result["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, ["ZEN", "B", "ACC", "D"]);
    let fills: Vec<_> = run
        .events
        .iter()
        .filter(|e| e["kind"] == "fill")
        .map(|e| {
            let d = &e["decision"];
            json!([d["symbol"], d["pricePaise"], d["shares"], d["chargesPaise"]])
        })
        .collect();
    assert_eq!(
        fills,
        [json!(["ACC", 50305, 19, 25]), json!(["ACC", 49995, 19, 25])]
    );
    let notes: Vec<_> = run
        .events
        .iter()
        .filter_map(|e| {
            let d = &e["decision"];
            Some((d["symbol"].as_str()?, d["reason"].as_str()?))
        })
        .collect();
    assert_eq!(
        &notes[..3],
        &[
            ("ACC", "Breakout signal, volume score 1.50"),
            ("B", "Breakout signal, volume score 1.50"),
            ("B", "Entry canceled: scheduled open not tradable")
        ]
    );
    assert_eq!(run.result["strategy"]["finalEquityPaise"], 9994060);
    assert_eq!(run.result["volumeControl"]["finalEquityPaise"], 9988120);
    Ok(())
}

#[test]
fn breakout_requires_trade_through_and_does_not_flatten_without_liquidity() -> anyhow::Result<()> {
    for (high, volume, open) in [(50900, 300, 19), (50901, 1, 19), (50901, 300, 0)] {
        let run = session(&["ACC"], NativeCosts::default(), |_, m| {
            for c in &mut m[10..] {
                c.high_paise = high;
                c.low_paise = 50200;
                c.volume = volume;
            }
        })?;
        assert_eq!(run.result["openUnits"], open);
        assert_eq!(run.result["tradesClosed"], u64::from(open == 0));
        assert_eq!(
            run.result["strategy"]["finalEquityPaise"],
            if open == 0 { 10011400 } else { 10000000 }
        );
    }
    Ok(())
}

#[test]
fn breakout_waits_for_complete_bar_and_uses_worse_open() -> anyhow::Result<()> {
    for (open, expected, cash) in [(51000, 50000, 9994300), (49800, 49800, 9990500)] {
        let run = session(&["INFY"], NativeCosts::default(), |_, m| {
            for c in &mut m[10..] {
                c.high_paise = 50400;
                c.low_paise = 50200;
            }
            let last = m[14];
            m.extend((1..=5).map(|i| NativeCandle {
                time: last.time + i * 60,
                open_paise: open,
                high_paise: 51500,
                low_paise: 49500,
                ..last
            }));
        })?;
        let sale = run
            .events
            .iter()
            .find(|e| e["decision"]["side"] == "sell")
            .unwrap();
        assert_eq!(sale["time"], 1795752300);
        assert_eq!(sale["decision"]["pricePaise"], expected);
        assert_eq!(run.result["strategy"]["finalEquityPaise"], cash);
        assert_eq!(run.result["openUnits"], 0);
        assert_eq!(run.result["tradesClosed"], 1);
    }
    Ok(())
}

#[test]
fn breakout_delayed_flatten_uses_first_liquid_open_even_outside_bracket() -> anyhow::Result<()> {
    for open in [51000, 50200, 49800] {
        let run = session(
            &["ACC"],
            NativeCosts {
                charge_paise: 25,
                slippage_paise: 5,
                broker: None,
            },
            |_, m| {
                for c in &mut m[10..] {
                    c.high_paise = 50400;
                    c.low_paise = 50200;
                }
                let start = m[0].time;
                m.push(NativeCandle {
                    time: start + 356 * 60,
                    open_paise: open,
                    high_paise: open,
                    low_paise: open,
                    close_paise: open,
                    volume: 1,
                });
            },
        )?;
        let sale = run
            .events
            .iter()
            .find(|e| e["decision"]["side"] == "sell")
            .unwrap();
        assert_eq!(sale["time"], 1795751100 + 356 * 60);
        assert_eq!(sale["decision"]["pricePaise"], open - 5);
        assert_eq!(run.result["openUnits"], 0);
        assert_eq!(
            run.result["strategy"]["finalEquityPaise"],
            10000000 - 50305 * 19 + (open - 5) * 19 - 50
        );
    }
    Ok(())
}

#[test]
fn breakout_target_stays_live_after_touch_and_thin_cross() -> anyhow::Result<()> {
    let run = session(
        &["ACC"],
        NativeCosts {
            charge_paise: 25,
            slippage_paise: 5,
            broker: None,
        },
        |_, m| {
            for c in &mut m[10..] {
                c.high_paise = 50915;
                c.low_paise = 50200;
            }
            let last = m[14];
            m.extend((1..=10).map(|i| NativeCandle {
                time: last.time + i * 60,
                high_paise: 50920,
                volume: if i <= 5 { 1 } else { 300 },
                ..last
            }));
        },
    )?;
    let sale = run
        .events
        .iter()
        .find(|e| e["decision"]["side"] == "sell")
        .unwrap();
    assert_eq!(sale["time"], 1795752600);
    assert_eq!(sale["decision"]["pricePaise"], 50910);
    assert_eq!(run.result["strategy"]["finalEquityPaise"], 10011445);
    Ok(())
}

#[test]
fn breakout_thin_open_and_stop_still_fill_the_sized_quantity() -> anyhow::Result<()> {
    let run = session(
        &["ACC"],
        NativeCosts {
            charge_paise: 25,
            slippage_paise: 5,
            broker: None,
        },
        |_, m| {
            for c in &mut m[10..] {
                c.volume = 1;
                c.low_paise = 1;
            }
        },
    )?;
    let fills: Vec<_> = run
        .events
        .iter()
        .filter(|e| e["kind"] == "fill")
        .map(|e| {
            let d = &e["decision"];
            json!([d["pricePaise"], d["shares"], d["chargesPaise"]])
        })
        .collect();
    assert_eq!(fills, [json!([50305, 19, 25]), json!([49995, 19, 25])]);
    assert_eq!(run.result["strategy"]["finalEquityPaise"], 9994060);
    Ok(())
}
