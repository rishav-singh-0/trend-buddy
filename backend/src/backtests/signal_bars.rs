use std::{collections::BTreeMap, ops::Range};

use chrono::{DateTime, Datelike, NaiveDate, Weekday};
use trend_buddy_strategy_core::{replay::NativeCandle, settings::Timeframe};

const MINUTE: i64 = 60;

pub(super) fn schedule(
    timeframe: Timeframe,
    windows: &[Range<i64>],
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<Vec<Range<i64>>> {
    let session_date = |timestamp| DateTime::from_timestamp(timestamp, 0).unwrap().date_naive();
    match timeframe {
        Timeframe::Day => windows
            .chunk_by(|left, right| session_date(left.start) == session_date(right.start))
            .map(<[_]>::to_vec)
            .collect(),
        Timeframe::Week => windows
            .chunk_by(|left, right| {
                session_date(left.start).iso_week() == session_date(right.start).iso_week()
            })
            .filter(|week| {
                // Do not treat range-truncated weeks as completed weekly candles.
                let week = session_date(week[0].start).iso_week();
                NaiveDate::from_isoywd_opt(week.year(), week.week(), Weekday::Mon)
                    .is_some_and(|start| start >= from)
                    && NaiveDate::from_isoywd_opt(week.year(), week.week(), Weekday::Sun)
                        .is_some_and(|end| end <= to)
            })
            .map(<[_]>::to_vec)
            .collect(),
        timeframe => {
            let span = match timeframe {
                Timeframe::Minute => MINUTE,
                Timeframe::FiveMinutes => 5 * MINUTE,
                Timeframe::Hour => 60 * MINUTE,
                _ => unreachable!(),
            };
            windows
                .iter()
                .flat_map(|window| {
                    (window.start..window.end)
                        .step_by(span as usize)
                        .take_while(|start| start + span <= window.end)
                        .map(move |start| vec![start..start + span])
                })
                .collect()
        }
    }
}

/// Key each observed signal close by the previous scheduled close. If a whole
/// bar or any of its minutes is missing, the next complete bar restarts warm-up.
pub(super) fn complete_closes(
    bars: &[Vec<Range<i64>>],
    candles: &[NativeCandle],
) -> BTreeMap<i64, Option<i64>> {
    let mut observed = candles.iter().peekable();
    let mut previous = None;
    let mut closes = BTreeMap::new();
    for bar in bars {
        let close = bar.last().expect("scheduled bar has a window").end;
        let complete = bar.iter().all(|window| {
            (window.start..window.end)
                .step_by(MINUTE as usize)
                .all(|expected| {
                    while observed.peek().is_some_and(|candle| candle.time < expected) {
                        observed.next();
                    }
                    if observed
                        .peek()
                        .is_some_and(|candle| candle.time == expected)
                    {
                        observed.next();
                        true
                    } else {
                        false
                    }
                })
        });
        if complete {
            closes.insert(close, previous);
        }
        previous = Some(close);
    }
    closes
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;

    #[test]
    fn higher_timeframes_follow_trading_windows_not_wall_clock_buckets() {
        let monday = NaiveDate::from_ymd_opt(2025, 12, 29).unwrap();
        let start = monday.and_hms_opt(3, 45, 0).unwrap().and_utc().timestamp();
        let friday = start + 4 * 24 * 60 * MINUTE;
        let sunday = monday.checked_add_days(Days::new(6)).unwrap();
        let windows = [
            start..start + 120 * MINUTE,
            start + 150 * MINUTE..start + 225 * MINUTE,
            friday..friday + 375 * MINUTE,
        ];
        let hourly = schedule(Timeframe::Hour, &windows, monday, sunday);
        assert_eq!(hourly.len(), 9);
        assert_eq!(hourly[2], [start + 150 * MINUTE..start + 210 * MINUTE]);
        let daily = schedule(Timeframe::Day, &windows, monday, sunday);
        assert_eq!(daily, [&windows[..2], &windows[2..]]);
        let weekly = schedule(Timeframe::Week, &windows, monday, sunday);
        assert_eq!(weekly, [windows.to_vec()]);
        assert!(
            schedule(
                Timeframe::Week,
                &windows,
                monday,
                sunday.pred_opt().unwrap()
            )
            .is_empty()
        );
    }
}
