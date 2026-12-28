use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use trend_buddy_strategy_core::etf::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

pub mod historical_backtest;

const MONTH_EXIT: Field = Field {
    key: "exitSession",
    label: "Exit session of following month",
    unit: "exchange sessions",
    default: 4.,
    min: 1.,
    max: 31.,
    integer: true,
    advanced: false,
};

pub const DEFINITION: Definition = Definition {
    id: "turn_of_the_month",
    version: 1,
    label: "Turn of the month",
    summary: "Buy at the last regular opening of the month and exit at the configured opening in the following month.",
    requires: "Published exchange calendar, ETF openings, turnover and fees.",
    metadata: Metadata {
        instruments: &["ETF"],
        directions: &["Long"],
        horizons: &["Short term"],
        signal_timeframes: &[],
        run_timeframes: Some(&[]),
        market_caps: &[],
        tags: &["Seasonality"],
    },
    research: true,
    fixed_symbol: Some(ETF),
    fields: &[MONTH_EXIT, PARTICIPATION],
    constraints: &[],
    strict_constraints: &[],
};

#[derive(Deserialize)]
pub struct Session {
    pub date: NaiveDate,
    pub ordinal: u32,
    pub shortened: bool,
}

fn valid_calendar(sessions: &[Session]) -> bool {
    sessions
        .windows(2)
        .all(|w| w[0].date < w[1].date && w[0].ordinal.checked_add(1) == Some(w[1].ordinal))
}

#[derive(Deserialize)]
pub struct Turn {
    today: u32,
    calendar: Vec<Session>,
    opening: EtfOpen,
    held_exit_date: Option<NaiveDate>,
}

pub fn evaluate(input: Turn) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: Turn, settings: &Settings) -> Decision {
    evaluate_open(
        input.today,
        &input.calendar,
        &input.opening,
        input.held_exit_date,
        settings,
    )
}

pub fn evaluate_open(
    ordinal: u32,
    calendar: &[Session],
    opening: &EtfOpen,
    held_exit_date: Option<NaiveDate>,
    settings: &Settings,
) -> Decision {
    if !valid_calendar(calendar) {
        return skip("calendar must be ordered and consecutive");
    }
    let Some(index) = calendar.iter().position(|s| s.ordinal == ordinal) else {
        return skip("today missing from published calendar");
    };
    let today = &calendar[index];
    if today.shortened {
        return hold("not a regular session");
    }
    if let Some(due) = held_exit_date {
        if today.date >= due && opening.tradable {
            return exit(vec![ETF.into()], Execution::Now, "calendar exit");
        }
        return hold("calendar exit not executable or not yet due");
    }
    let Some(next) = calendar.get(index + 1) else {
        return skip("calendar must cover the next session");
    };
    let first = next.date;
    if first.month() == today.date.month() {
        return hold("not month-end");
    }
    if today.date.year() * 12 + today.date.month() as i32 + 1
        != first.year() * 12 + first.month() as i32
    {
        return skip("published calendar has no following month");
    }
    let Some(last) = calendar.get(index + settings.count(&MONTH_EXIT)) else {
        return skip("calendar must cover the configured exit session of the following month");
    };
    if last.date.month() != first.month() {
        return skip("calendar does not reach the configured next-month exit session");
    }
    if last.shortened {
        return hold("planned exit is shortened");
    }
    buy(
        opening,
        1.0,
        Some(Execution::DateOpen(last.date)),
        settings.number(&PARTICIPATION),
    )
}
