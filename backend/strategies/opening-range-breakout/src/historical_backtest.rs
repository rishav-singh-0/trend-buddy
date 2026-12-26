use std::collections::{BTreeMap, VecDeque};

use super::{DEFINITION, OR_BARS, evaluate_setup};
use anyhow::{Context, ensure};
use chrono::{DateTime, NaiveDate};
use serde::Deserialize;
use serde_json::json;
use trend_buddy_strategy_core::{
    Decision,
    intraday::{
        BAR_MINUTES, Bar, LAST_FLATTEN_MINUTE, Opening, Position, REGULAR_MINUTES,
        SESSION_OPEN_MINUTE, Setup, manage,
    },
    settings::{Settings, VOLUME_LOOKBACK},
};

use trend_buddy_strategy_core::replay::{
    CandleInput, NativeCandle, NativeCosts, NativeEvent, NativeFrame, NativeSide, ReportModel,
    StockEvent, StockFrame, StockPoolFrame,
    historical::{HistoricalBacktest, HistoricalInput, HistoryPlan},
    report,
};

pub const BACKTEST: HistoricalBacktest = HistoricalBacktest {
    definition: &DEFINITION,
    observation_help: "Use raw candles with a declared exchange calendar. Attach dated Nifty 100 eligibility and actual daily traded value, including the pre-run history used for warm-up.",
    prepare,
};

const MODEL: ReportModel = ReportModel {
    name: "opening-range-ohlcv-v1",
    standard_benchmark: true,
    fill_event_uses_candle_time: true,
};
const SLOTS: usize = REGULAR_MINUTES / BAR_MINUTES as usize;
const TURNOVER_LOOKBACK: usize = 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Observations {
    source: String,
    history_from: NaiveDate,
    stocks: BTreeMap<String, BTreeMap<NaiveDate, Day>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Day {
    eligible: bool,
    action: bool,
    turnover_paise: u64,
}

struct SessionStock {
    minutes: [Option<NativeCandle>; REGULAR_MINUTES],
    five: [Option<NativeCandle>; SLOTS],
    history: [Vec<f64>; SLOTS],
    turnover: f64,
    eligible: bool,
    action: bool,
}

fn session_date(time: i64) -> NaiveDate {
    DateTime::from_timestamp(time, 0)
        .expect("valid imported session")
        .date_naive()
}

fn aggregate(minutes: &[Option<NativeCandle>]) -> Option<NativeCandle> {
    let first = minutes.first().copied().flatten()?;
    let mut bar = first;
    bar.volume = 0;
    for minute in minutes {
        let minute = (*minute)?;
        bar.high_paise = bar.high_paise.max(minute.high_paise);
        bar.low_paise = bar.low_paise.min(minute.low_paise);
        bar.close_paise = minute.close_paise;
        bar.volume += minute.volume;
    }
    Some(bar)
}

fn history(
    stock: &CandleInput,
    rows: &BTreeMap<NaiveDate, Day>,
    from: NaiveDate,
    lookback: usize,
    opening_bars: usize,
) -> anyhow::Result<Vec<SessionStock>> {
    let mut volumes: [_; SLOTS] = std::array::from_fn(|_| VecDeque::new());
    let mut turnover = VecDeque::<f64>::new();
    let mut result = Vec::new();
    for window in &stock.windows {
        let date = session_date(window.start);
        let row = rows
            .get(&date)
            .with_context(|| format!("{}: missing observations for {date}", stock.symbol))?;
        let regular = trend_buddy_strategy_core::intraday::regular_open(date).timestamp();
        ensure!(
            regular == window.start && regular + REGULAR_MINUTES as i64 * 60 == window.end,
            "{date}: only regular continuous NSE sessions are supported"
        );
        let mut minutes = [None; REGULAR_MINUTES];
        let start = stock.candles.partition_point(|c| c.time < window.start);
        for &candle in stock.candles[start..]
            .iter()
            .take_while(|c| c.time < window.end)
        {
            minutes[((candle.time - window.start) / 60) as usize] = Some(candle);
        }
        let five = std::array::from_fn(|slot| {
            aggregate(&minutes[slot * BAR_MINUTES as usize..][..BAR_MINUTES as usize])
        });
        if date >= from && result.is_empty() {
            ensure!(
                turnover.len() == TURNOVER_LOOKBACK
                    && volumes[opening_bars..].iter().any(|v| v.len() == lookback),
                "{}: insufficient pre-range traded-value or same-slot volume history",
                stock.symbol
            );
        }
        if row.action {
            volumes.iter_mut().for_each(VecDeque::clear);
            turnover.clear();
        }
        if date >= from {
            let mut past = turnover.iter().copied().collect::<Vec<_>>();
            past.sort_by(f64::total_cmp);
            let median = if past.len() == TURNOVER_LOOKBACK {
                (past[TURNOVER_LOOKBACK / 2 - 1] + past[TURNOVER_LOOKBACK / 2]) / 2.0
            } else {
                0.0
            };
            result.push(SessionStock {
                minutes,
                five,
                history: std::array::from_fn(|slot| volumes[slot].iter().copied().collect()),
                turnover: median,
                eligible: row.eligible && !row.action,
                action: row.action,
            });
        }
        if !row.action {
            turnover.push_back(row.turnover_paise as f64);
            if turnover.len() > TURNOVER_LOOKBACK {
                turnover.pop_front();
            }
            for (bar, prior) in five.iter().zip(&mut volumes) {
                if let Some(bar) = bar.filter(|bar| bar.volume > 0) {
                    prior.push_back(bar.volume as f64);
                    if prior.len() > lookback {
                        prior.pop_front();
                    }
                }
            }
        }
    }
    Ok(result)
}

fn prepare(input: HistoricalInput) -> anyhow::Result<HistoryPlan> {
    let observations: Observations = serde_json::from_value(json!(input.observations))
        .context("Invalid breakout observation file")?;
    ensure!(
        !observations.source.trim().is_empty() && observations.history_from < input.from,
        "Provide the observation source and a warm-up date before the test range"
    );
    let settings = Settings::resolve(&DEFINITION, input.parameters).map_err(anyhow::Error::msg)?;
    let cash = input.starting_cash_paise;
    let costs = input.costs;
    let from = input.from;
    Ok(HistoryPlan {
        first_candle_date: observations.history_from,
        bind: Box::new(move |mut stocks| {
            let mut sessions = Vec::with_capacity(stocks.len());
            for series in &mut stocks {
                let rows = observations.stocks.get(&series.symbol).with_context(|| {
                    format!(
                        "Missing eligibility and turnover history for {}",
                        series.symbol
                    )
                })?;
                ensure!(
                    series.adjustment == "raw" && series.calendar.starts_with("nse-cm-"),
                    "Choose raw candles with a declared NSE range calendar"
                );
                sessions.push(history(
                    series,
                    rows,
                    from,
                    settings.count(&VOLUME_LOOKBACK),
                    settings.count(&OR_BARS),
                )?);
                series
                    .windows
                    .retain(|window| session_date(window.start) >= from);
            }
            ensure!(
                stocks.first().is_some_and(|first| !first.windows.is_empty()
                    && stocks.iter().all(|stock| stock.windows == first.windows)),
                "Choose matching regular session windows across selected stocks"
            );
            Ok(Box::new(move || {
                let control = simulate(&stocks, &sessions, &settings, costs, cash, false)?;
                let control =
                    report::summarize(&stocks, control, cash, costs, MODEL)?.result["strategy"]
                        .clone();
                let frames = simulate(&stocks, &sessions, &settings, costs, cash, true)?;
                let open_units = frames.last().map_or(0, |frame| frame.shares);
                let mut output = report::summarize(&stocks, frames, cash, costs, MODEL)?;
                output.result["volumeControl"] = control;
                output.result["openUnits"] = json!(open_units);
                Ok(output)
            }))
        }),
    })
}

struct Holding {
    shares: u64,
    stop: f64,
    target: f64,
}

fn feature(c: NativeCandle, minute: u16, prior_volumes: Vec<f64>) -> Bar {
    Bar {
        minute,
        open: c.open_paise as f64,
        high: c.high_paise as f64,
        low: c.low_paise as f64,
        close: c.close_paise as f64,
        volume: c.volume as f64,
        prior_volumes,
    }
}

fn fill(
    time: i64,
    side: NativeSide,
    price_paise: u64,
    shares: u64,
    costs: NativeCosts,
) -> NativeEvent {
    NativeEvent::Fill {
        order_id: format!("ORB-{side:?}-{time}"),
        side,
        shares,
        price_paise,
        charges_paise: costs.charge_paise as i64,
        charge_breakdown: None,
        slippage_paise: costs.slippage_paise,
        execution_candle_time: time,
        cutoff: false,
    }
}

fn note(reason: &str) -> NativeEvent {
    NativeEvent::Skipped {
        required_candles: 0,
        consecutive_candles: 0,
        reason: reason.into(),
    }
}

fn simulate(
    stocks: &[CandleInput],
    sessions: &[Vec<SessionStock>],
    settings: &Settings,
    costs: NativeCosts,
    mut cash: u64,
    volume_filter: bool,
) -> anyhow::Result<Vec<NativeFrame>> {
    let mut frames = Vec::new();
    let mut positions = (0..stocks.len())
        .map(|_| None::<Holding>)
        .collect::<Vec<_>>();
    let mut marks = vec![0; stocks.len()];
    let symbols = stocks
        .iter()
        .map(|stock| stock.symbol.clone())
        .collect::<Vec<_>>();
    let flatten = usize::from(LAST_FLATTEN_MINUTE - SESSION_OPEN_MINUTE);
    let mut equity = cash;
    for (day, window) in stocks[0].windows.iter().enumerate() {
        let days = sessions
            .iter()
            .map(|series| &series[day])
            .collect::<Vec<_>>();
        let mut traded = vec![false; stocks.len()];
        let mut setups = days
            .iter()
            .zip(&symbols)
            .map(|(day, symbol)| Setup {
                symbol: symbol.clone(),
                eligible: day.eligible,
                bars: Vec::new(),
                turnover: day.turnover / 100.0,
                start_equity: equity as f64 / 100.0,
                entries_today: 0,
                entered_symbol_today: false,
                flatten_minute: LAST_FLATTEN_MINUTE,
                slippage: 0.0,
                entry: None,
            })
            .collect::<Vec<_>>();
        let mut entries = 0;
        for minute in 0..REGULAR_MINUTES {
            let slot = minute / usize::from(BAR_MINUTES);
            let time = window.start + minute as i64 * 60;
            let mut events = Vec::new();
            let mut record = |i: usize, mut event| {
                if let NativeEvent::Fill { order_id, .. } = &mut event {
                    order_id.push('-');
                    order_id.push_str(&symbols[i]);
                }
                events.push(StockEvent {
                    symbol: symbols[i].clone(),
                    event,
                });
            };
            for i in 0..stocks.len() {
                if positions[i].is_some() && (minute >= flatten || !traded[i]) {
                    ensure!(
                        !days[i].action,
                        "{}: failed exit carried into a corporate action",
                        symbols[i]
                    );
                    if let Some(c) = days[i].minutes[minute].filter(|c| c.volume > 0) {
                        close(
                            &mut positions[i],
                            &mut cash,
                            c.open_paise,
                            costs,
                            time,
                            i,
                            &mut record,
                        )?;
                        if minute < flatten {
                            traded[i] = true;
                        }
                    } else if minute == flatten {
                        record(i, note("Flatten delayed: no tradable candle"));
                    }
                }
            }
            if minute % usize::from(BAR_MINUTES) == 0 && minute < flatten {
                let mut candidates = Vec::new();
                for (i, setup) in setups.iter_mut().enumerate() {
                    if traded[i] || positions[i].is_some() {
                        continue;
                    }
                    setup.entries_today = entries;
                    if let Decision::Signal { score } =
                        evaluate_setup(setup, settings, volume_filter)
                    {
                        candidates.push((i, score));
                    }
                }
                candidates.sort_by(|&(a, x), &(b, y)| {
                    y.total_cmp(&x).then_with(|| symbols[a].cmp(&symbols[b]))
                });
                for (i, score) in candidates {
                    traded[i] = true; // First qualifying signal only, even if its opening cannot fill.
                    record(
                        i,
                        note(&format!("Breakout signal, volume score {score:.2}")),
                    );
                    let Some(c) = days[i].minutes[minute].filter(|c| c.volume > 0) else {
                        record(i, note("Entry canceled: scheduled open not tradable"));
                        continue;
                    };
                    let (_, ask) = costs.bid_ask(c.open_paise)?;
                    let setup = &mut setups[i];
                    setup.entries_today = entries;
                    setup.slippage = costs.slippage_paise as f64 / c.open_paise as f64;
                    setup.entry = Some(Opening {
                        minute: SESSION_OPEN_MINUTE + minute as u16,
                        price: c.open_paise as f64 / 100.0,
                        tradable: true,
                        available_notional: cash.saturating_sub(costs.charge_paise) as f64 / 100.0,
                        prior_volumes: days[i].history[slot].clone(),
                    });
                    match evaluate_setup(setup, settings, volume_filter) {
                        Decision::Enter { trades } => {
                            let trade = &trades[0];
                            let shares = trade.legs[0]
                                .quantity
                                .min(cash.saturating_sub(costs.charge_paise) / ask);
                            if shares == 0 {
                                continue;
                            }
                            cash -= shares * ask + costs.charge_paise;
                            entries += 1;
                            positions[i] = Some(Holding {
                                shares,
                                stop: trade.stop.context("No breakout stop")? * 100.0,
                                target: trade.target.context("No breakout target")? * 100.0,
                            });
                            record(i, fill(time, NativeSide::Buy, ask, shares, costs));
                        }
                        Decision::Skip { reason } | Decision::Hold { reason } => {
                            record(i, note(reason))
                        }
                        _ => {}
                    }
                }
            }
            if (minute + 1) % usize::from(BAR_MINUTES) == 0 && minute < flatten {
                for i in 0..stocks.len() {
                    if let Some(bar) = days[i].five[slot] {
                        let slot_minute =
                            SESSION_OPEN_MINUTE + (slot * usize::from(BAR_MINUTES)) as u16;
                        if let Some(position) = &positions[i] {
                            let traded_through = bar.high_paise as f64 > position.target
                                && bar.volume >= position.shares;
                            let view = feature(bar, slot_minute, Vec::new());
                            if let Decision::PriceExit { reason, price, .. } =
                                manage(Position::long(
                                    symbols[i].clone(),
                                    position.stop,
                                    position.target,
                                    view,
                                    traded_through && bar.volume > 0,
                                ))
                            {
                                if bar.volume > 0 {
                                    record(i, note(reason));
                                    close(
                                        &mut positions[i],
                                        &mut cash,
                                        price.floor() as u64,
                                        costs,
                                        time + 60,
                                        i,
                                        &mut record,
                                    )?;
                                }
                            }
                        }
                        let setup = &mut setups[i];
                        if setup.bars.len() == slot {
                            let mut bar = feature(bar, slot_minute, days[i].history[slot].clone());
                            bar.open /= 100.0;
                            bar.high /= 100.0;
                            bar.low /= 100.0;
                            bar.close /= 100.0;
                            setup.bars.push(bar);
                        }
                    }
                }
            }
            let rows = (0..stocks.len())
                .map(|i| {
                    let candle = days[i].minutes[minute];
                    if let Some(c) = candle {
                        marks[i] = c.close_paise;
                    }
                    StockFrame {
                        symbol: symbols[i].clone(),
                        candle,
                        shares: positions[i].as_ref().map_or(0, |p| p.shares),
                    }
                })
                .collect::<Vec<_>>();
            equity = rows
                .iter()
                .zip(&marks)
                .try_fold(u128::from(cash), |equity, (row, mark)| {
                    equity
                        .checked_add(u128::from(row.shares) * u128::from(*mark))
                        .context("Equity overflow")
                })?
                .try_into()?;
            frames.push(NativeFrame {
                time: time + 60,
                candle: None,
                events: Vec::new(),
                cash_paise: cash,
                spendable_cash_paise: cash,
                shares: rows.iter().map(|row| row.shares).sum(),
                equity_paise: equity,
                stock_pool: Some(StockPoolFrame {
                    stocks: rows,
                    events,
                }),
            });
        }
    }
    Ok(frames)
}

fn close(
    position: &mut Option<Holding>,
    cash: &mut u64,
    reference: u64,
    costs: NativeCosts,
    time: i64,
    index: usize,
    record: &mut impl FnMut(usize, NativeEvent),
) -> anyhow::Result<()> {
    let (bid, _) = costs.bid_ask(reference)?;
    let shares = position.take().context("Missing breakout position")?.shares;
    let value = shares.checked_mul(bid).context("Sale proceeds overflow")? - costs.charge_paise;
    *cash = cash.checked_add(value).context("Cash overflow")?;
    record(index, fill(time, NativeSide::Sell, bid, shares, costs));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakout_enters_at_next_open_and_stop_beats_target() -> anyhow::Result<()> {
        let start = NaiveDate::from_ymd_opt(2025, 1, 31)
            .unwrap()
            .and_hms_opt(3, 45, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        let stock = CandleInput {
            symbol: "ACC".into(),
            candles: vec![],
            windows: vec![start..start + 375 * 60],
            source: "test".into(),
            adjustment: "raw".into(),
            calendar: "test".into(),
        };
        let mut minutes = [None; REGULAR_MINUTES];
        for (index, row) in minutes[..15].iter_mut().enumerate() {
            let (open, high, low, close, volume) = match index {
                0..=4 => (50_000, 50_200, 49_800, 50_000, 200),
                5..=9 => (50_300, 50_300, 50_200, 50_300, 300),
                _ => (50_300, 51_000, 49_900, 50_300, 300),
            };
            *row = Some(NativeCandle {
                time: start + index as i64 * 60,
                open_paise: open,
                high_paise: high,
                low_paise: low,
                close_paise: close,
                volume,
            });
        }
        let five = std::array::from_fn(|slot| aggregate(&minutes[slot * 5..][..5]));
        let days = vec![vec![SessionStock {
            minutes,
            five,
            history: std::array::from_fn(|_| vec![1000.]),
            turnover: 10_000_000_000.0,
            eligible: true,
            action: false,
        }]];
        let settings = Settings::resolve(
            &DEFINITION,
            serde_json::from_value(json!({"rangeBars":1,"volumeLookback":1}))?,
        )
        .unwrap();
        let frames = simulate(
            &[stock],
            &days,
            &settings,
            NativeCosts::default(),
            10_000_000,
            true,
        )?;
        let fills: Vec<_> = frames
            .iter()
            .flat_map(|frame| &frame.stock_pool.as_ref().unwrap().events)
            .filter_map(|event| match event.event {
                NativeEvent::Fill {
                    side,
                    price_paise,
                    execution_candle_time,
                    ..
                } => Some((side, price_paise, execution_candle_time)),
                _ => None,
            })
            .collect();
        assert_eq!(
            fills,
            [
                (NativeSide::Buy, 50_300, start + 600),
                (NativeSide::Sell, 50_000, start + 900)
            ]
        );
        assert_eq!(frames.last().unwrap().shares, 0);
        Ok(())
    }
}
