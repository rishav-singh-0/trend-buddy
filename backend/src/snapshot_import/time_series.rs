use std::collections::BTreeMap;

use super::{
    ApiError, DateTime, Duration, Gap, MINUTE, MissingHistory, NaiveDate, PgConnection,
    RANGE_CALENDAR_ID, RangeCoverage, RangeDay, Session, SnapshotMetadata, StoredCandle, Utc,
    database_error, declared_calendar_id, invalid, is_closed, is_verified_date, local_midnight,
    publish_revision,
};

#[derive(Clone, sqlx::FromRow)]
pub(super) struct IndexedDay {
    #[sqlx(flatten)]
    pub(super) day: RangeDay,
    pub(super) calendar_id: String,
}

pub(super) async fn pin_range(
    connection: &mut PgConnection,
    symbol: &str,
    from: NaiveDate,
    to: NaiveDate,
    provider: Option<(&str, &str)>,
    allow_gaps: bool,
) -> Result<String, ApiError> {
    let date_count = (to - from).num_days() + 1;
    if !(1..=2192).contains(&date_count)
        || !(1900..=9998).contains(&chrono::Datelike::year(&from))
        || !(1900..=9998).contains(&chrono::Datelike::year(&to))
    {
        return Err(invalid(format!(
            "{symbol}: choose up to 2192 ordered calendar dates"
        )));
    }

    let (series_id, currency, source, adjustment_policy, price_scale): (
        i64,
        String,
        String,
        String,
        i16,
    ) = sqlx::query_as(
        "SELECT s.id, i.currency, d.code, s.adjustment_policy, s.price_scale
             FROM instruments i
             LEFT JOIN instrument_history_assignments a ON i.id = a.instrument_id
             JOIN venues v ON v.id = i.venue_id
             JOIN candle_series s ON s.instrument_id = i.id
             JOIN data_sources d ON d.id = s.data_source_id
             WHERE v.code = 'NSE' AND i.symbol = $1 AND i.asset_class = 'equity'
                 AND i.currency = 'INR' AND s.interval_code = '1m' AND s.quantity_scale = 0
                 AND (($2::text IS NULL AND s.id = a.series_id) OR (d.code = $2 AND s.adjustment_policy = $3))
                 AND (d.code <> 'recorded-demo' OR s.adjustment_policy <> 'synthetic')",
    )
    .bind(symbol)
    .bind(provider.map(|(source, _)| source))
    .bind(provider.map(|(_, adjustment)| adjustment))
    .fetch_optional(&mut *connection)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        invalid(format!(
            "{symbol}: no compatible historical source assigned. Configure an imported one-minute NSE series before launching."
        ))
    })?;

    let days: Vec<IndexedDay> = sqlx::query_as(
        "SELECT session_date, starts_at, ends_at, breaks, calendar_id
         FROM historical_series_days WHERE series_id = $1 AND session_date BETWEEN $2 AND $3
         ORDER BY session_date",
    )
    .bind(series_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *connection)
    .await
    .map_err(database_error)?;
    let from = if allow_gaps {
        // Keep the verified suffix rather than losing recent candles to an older
        // unknown session whose continuity cannot be established.
        let mut cutoff = from;
        let mut indexed = days.iter().rev().peekable();
        let mut date = to;
        loop {
            if indexed
                .peek()
                .is_some_and(|row| row.day.session_date == date)
            {
                indexed.next();
            } else if !is_verified_date(date) {
                cutoff = date.succ_opt().expect("validated date");
                break;
            }
            if date == from {
                break;
            }
            date = date.pred_opt().expect("validated date");
        }
        cutoff
    } else {
        from
    };
    let days = days
        .into_iter()
        .filter(|row| row.day.session_date >= from)
        .collect();
    let (days, calendar_ids) = complete_calendar(symbol, from, to, days)?;

    let rows: Vec<StoredCandle> = sqlx::query_as(
        "SELECT starts_at, open_price, high_price, low_price, close_price, volume
         FROM historical_series_candles WHERE series_id = $1 AND starts_at >= $2 AND starts_at < $3
         ORDER BY starts_at",
    )
    .bind(series_id)
    .bind(local_midnight(from))
    .bind(local_midnight(to) + Duration::days(1))
    .fetch_all(&mut *connection)
    .await
    .map_err(database_error)?;
    let sessions = observations(symbol, &days, rows, allow_gaps)?;

    let source_label = "Validated exchange windows from the assigned historical series";
    let calendar = RangeCoverage {
        calendar_id: declared_calendar_id(source_label, &days),
        calendar_source: Some(source_label.into()),
        days,
    };
    let (_, report) = publish_revision(
        connection,
        series_id,
        SnapshotMetadata {
            symbol: symbol.into(),
            currency,
            source,
            adjustment_policy,
            price_scale,
        },
        sessions,
        Some(calendar),
        None,
        Some(&calendar_ids),
    )
    .await?;
    Ok(report.snapshot.revision.clone())
}

pub(super) fn complete_calendar(
    symbol: &str,
    from: NaiveDate,
    to: NaiveDate,
    stored: Vec<IndexedDay>,
) -> Result<(Vec<RangeDay>, BTreeMap<NaiveDate, String>), ApiError> {
    let mut stored = stored.into_iter().peekable();
    let mut days = Vec::new();
    let mut calendar_ids = BTreeMap::new();
    for date in from.iter_days().take_while(|date| *date <= to) {
        let (day, calendar_id) = if stored
            .peek()
            .is_some_and(|row| row.day.session_date == date)
        {
            let row = stored.next().expect("matched stored day");
            (row.day, row.calendar_id)
        } else if is_verified_date(date) {
            let day = if is_closed(date) {
                RangeDay::closed(date)
            } else {
                RangeDay::open(&Session::regular(date))
            };
            (day, RANGE_CALENDAR_ID.into())
        } else {
            return Err(invalid(format!(
                "{symbol}: exchange calendar is unverified for {date}. Import candles with a source-backed calendar for this date."
            )));
        };
        calendar_ids.insert(date, calendar_id);
        days.push(day);
    }
    Ok((days, calendar_ids))
}

#[cfg(test)]
pub(super) fn complete_observations(
    symbol: &str,
    days: &[RangeDay],
    rows: Vec<StoredCandle>,
) -> Result<Vec<(Session, Vec<StoredCandle>)>, ApiError> {
    observations(symbol, days, rows, false)
}

pub(super) fn observations(
    symbol: &str,
    days: &[RangeDay],
    rows: Vec<StoredCandle>,
    allow_gaps: bool,
) -> Result<Vec<(Session, Vec<StoredCandle>)>, ApiError> {
    let mut rows = rows.into_iter().peekable();
    let mut sessions = Vec::new();
    let mut gaps: Vec<(i64, i64)> = Vec::new();
    for session in days.iter().filter_map(RangeDay::session) {
        let mut candles = Vec::new();
        for window in session.windows() {
            let mut missing_from = None;
            for time in (window.start..window.end).step_by(MINUTE as usize) {
                let expected =
                    DateTime::<Utc>::from_timestamp(time, 0).expect("calendar timestamp");
                while rows.peek().is_some_and(|row| row.starts_at < expected) {
                    rows.next(); // Outside the declared schedule or off the minute grid.
                }
                if rows.peek().is_some_and(|row| row.starts_at == expected) {
                    if let Some(start) = missing_from.take() {
                        gaps.push((start, time));
                    }
                    candles.push(rows.next().expect("matched observation"));
                } else {
                    missing_from.get_or_insert(time);
                }
            }
            if let Some(start) = missing_from {
                gaps.push((start, window.end));
            }
        }
        sessions.push((session, candles));
    }
    if !allow_gaps && !gaps.is_empty() {
        let first = DateTime::<Utc>::from_timestamp(gaps[0].0, 0).expect("calendar timestamp");
        let mut error = invalid(format!(
            "{symbol}: {} missing candle ranges, starting {} IST.",
            gaps.len(),
            (first + Duration::minutes(330)).format("%Y-%m-%d %H:%M"),
        ));
        error.1.missing_history = Some(MissingHistory {
            symbol: symbol.into(),
            provider: None,
            missing_minutes: gaps.iter().map(|(start, end)| (end - start) / MINUTE).sum(),
            range_count: gaps.len(),
            gaps: gaps
                .into_iter()
                .take(8)
                .map(|(start, end)| Gap {
                    first: start,
                    last: end - MINUTE,
                    count: (end - start) / MINUTE,
                })
                .collect(),
        });
        return Err(error);
    }
    if sessions.is_empty() || (allow_gaps && sessions.iter().all(|(_, candles)| candles.is_empty()))
    {
        return Err(invalid(format!(
            "{symbol}: no open exchange sessions in the requested period"
        )));
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[test]
    fn missing_minutes_are_counted_with_inclusive_endpoints() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let session = Session::regular(date);
        let start = session.starts_at.timestamp();
        let end = session.ends_at.timestamp();
        let rows = || {
            (start..end)
                .step_by(MINUTE as usize)
                .filter(|&time| time != start && time != end - MINUTE && time != end - 2 * MINUTE)
                .map(|time| StoredCandle {
                    starts_at: DateTime::from_timestamp(time, 0).unwrap(),
                    open_price: 100,
                    high_price: 100,
                    low_price: 100,
                    close_price: 100,
                    volume: 1,
                })
                .collect()
        };
        let days = [RangeDay::open(&session)];
        let optional = observations("BALAMINES", &days, rows(), true)
            .unwrap_or_else(|(_, body)| panic!("{}", body.error));
        assert_eq!(optional[0].1.len(), 372);
        let (status, body) = complete_observations("BALAMINES", &days, rows())
            .err()
            .expect("gaps block launch");
        let coverage = body
            .missing_history
            .as_ref()
            .expect("structured candle gaps");
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(coverage.missing_minutes, 3);
        assert_eq!(coverage.range_count, 2);
        assert_eq!(
            (coverage.gaps[0].first, coverage.gaps[0].last),
            (start, start)
        );
        assert_eq!(coverage.gaps[1].last, end - MINUTE);
    }
}
