use super::*;
use trend_buddy_strategy_core::replay::NativeCandle;

fn fixture() -> anyhow::Result<(HistoricalInput, CandleInput)> {
    let day = |month, day| NaiveDate::from_ymd_opt(2025, month, day).unwrap();
    let start = |date| trend_buddy_strategy_core::intraday::regular_open(date).timestamp();
    let days: Vec<_> = (0..=61)
        .map(|n| day(1, 3) + chrono::Duration::days(n))
        .filter(|d| d.weekday().number_from_monday() <= 5)
        .collect();
    let calendar = |time, sessions: &[NaiveDate]| {
        json!({
            "publishedAt": DateTime::from_timestamp(time,0).unwrap(), "through":"2025-04-30",
            "sessions": sessions.iter().map(|d|json!({"date":d,"shortened":false})).collect::<Vec<_>>()
        })
    };
    let input = HistoricalInput {
        from: day(1, 31),
        to: day(3, 3),
        parameters: serde_json::from_value(json!({"exitSession":2}))?,
        observations: serde_json::from_value(json!({
          "source":"frozen", "calendars":[calendar(start(day(1,3)),&days),calendar(start(day(3,3))+1,&days[..1])],
          "turnoverPaise":days.iter().map(|&d|(d,if d < day(1,31){3000}else{30000})).collect::<BTreeMap<_,_>>(),
          "actionsVerifiedFrom":"2025-01-31","actionsVerifiedThrough":"2025-03-03","splitDates":[],
          "distributions":[{"exDate":"2025-02-03","paymentDate":"2025-02-28","paisePerUnit":2}]
        }))?,
        costs: NativeCosts {
            charge_paise: 1,
            slippage_paise: 1,
            broker: None,
        },
        starting_cash_paise: 100,
    };
    let sessions = [
        (day(1, 31), 9),
        (day(2, 3), 12),
        (day(2, 4), 0),
        (day(2, 5), 20),
        (day(2, 28), 12),
        (day(3, 3), 15),
    ];
    let stock = CandleInput {
        symbol: ETF.into(),
        source: "frozen".into(),
        adjustment: "raw".into(),
        calendar: "synthetic".into(),
        windows: sessions
            .iter()
            .map(|&(d, _)| start(d)..start(d) + 60)
            .collect(),
        candles: sessions
            .iter()
            .filter(|(_, p)| *p > 0)
            .map(|&(d, p)| NativeCandle {
                time: start(d),
                open_paise: p,
                high_paise: p,
                low_paise: p,
                close_paise: p,
                volume: 1,
            })
            .collect(),
    };
    Ok((input, stock))
}

#[test]
fn missed_month_end_open_never_enters_later_in_the_session() -> anyhow::Result<()> {
    let (mut input, mut stock) = fixture()?;
    input.to = input.from;
    stock.windows.truncate(1);
    stock.windows[0].end += 60;
    stock.candles.truncate(1);
    stock.candles[0].time += 60;
    let plan = (BACKTEST.prepare)(input)?;
    let output = (plan.bind)(vec![stock])?()?;
    assert_eq!(output.result["openUnits"], 0);
    assert_eq!(output.result["strategy"]["finalEquityPaise"], 100);
    assert_eq!(output.events.len(), 1);
    assert_eq!(
        output.events[0]["decision"]["reason"],
        "No tradable opening"
    );
    Ok(())
}

#[test]
fn payment_day_entry_and_missing_exit() -> anyhow::Result<()> {
    let (input, stock) = fixture()?;
    let plan = (BACKTEST.prepare)(input)?;
    let output = (plan.bind)(vec![stock])?()?;
    let mut actual = json!({"result":output.result,"events":output.events});
    let expected: serde_json::Value = serde_json::from_str(include_str!("payment-day.json"))?;
    // Native drawdown compounds simple returns. Allow roundoff only in that ratio.
    for series in ["strategy", "benchmark", "calendarControl"] {
        let ratio = &mut actual["result"][series]["drawdownPct"];
        let original = &expected["result"][series]["drawdownPct"];
        assert!(
            (ratio.as_f64().unwrap() - original.as_f64().unwrap()).abs() < 1e-10,
            "{series}"
        );
        *ratio = original.clone();
    }
    // 125 paise before the open funds nine units at 13 plus fee, not ten.
    assert_eq!(actual, expected);
    Ok(())
}
