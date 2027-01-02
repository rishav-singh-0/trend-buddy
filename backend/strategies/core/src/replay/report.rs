use std::collections::BTreeMap;

use nautilus_analysis::{
    Returns,
    statistic::PortfolioStatistic,
    statistics::{max_drawdown::MaxDrawdown, win_rate::WinRate},
};
use serde_json::json;

use super::{
    CandleInput, NativeCosts, NativeEvent, NativeFrame, NativeSide, ReportModel, Simulation,
};

/// Convert ordered candle-close marks (not closed trades or session samples)
/// into native simple returns. Only order matters, so use ordinal keys.
pub fn drawdown_pct(starting_cash: u64, marks: impl IntoIterator<Item = u128>) -> f64 {
    let mut previous = u128::from(starting_cash);
    let mut returns = Returns::new();
    for (index, mark) in marks.into_iter().enumerate() {
        if previous == 0 {
            break; // The preceding mark already recorded a total loss.
        }
        returns.insert((index as u64).into(), mark as f64 / previous as f64 - 1.0);
        previous = mark;
    }
    -100.0
        * MaxDrawdown::new()
            .calculate_from_returns(&returns)
            .expect("MaxDrawdown supports returns")
}

// The saved report displays counts, not fractional rates. Empty cohorts
// have zero wins out of zero trades, not a 0% win rate.
fn wins(pnls: &[f64]) -> Option<usize> {
    if pnls.is_empty() {
        return Some(0);
    }
    let rate = WinRate {}.calculate_from_realized_pnls(pnls)?;
    rate.is_finite()
        .then(|| (rate * pnls.len() as f64).round() as usize)
}

#[derive(Default)]
struct BenchmarkPosition {
    opened: bool,
    shares: u128,
    mark: u64,
}

pub fn summarize(
    stocks: &[CandleInput],
    frames: Vec<NativeFrame>,
    cash: u64,
    costs: NativeCosts,
    model: ReportModel,
) -> anyhow::Result<Simulation> {
    let starting_cash = u128::from(cash);
    anyhow::ensure!(!frames.is_empty(), "No simulated candle closes");
    let mut benchmark_cash = starting_cash;
    let mut benchmark = BTreeMap::<String, BenchmarkPosition>::new();
    let mut entries = BTreeMap::<String, (u64, i128)>::new();
    let mut attributed = true;
    let mut all_pnls = Vec::new();
    let mut strategy_pnls = Vec::new();
    let strategy = drawdown_pct(
        cash,
        frames.iter().map(|frame| u128::from(frame.equity_paise)),
    );
    let mut baseline = Vec::new();
    let mut events = Vec::new();
    let mut curve = Vec::new();
    let mut final_strategy = starting_cash;
    let mut final_benchmark = starting_cash;
    let mut coverage: Vec<_> = stocks
        .iter()
        .map(|_| (0_usize, Vec::<(i64, i64, usize)>::new()))
        .collect();
    // The broker ledger settles one-share strategy orders. Do not present a
    // multi-share fixed-cost benchmark or provisional round-trip wins as tariff results.
    let fixed_cost = costs.broker.is_none() && model.standard_benchmark;
    let budget = starting_cash / stocks.len() as u128;

    for frame in frames {
        let time = frame.time;
        let pool = frame
            .stock_pool
            .expect("batch adapter returns a stock pool");
        for (index, stock) in pool.stocks.iter().enumerate() {
            let position = benchmark.entry(stock.symbol.clone()).or_default();
            if let Some(candle) = stock.candle {
                coverage[index].0 += 1;
                position.mark = candle.close_paise;
                if fixed_cost && !position.opened {
                    position.opened = true;
                    let (_, ask) = costs.bid_ask(candle.open_paise)?;
                    let fee = u128::from(costs.charge_paise);
                    position.shares = budget.saturating_sub(fee) / u128::from(ask);
                    if position.shares > 0 {
                        benchmark_cash -= position.shares * u128::from(ask) + fee;
                    }
                }
            } else if stocks[index]
                .windows
                .get(
                    stocks[index]
                        .windows
                        .partition_point(|window| window.end < time),
                )
                .is_some_and(|window| window.start < time)
            {
                let missing = time - 60;
                let gaps = &mut coverage[index].1;
                if let Some((_, last, count)) =
                    gaps.last_mut().filter(|(_, last, _)| *last + 60 == missing)
                {
                    *last = missing;
                    *count += 1;
                } else {
                    gaps.push((missing, missing, 1));
                }
            }
        }
        for event in pool.events {
            if let NativeEvent::Fill {
                side,
                shares,
                price_paise,
                charges_paise,
                cutoff,
                ..
            } = &event.event
            {
                let value = i128::from(*shares) * i128::from(*price_paise);
                // Attribute fills from first entry to last sale; only the
                // closing fill determines the forced-exit cohort.
                let (held, net) = entries.entry(event.symbol.clone()).or_default();
                *net -= i128::from(*charges_paise);
                match side {
                    NativeSide::Buy => {
                        *held += shares;
                        *net -= value;
                    }
                    NativeSide::Sell if *shares <= *held => {
                        *held -= shares;
                        *net += value;
                        if *held == 0 {
                            let pnl = std::mem::take(net) as f64;
                            all_pnls.push(pnl);
                            if !cutoff {
                                strategy_pnls.push(pnl);
                            }
                        }
                    }
                    NativeSide::Sell => attributed = false,
                }
            }
            let event_time = match &event.event {
                NativeEvent::Fill {
                    execution_candle_time,
                    ..
                } if model.fill_event_uses_candle_time => *execution_candle_time,
                _ => time,
            };
            let decision = serde_json::to_value(event)?;
            events.push(json!({"time":event_time,"kind":decision["type"],"decision":decision}));
        }

        for stock in stocks.iter().filter(|stock| {
            stock
                .windows
                .last()
                .is_some_and(|window| window.end == time)
        }) {
            let position = benchmark.entry(stock.symbol.clone()).or_default();
            if position.shares > 0 {
                let (bid, _) = costs.bid_ask(position.mark)?;
                benchmark_cash +=
                    position.shares * u128::from(bid) - u128::from(costs.charge_paise);
                position.shares = 0;
            }
        }
        final_strategy = u128::from(frame.equity_paise);
        final_benchmark = benchmark_cash
            + benchmark
                .values()
                .map(|position| position.shares * u128::from(position.mark))
                .sum::<u128>();
        if fixed_cost {
            baseline.push(final_benchmark);
        }
        if stocks.iter().any(|stock| {
            stock
                .windows
                .binary_search_by_key(&time, |session| session.end)
                .is_ok()
        }) {
            curve.push(json!({"time":time,"strategyPaise":final_strategy,"benchmarkPaise":fixed_cost.then_some(final_benchmark)}));
        }
    }

    let coverage: Vec<_> = stocks.iter().zip(coverage).map(|(stock, (observed, gaps))| {
        let expected: i64 = stock.windows.iter().map(|window| (window.end - window.start) / 60).sum();
        json!({
        "symbol": stock.symbol,
        "expected": expected, "observed": observed, "missing": expected - observed as i64,
        "gaps": gaps.into_iter().map(|(first,last,count)| json!({"first":first,"last":last,"count":count})).collect::<Vec<_>>(),
        "calendar": stock.calendar, "source": stock.source, "adjustment": stock.adjustment,
        "sessionWindows": stock.windows,
    })}).collect();

    let metrics = |value: u128, drawdown_pct: f64| {
        json!({
            "finalEquityPaise": value,
            "pnlPaise": value as i128 - starting_cash as i128,
            "returnPct": (value as f64 / starting_cash as f64 - 1.0) * 100.0,
            "drawdownPct": drawdown_pct,
        })
    };
    let counts = if fixed_cost && attributed {
        wins(&strategy_pnls).zip(wins(&all_pnls)).map(|(strategy, all)| json!({
            "strategy":strategy,"strategyClosed":strategy_pnls.len(),"all":all,"allClosed":all_pnls.len()
        }))
    } else {
        None
    };
    Ok(Simulation {
        result: json!({
            "model": model.name,
            "strategy": metrics(final_strategy, strategy),
            "benchmark": fixed_cost.then(|| metrics(final_benchmark, drawdown_pct(cash, baseline))),
            "tradesClosed": all_pnls.len(),
            "wins": counts,
            "eventCount":events.len(),
            "equity":curve, "coverage":coverage,
        }),
        events,
    })
}
