use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use trend_buddy_strategy_core::etf::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
struct Session {
    date: NaiveDate,
    ordinal: u32,
    shortened: bool,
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
    if !valid_calendar(&input.calendar) {
        return skip("calendar must be ordered and consecutive");
    }
    let Some(index) = input.calendar.iter().position(|s| s.ordinal == input.today) else {
        return skip("today missing from published calendar");
    };
    let today = &input.calendar[index];
    if today.shortened {
        return hold("not a regular session");
    }
    if let Some(due) = input.held_exit_date {
        if today.date >= due && input.opening.tradable {
            return exit(vec![ETF.into()], Execution::Now, "calendar exit");
        }
        return hold("calendar exit not executable or not yet due");
    }
    let Some(next) = input.calendar.get(index + 1) else {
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
    let Some(last) = input.calendar.get(index + 4) else {
        return skip("calendar must cover the fourth session of the following month");
    };
    if last.date.month() != first.month() {
        return skip("calendar lacks four next-month sessions");
    }
    if last.shortened {
        return hold("planned exit is shortened");
    }
    buy(&input.opening, 1.0, Some(Execution::DateOpen(last.date)))
}
