use std::{collections::BTreeMap, ops::Range};

use chrono::{DateTime, Datelike, Days, NaiveDate, Weekday};
use trend_buddy_strategy_core::{replay::NativeCandle, settings::Timeframe};

const MINUTE: i64 = 60;

pub(super) fn has_complete_week(from: NaiveDate, to: NaiveDate) -> bool {
    let days_to_monday = (7 - from.weekday().num_days_from_monday()) % 7;
    from.checked_add_days(Days::new(u64::from(days_to_monday + 6)))
        .is_some_and(|sunday| sunday <= to)
}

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
                Timeframe::FifteenMinutes => 15 * MINUTE,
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

pub(super) fn warmup_tail(
    bars: &[Vec<Range<i64>>],
    candles: &[NativeCandle],
    target: usize,
) -> Vec<u64> {
    let closes = complete_closes(bars, candles);
    let mut prices = Vec::new();
    for bar in bars.iter().rev().take(target) {
        let close = bar.last().expect("scheduled bar has a window").end;
        if !closes.contains_key(&close) {
            break;
        }
        let minute = candles
            .binary_search_by_key(&(close - MINUTE), |candle| candle.time)
            .expect("complete signal bar contains its closing minute");
        prices.push(candles[minute].close_paise);
    }
    prices.reverse();
    prices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_range_must_contain_monday_through_sunday() {
        let monday = NaiveDate::from_ymd_opt(2025, 12, 29).unwrap();
        let sunday = monday.checked_add_days(Days::new(6)).unwrap();
        assert!(has_complete_week(monday, sunday));
        assert!(has_complete_week(monday.pred_opt().unwrap(), sunday));
        assert!(!has_complete_week(monday.succ_opt().unwrap(), sunday));
        assert!(!has_complete_week(monday, sunday.pred_opt().unwrap()));
    }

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
        let quarter_hour = schedule(Timeframe::FifteenMinutes, &windows, monday, sunday);
        assert_eq!(quarter_hour.len(), 38);
        assert_eq!(
            quarter_hour[8],
            [start + 150 * MINUTE..start + 165 * MINUTE]
        );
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
