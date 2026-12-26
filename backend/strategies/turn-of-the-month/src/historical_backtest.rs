use std::collections::{BTreeMap, BTreeSet};

use super::{DEFINITION, MONTH_EXIT, Session, evaluate_open};
use anyhow::{Context, ensure};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::json;
use trend_buddy_strategy_core::{
    Decision, Execution,
    etf::{ETF, EtfOpen},
    settings::{PARTICIPATION, Settings},
};

use trend_buddy_strategy_core::replay::{
    CandleInput, NativeCosts, NativeEvent, NativeFrame, NativeSide, ReportModel, StockEvent,
    StockFrame, StockPoolFrame,
    historical::{HistoricalBacktest, HistoricalInput, HistoryPlan},
    report,
};

pub const BACKTEST: HistoricalBacktest = HistoricalBacktest {
    definition: &DEFINITION,
    observation_help: "Provide the calendars as published, prior session traded value, and verified distribution and split history. Use a raw NIFTYBEES snapshot with a declared exchange calendar.",
    prepare,
};

const MODEL: ReportModel = ReportModel {
    name: "etf-calendar-open-v1",
    standard_benchmark: false,
    fill_event_uses_candle_time: true,
};
const TURNOVER_SESSIONS: usize = 20;
const CONTROL_ENTRY_SESSION: usize = 10;

#[derive(Clone, Copy)]
enum Scenario {
    Strategy,
    BuyAndHold,
    MidMonth,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Observations {
    source: String,
    calendars: Vec<Calendar>,
    turnover_paise: BTreeMap<NaiveDate, u64>,
    actions_verified_from: NaiveDate,
    actions_verified_through: NaiveDate,
    split_dates: BTreeSet<NaiveDate>,
    distributions: Vec<Distribution>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Calendar {
    published_at: DateTime<Utc>,
    through: NaiveDate,
    sessions: Vec<CalendarDay>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CalendarDay {
    date: NaiveDate,
    shortened: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Distribution {
    ex_date: NaiveDate,
    payment_date: NaiveDate,
    paise_per_unit: u64,
}

struct Opening<'a> {
    calendar: &'a Calendar,
    index: usize,
    median_turnover_paise: f64,
}

impl Observations {
    fn validate(&self, from: NaiveDate, to: NaiveDate) -> anyhow::Result<()> {
        ensure!(
            !self.source.trim().is_empty() && !self.source.chars().any(char::is_control),
            "Provide source references for the ETF observations"
        );
        ensure!(
            self.actions_verified_from <= from && self.actions_verified_through >= to,
            "The corporate-action coverage must include the entire test range"
        );
        ensure!(
            self.split_dates.range(from..=to).next().is_none(),
            "This backtest does not yet support ETF unit splits or consolidations"
        );
        ensure!(
            self.distributions
                .iter()
                .all(|d| d.ex_date <= d.payment_date && d.paise_per_unit > 0)
                && self
                    .distributions
                    .iter()
                    .map(|d| d.ex_date)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == self.distributions.len(),
            "Provide one positive total distribution per ex-date, with payment on or after that date"
        );
        ensure!(
            self.calendars
                .windows(2)
                .all(|w| w[0].published_at < w[1].published_at)
                && self.calendars.iter().all(|calendar| {
                    calendar
                        .sessions
                        .last()
                        .is_some_and(|last| last.date <= calendar.through)
                        && calendar.sessions.windows(2).all(|w| w[0].date < w[1].date)
                }),
            "Calendar publications and their session dates must be strictly ordered"
        );
        Ok(())
    }

    fn opening(&self, time: i64) -> anyhow::Result<Opening<'_>> {
        // Regular NSE sessions start and end on the same date in UTC and IST.
        let open = DateTime::from_timestamp(time, 0).context("Invalid session start")?;
        let date = open.date_naive();
        let calendar = self.calendars[..self.calendars.partition_point(|c| c.published_at <= open)]
            .last()
            .with_context(|| format!("{date}: no calendar published by the open"))?;
        let index = calendar
            .sessions
            .binary_search_by_key(&date, |day| day.date)
            .map_err(|_| {
                anyhow::anyhow!("{date}: session is absent from the published calendar")
            })?;
        ensure!(
            !calendar.sessions[index].shortened,
            "{date}: the regular candle snapshot conflicts with a shortened published session"
        );
        let next_month = date
            .with_day(1)
            .and_then(|d| d.checked_add_months(chrono::Months::new(2)))
            .and_then(|d| d.pred_opt())
            .context("Invalid calendar horizon")?;
        ensure!(
            calendar.through >= next_month,
            "{date}: published calendar must cover the following month"
        );
        let first = index.checked_sub(TURNOVER_SESSIONS).with_context(|| {
            format!("{date}: need {TURNOVER_SESSIONS} prior sessions in the published calendar")
        })?;
        let mut turnover = [0; TURNOVER_SESSIONS];
        for (value, day) in turnover.iter_mut().zip(&calendar.sessions[first..index]) {
            *value = *self.turnover_paise.get(&day.date).with_context(|| {
                format!("{date}: missing traded-value turnover for {}", day.date)
            })?;
        }
        turnover.sort_unstable();
        let middle = TURNOVER_SESSIONS / 2;
        let median_turnover_paise = (turnover[middle - 1] as f64 + turnover[middle] as f64) / 2.0;
        Ok(Opening {
            calendar,
            index,
            median_turnover_paise,
        })
    }
}

fn prepare(input: HistoricalInput) -> anyhow::Result<HistoryPlan> {
    let observations: Observations = serde_json::from_value(json!(input.observations))
        .context("Invalid ETF observation file")?;
    observations.validate(input.from, input.to)?;
    let settings = Settings::resolve(&DEFINITION, input.parameters).map_err(anyhow::Error::msg)?;
    let costs = input.costs;
    let cash = input.starting_cash_paise;
    Ok(HistoryPlan {
        first_candle_date: input.from,
        bind: Box::new(move |stocks| {
            let [stock] = <[CandleInput; 1]>::try_from(stocks).map_err(|_| {
                anyhow::anyhow!("Turn of the month requires one NIFTYBEES snapshot")
            })?;
            ensure!(stock.symbol == ETF, "Turn of the month requires NIFTYBEES");
            ensure!(
                stock.adjustment == "raw"
                    && !matches!(
                        stock.calendar.as_str(),
                        "archive-observed-sessions-v1" | "single-snapshot-session-v1"
                    ),
                "Use raw NIFTYBEES candles imported with an exchange range calendar"
            );
            let mut recorded_dates = BTreeSet::new();
            for window in &stock.windows {
                let session_date = date(window.start)?;
                ensure!(
                    recorded_dates.insert(session_date),
                    "{session_date}: Turn of the month only supports one continuous window per trading date"
                );
                observations.opening(window.start)?;
            }
            for distribution in &observations.distributions {
                ensure!(
                    !(input.from..=input.to).contains(&distribution.ex_date)
                        || recorded_dates.contains(&distribution.ex_date),
                    "Distribution ex-date {} must be a recorded session",
                    distribution.ex_date
                );
            }
            Ok(Box::new(move || {
                let (benchmark, marks) = comparison(
                    &stock,
                    &observations,
                    &settings,
                    costs,
                    cash,
                    Scenario::BuyAndHold,
                )?;
                let (control, _) = comparison(
                    &stock,
                    &observations,
                    &settings,
                    costs,
                    cash,
                    Scenario::MidMonth,
                )?;
                let frames = simulate(
                    &stock,
                    &observations,
                    &settings,
                    costs,
                    cash,
                    Scenario::Strategy,
                )?;
                let open_units = frames.last().map_or(0, |frame| frame.shares);
                let exposure = frames.iter().filter(|frame| frame.shares > 0).count();
                let mut output = report::summarize(&[stock], frames, cash, costs, MODEL)?;
                output.result["openUnits"] = json!(open_units);
                output.result["exposureMinutes"] = json!(exposure);
                output.result["benchmark"] = benchmark;
                output.result["calendarControl"] = control;
                for point in output.result["equity"]
                    .as_array_mut()
                    .expect("report equity array")
                {
                    point["benchmarkPaise"] =
                        json!(marks[&point["time"].as_i64().expect("equity timestamp")]);
                }
                Ok(output)
            }))
        }),
    })
}

fn date(time: i64) -> anyhow::Result<NaiveDate> {
    Ok(DateTime::from_timestamp(time, 0)
        .context("Invalid session date")?
        .date_naive())
}

fn comparison(
    stock: &CandleInput,
    observations: &Observations,
    settings: &Settings,
    costs: NativeCosts,
    cash: u64,
    scenario: Scenario,
) -> anyhow::Result<(serde_json::Value, BTreeMap<i64, u64>)> {
    let frames = simulate(stock, observations, settings, costs, cash, scenario)?;
    let equity = frames.last().context("No ETF sessions")?.equity_paise;
    let mut peak = cash;
    let mut drawdown = 0.0_f64;
    for frame in &frames {
        peak = peak.max(frame.equity_paise);
        drawdown = drawdown.max((peak - frame.equity_paise) as f64 / peak as f64 * 100.0);
    }
    let mut windows = stock.windows.iter().peekable();
    let marks = frames
        .into_iter()
        .filter_map(|frame| {
            windows
                .next_if(|window| window.end == frame.time)
                .map(|_| (frame.time, frame.equity_paise))
        })
        .collect();
    Ok((
        json!({
            "finalEquityPaise": equity,
            "pnlPaise": i128::from(equity) - i128::from(cash),
            "returnPct": (equity as f64 / cash as f64 - 1.0) * 100.0,
            "drawdownPct": drawdown,
        }),
        marks,
    ))
}

fn simulate(
    stock: &CandleInput,
    observations: &Observations,
    settings: &Settings,
    costs: NativeCosts,
    mut cash: u64,
    scenario: Scenario,
) -> anyhow::Result<Vec<NativeFrame>> {
    let mut shares = 0;
    let mut due = None;
    let mut mark = 0;
    let mut receivables = BTreeMap::<NaiveDate, u64>::new();
    let mut frames = Vec::new();
    let mut candles = stock.candles.iter().copied().peekable();
    for window in &stock.windows {
        let session_date = date(window.start)?;
        let opening = observations.opening(window.start)?;
        for distribution in observations
            .distributions
            .iter()
            .filter(|d| d.ex_date == session_date)
        {
            let amount = distribution
                .paise_per_unit
                .checked_mul(shares)
                .context("Distribution overflow")?;
            let payment = receivables.entry(distribution.payment_date).or_default();
            *payment = payment
                .checked_add(amount)
                .context("Distribution overflow")?;
        }
        // Cash pays at the end of the payment date; never fund that day's opening order with it.
        while receivables
            .first_key_value()
            .is_some_and(|(date, _)| *date < session_date)
        {
            cash = cash
                .checked_add(receivables.pop_first().unwrap().1)
                .context("Cash overflow")?;
        }
        let calendar: Vec<_> = opening
            .calendar
            .sessions
            .iter()
            .enumerate()
            .map(|(index, day)| Session {
                date: day.date,
                ordinal: index as u32,
                shortened: day.shortened,
            })
            .collect();
        let mut events = Vec::new();
        if let Some(candle) = candles
            .peek()
            .filter(|c| c.time == window.start && c.volume > 0)
        {
            let (bid, ask) = costs.bid_ask(candle.open_paise)?;
            let view = EtfOpen::new(
                ask as f64,
                cash as f64,
                opening.median_turnover_paise,
                costs.charge_paise as f64,
                true,
            );
            let decision = match scenario {
                Scenario::Strategy => {
                    evaluate_open(opening.index as u32, &calendar, &view, due, settings)
                }
                Scenario::BuyAndHold if shares == 0 => trend_buddy_strategy_core::etf::buy(
                    &EtfOpen::new(
                        ask as f64,
                        cash as f64,
                        cash as f64,
                        costs.charge_paise as f64,
                        true,
                    ),
                    1.0,
                    None,
                    1.0,
                ),
                Scenario::MidMonth if due.is_some_and(|date| session_date >= date) => {
                    trend_buddy_strategy_core::exit(
                        vec![ETF.into()],
                        Execution::Now,
                        "calendar control exit",
                    )
                }
                Scenario::MidMonth if due.is_none() => {
                    let index = opening.index;
                    let session_in_month = calendar[..=index]
                        .iter()
                        .rev()
                        .take_while(|day| day.date.month() == session_date.month())
                        .count();
                    match calendar.get(index + settings.count(&MONTH_EXIT)) {
                        Some(exit)
                            if session_in_month == CONTROL_ENTRY_SESSION && !exit.shortened =>
                        {
                            trend_buddy_strategy_core::etf::buy(
                                &view,
                                1.0,
                                Some(Execution::DateOpen(exit.date)),
                                settings.number(&PARTICIPATION),
                            )
                        }
                        _ => trend_buddy_strategy_core::hold("outside the control window"),
                    }
                }
                _ => trend_buddy_strategy_core::hold("position retained"),
            };
            let order = match decision {
                Decision::Enter { trades } => {
                    let trade = &trades[0];
                    due = match trade.exit_at {
                        Some(Execution::DateOpen(exit)) => Some(exit),
                        None if matches!(scenario, Scenario::BuyAndHold) => None,
                        _ => anyhow::bail!("ETF strategy returned no dated exit"),
                    };
                    shares = trade.legs[0]
                        .quantity
                        .min(cash.saturating_sub(costs.charge_paise) / ask);
                    ensure!(shares > 0, "ETF order cannot be funded");
                    cash -= shares * ask + costs.charge_paise;
                    Some((NativeSide::Buy, ask, shares))
                }
                Decision::Exit { .. } => {
                    due = None;
                    let sold = std::mem::take(&mut shares);
                    let proceeds = sold.checked_mul(bid).context("Sale proceeds overflow")?
                        - costs.charge_paise;
                    cash = cash.checked_add(proceeds).context("Cash overflow")?;
                    Some((NativeSide::Sell, bid, sold))
                }
                Decision::Skip { reason } => {
                    events.push(NativeEvent::Skipped {
                        required_candles: 0,
                        consecutive_candles: 0,
                        reason: reason.into(),
                    });
                    None
                }
                _ => None,
            };
            if let Some((side, price_paise, quantity)) = order {
                events.push(NativeEvent::Fill {
                    order_id: format!("ETF-{}", window.start),
                    side,
                    shares: quantity,
                    price_paise,
                    charges_paise: costs.charge_paise as i64,
                    charge_breakdown: None,
                    slippage_paise: costs.slippage_paise,
                    execution_candle_time: window.start,
                    cutoff: false,
                });
            }
        } else {
            events.push(NativeEvent::Skipped {
                required_candles: 1,
                consecutive_candles: 0,
                reason: if due.is_some_and(|d| d <= session_date) {
                    "Exit delayed: no tradable opening"
                } else {
                    "No tradable opening"
                }
                .into(),
            });
        }
        for time in (window.start + 60..=window.end).step_by(60) {
            let candle = candles.next_if(|candle| candle.time == time - 60);
            if let Some(candle) = candle {
                mark = candle.close_paise;
            }
            if time == window.end {
                cash = cash
                    .checked_add(receivables.remove(&session_date).unwrap_or(0))
                    .context("Cash overflow")?;
            }
            let equity = receivables.values().try_fold(
                u128::from(cash) + u128::from(shares) * u128::from(mark),
                |total, amount| {
                    total
                        .checked_add(u128::from(*amount))
                        .context("Equity overflow")
                },
            )?;
            frames.push(NativeFrame {
                time,
                candle: None,
                events: Vec::new(),
                cash_paise: cash,
                spendable_cash_paise: cash,
                shares,
                equity_paise: equity.try_into()?,
                stock_pool: Some(StockPoolFrame {
                    stocks: vec![StockFrame {
                        symbol: ETF.into(),
                        candle,
                        shares,
                    }],
                    events: std::mem::take(&mut events)
                        .into_iter()
                        .map(|event| StockEvent {
                            symbol: ETF.into(),
                            event,
                        })
                        .collect(),
                }),
            });
        }
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use trend_buddy_strategy_core::replay::NativeCandle;

    #[test]
    fn month_end_uses_published_calendar_caps_units_and_defers_a_missing_exit() -> anyhow::Result<()>
    {
        let day = |month, day| NaiveDate::from_ymd_opt(2025, month, day).unwrap();
        let start = |day| trend_buddy_strategy_core::intraday::regular_open(day).timestamp();
        let days: Vec<_> = (3..=31)
            .map(|n| day(1, n))
            .filter(|date| date.weekday().number_from_monday() <= 5)
            .chain([day(2, 3), day(2, 4), day(2, 5)])
            .collect();
        let calendar = Calendar {
            published_at: DateTime::from_timestamp(start(day(1, 3)), 0).unwrap(),
            through: day(3, 31),
            sessions: days
                .iter()
                .map(|&date| CalendarDay {
                    date,
                    shortened: false,
                })
                .collect(),
        };
        let observations = Observations {
            source: "Synthetic timing regression".into(),
            calendars: vec![
                calendar,
                Calendar {
                    published_at: DateTime::from_timestamp(start(day(2, 5)) + 1, 0).unwrap(),
                    through: day(3, 31),
                    sessions: Vec::new(),
                },
            ],
            turnover_paise: days.iter().map(|&date| (date, 3_000)).collect(),
            actions_verified_from: day(1, 31),
            actions_verified_through: day(2, 5),
            split_dates: BTreeSet::new(),
            distributions: vec![Distribution {
                ex_date: day(2, 3),
                payment_date: day(2, 5),
                paise_per_unit: 2,
            }],
        };
        let stock = CandleInput {
            symbol: ETF.into(),
            windows: [day(1, 31), day(2, 3), day(2, 4), day(2, 5)]
                .into_iter()
                .map(|d| start(d)..start(d) + 60)
                .collect(),
            candles: [(day(1, 31), 9), (day(2, 3), 12), (day(2, 5), 20)]
                .into_iter()
                .map(|(d, price)| NativeCandle {
                    time: start(d),
                    open_paise: price,
                    high_paise: price,
                    low_paise: price,
                    close_paise: price,
                    volume: 10,
                })
                .collect(),
            source: "synthetic".into(),
            adjustment: "raw".into(),
            calendar: "synthetic".into(),
        };
        let settings = Settings::resolve(
            &DEFINITION,
            serde_json::from_value(json!({"exitSession": 2}))?,
        )
        .unwrap();
        let costs = NativeCosts {
            charge_paise: 1,
            slippage_paise: 1,
            broker: None,
        };
        let frames = simulate(
            &stock,
            &observations,
            &settings,
            costs,
            100,
            Scenario::Strategy,
        )?;
        assert_eq!(
            frames.iter().map(|f| f.shares).collect::<Vec<_>>(),
            [3, 3, 3, 0]
        );
        assert_eq!(frames[0].cash_paise, 69); // 1% of ₹30 turnover buys three units at 10 paise.
        assert_eq!(frames[1].equity_paise, 111); // Includes an unpaid six-paise distribution.
        assert_eq!(frames[2].cash_paise, 69);
        assert_eq!(frames[3].cash_paise, 131); // Delayed sale at 19 paise, fee and distribution.
        assert!(matches!(
            frames[2].stock_pool.as_ref().unwrap().events[0].event,
            NativeEvent::Skipped { .. }
        ));
        Ok(())
    }
}
