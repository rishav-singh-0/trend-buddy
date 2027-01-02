mod provider_history;
mod session_profiles;
pub(crate) use provider_history::{pin_history, pin_warmup};

use std::collections::BTreeMap;
use std::ops::{Bound, Range};
use std::time::SystemTime;

use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256, digest::Output};
use sqlx::postgres::types::PgRange;
use sqlx::{FromRow, PgConnection, PgPool, Postgres, QueryBuilder};

mod time_series;

#[derive(Debug, FromRow, PartialEq, Eq)]
pub(crate) struct StoredCandle {
    pub(crate) starts_at: DateTime<Utc>,
    pub(crate) open_price: i64,
    pub(crate) high_price: i64,
    pub(crate) low_price: i64,
    pub(crate) close_price: i64,
    pub(crate) volume: i64,
}

async fn read_candles(
    connection: &mut PgConnection,
    revision_id: i64,
    series_id: i64,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> sqlx::Result<Vec<StoredCandle>> {
    sqlx::query_as::<_, StoredCandle>(
        r#"
        SELECT starts_at, open_price, high_price, low_price, close_price, volume
        FROM historical_candles
        WHERE snapshot_revision_id = $1 AND series_id = $2
          AND starts_at >= $3 AND starts_at < $4
        ORDER BY starts_at
        "#,
    )
    .bind(revision_id)
    .bind(series_id)
    .bind(start)
    .bind(end)
    .fetch_all(connection)
    .await
}

const MINUTE: i64 = 60;
use trend_buddy_strategy_core::intraday::REGULAR_MINUTES;
const MAX_UPLOAD_ROWS: usize = REGULAR_MINUTES * 2;
// See the exchange source links in backend/README.md.
const RANGE_CALENDAR_ID: &str = "nse-cm-2026-11-23-to-30-v1";
const RANGE_CALENDAR_MONTH: &str = "2026-11";
const FIRST_VERIFIED_DAY: u32 = 23;
const LAST_VERIFIED_DAY: u32 = 30;
const DEFAULT_PRICE_SCALE: i16 = 6;
const RECORDED_SOURCE: &str = "recorded-demo";
const RECORDED_POLICY: &str = "synthetic";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    #[serde(default)]
    assign_history: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Upload {
    symbol: String,
    venue: String,
    interval: String,
    source: String,
    adjustment_policy: String,
    session_date: Option<String>,
    session_kind: String,
    instrument: Option<InstrumentDeclaration>,
    candles: Option<Vec<UploadCandle>>,
    sessions: Option<Vec<DailyUpload>>,
    calendar: Option<CalendarDeclaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DailyUpload {
    session_date: String,
    candles: Vec<UploadCandle>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalendarDeclaration {
    source: String,
    days: Vec<CalendarDayDeclaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CalendarDayDeclaration {
    session_date: String,
    kind: DayKind,
    opens_at: Option<String>,
    closes_at: Option<String>,
    windows: Option<Vec<TradingWindow>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TradingWindow {
    opens_at: String,
    closes_at: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DayKind {
    Regular,
    Closed,
    Special,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstrumentDeclaration {
    tick_size: Box<RawValue>,
    lot_size: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadCandle {
    time: i64,
    open: Box<RawValue>,
    high: Box<RawValue>,
    low: Box<RawValue>,
    close: Box<RawValue>,
    volume: i64,
}

pub(crate) struct Session {
    pub(crate) date: NaiveDate,
    pub(crate) starts_at: DateTime<Utc>,
    pub(crate) ends_at: DateTime<Utc>,
    breaks: Vec<PgRange<i32>>,
}

impl Session {
    pub(crate) fn regular(date: NaiveDate) -> Self {
        let starts_at = trend_buddy_strategy_core::intraday::regular_open(date);

        Self {
            date,
            starts_at,
            ends_at: starts_at + Duration::minutes(REGULAR_MINUTES as i64),
            breaks: Vec::new(),
        }
    }

    pub(crate) fn windows(&self) -> impl Iterator<Item = Range<i64>> + '_ {
        let start = self.starts_at.timestamp();
        let breaks = self.breaks.iter().map(move |gap| {
            let (Bound::Included(from), Bound::Excluded(to)) = (gap.start, gap.end) else {
                unreachable!("trading breaks are bounded half-open ranges");
            };
            (
                start + i64::from(from) * MINUTE,
                start + i64::from(to) * MINUTE,
            )
        });
        std::iter::once(start)
            .chain(breaks.clone().map(|(_, end)| end))
            .zip(
                breaks
                    .map(|(start, _)| start)
                    .chain(std::iter::once(self.ends_at.timestamp())),
            )
            .map(|(start, end)| start..end)
    }

    fn recorded_window(starts_at: DateTime<Utc>, ends_at: DateTime<Utc>) -> Option<Self> {
        let session = Self::regular(starts_at.date_naive());
        (session.starts_at <= starts_at
            && starts_at < ends_at
            && ends_at <= session.ends_at
            && starts_at.timestamp() % MINUTE == 0
            && ends_at.timestamp() % MINUTE == 0
            && starts_at.timestamp_subsec_nanos() == 0
            && ends_at.timestamp_subsec_nanos() == 0)
            .then_some(Self {
                date: session.date,
                starts_at,
                ends_at,
                breaks: Vec::new(),
            })
    }
}

#[derive(Clone, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RangeDay {
    pub(crate) session_date: NaiveDate,
    pub(crate) starts_at: Option<DateTime<Utc>>,
    pub(crate) ends_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing)]
    breaks: Vec<PgRange<i32>>,
}

impl RangeDay {
    fn closed(date: NaiveDate) -> Self {
        Self {
            session_date: date,
            starts_at: None,
            ends_at: None,
            breaks: Vec::new(),
        }
    }

    fn open(session: &Session) -> Self {
        Self {
            session_date: session.date,
            starts_at: Some(session.starts_at),
            ends_at: Some(session.ends_at),
            breaks: session.breaks.clone(),
        }
    }
    fn session(&self) -> Option<Session> {
        Some(Session {
            date: self.session_date,
            starts_at: self.starts_at?,
            ends_at: self.ends_at?,
            breaks: self.breaks.clone(),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RangeCoverage {
    pub(crate) calendar_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    calendar_source: Option<String>,
    pub(crate) days: Vec<RangeDay>,
}

#[derive(FromRow)]
struct Instrument {
    id: i64,
    currency: String,
}

#[derive(FromRow)]
struct Series {
    id: i64,
    price_scale: i16,
    quantity_scale: i16,
}

#[derive(Serialize)]
struct Candle {
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: i64,
}

#[derive(Serialize)]
struct Gap {
    first: i64,
    last: i64,
    count: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    symbol: String,
    venue: &'static str,
    currency: String,
    interval: &'static str,
    source: String,
    revision: String,
    adjustment_policy: String,
    session_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<RangeCoverage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trading_windows: Vec<Range<i64>>,
    expected_count: usize,
    observed_count: usize,
    gaps: Vec<Gap>,
    candles: Vec<Candle>,
}

#[derive(Serialize)]
pub struct PublishedSnapshot {
    #[serde(flatten)]
    snapshot: Snapshot,
    created: bool,
}

#[derive(Serialize)]
pub struct ErrorBody {
    pub(crate) error: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "missingHistory")]
    pub(crate) missing_history: Option<MissingHistory>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MissingHistory {
    symbol: String,
    provider: Option<&'static str>,
    missing_minutes: i64,
    range_count: usize,
    gaps: Vec<Gap>,
}

pub(crate) type ApiError = (StatusCode, Json<ErrorBody>);

pub async fn publish(
    State(pool): State<PgPool>,
    Query(options): Query<ImportOptions>,
    payload: Result<Json<Upload>, JsonRejection>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let Json(upload) = payload.map_err(|error| api_error(error.status(), error.body_text()))?;
    let (inputs, range) = validate_upload(&upload)?;
    if options.assign_history && range.is_none() {
        return Err(invalid(
            "Import a candle range with a verified calendar to assign a backtest source",
        ));
    }
    let registration = upload
        .instrument
        .as_ref()
        .map(|instrument| {
            let tick_size = parse_price(&instrument.tick_size, DEFAULT_PRICE_SCALE)
                .ok_or_else(|| invalid(format!(
                    "instrument.tickSize must be a positive decimal representable at {DEFAULT_PRICE_SCALE} decimal places",
                )))?;
            if instrument.lot_size <= 0 {
                return Err(invalid("instrument.lotSize must be a positive integer"));
            }
            Ok((tick_size, instrument.lot_size))
        })
        .transpose()?;
    let mut transaction = pool.begin().await.map_err(database_error)?;

    if let Some((tick_size, lot_size)) = registration {
        sqlx::query("INSERT INTO venues (code) VALUES ('NSE') ON CONFLICT (code) DO NOTHING")
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        sqlx::query(
            "INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
             SELECT id, $1, 'equity', 'INR', $2::text::numeric, $3 FROM venues WHERE code = 'NSE'
             ON CONFLICT (venue_id, symbol, asset_class) DO NOTHING",
        )
        .bind(&upload.symbol)
        .bind(format!("{tick_size}e-{DEFAULT_PRICE_SCALE}"))
        .bind(lot_size)
        .execute(&mut *transaction)
        .await
        .map_err(database_error)?;
    }

    let instrument: Instrument = sqlx::query_as(
        "SELECT instrument.id, instrument.currency FROM instruments instrument
         JOIN venues venue ON venue.id = instrument.venue_id
         WHERE venue.code = 'NSE' AND instrument.symbol = $1 AND instrument.asset_class = 'equity'",
    )
    .bind(&upload.symbol)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        invalid("Unknown NSE equity symbol. Check the symbol or supply instrument.tickSize and instrument.lotSize")
    })?;

    sqlx::query("INSERT INTO data_sources (code) VALUES ($1) ON CONFLICT (code) DO NOTHING")
        .bind(&upload.source)
        .execute(&mut *transaction)
        .await
        .map_err(database_error)?;

    sqlx::query(
        "INSERT INTO candle_series
            (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
         SELECT $1, id, '1m', $3, $4, 0 FROM data_sources WHERE code = $2
         ON CONFLICT (instrument_id, data_source_id, interval_code, adjustment_policy) DO NOTHING",
    )
    .bind(instrument.id)
    .bind(&upload.source)
    .bind(&upload.adjustment_policy)
    .bind(DEFAULT_PRICE_SCALE)
    .execute(&mut *transaction)
    .await
    .map_err(database_error)?;

    let series: Series = sqlx::query_as(
        "SELECT series.id, series.price_scale, series.quantity_scale
         FROM candle_series series JOIN data_sources source ON source.id = series.data_source_id
         WHERE series.instrument_id = $1 AND source.code = $2
           AND series.interval_code = '1m' AND series.adjustment_policy = $3",
    )
    .bind(instrument.id)
    .bind(&upload.source)
    .bind(&upload.adjustment_policy)
    .fetch_one(&mut *transaction)
    .await
    .map_err(database_error)?;

    if series.quantity_scale != 0 {
        return Err(invalid("The existing candle series uses fractional volume"));
    }

    let mut session_candles = Vec::with_capacity(inputs.len());
    for (session, rows) in inputs {
        let candles = normalize_candles(rows, &session, series.price_scale).map_err(
            |(status, Json(error))| {
                if range.is_some() {
                    api_error(status, format!("{}: {}", session.date, error.error))
                } else {
                    (status, Json(error))
                }
            },
        )?;
        session_candles.push((session, candles));
    }
    let metadata = SnapshotMetadata {
        symbol: upload.symbol,
        currency: instrument.currency,
        source: upload.source,
        adjustment_policy: upload.adjustment_policy,
        price_scale: series.price_scale,
    };
    let published = publish_revision(
        &mut transaction,
        series.id,
        metadata,
        session_candles,
        range,
        None,
        None,
    )
    .await?;
    if options.assign_history {
        sqlx::query(
            "INSERT INTO instrument_history_assignments (instrument_id, series_id) VALUES ($1, $2)
             ON CONFLICT (instrument_id) DO UPDATE SET series_id = EXCLUDED.series_id",
        )
        .bind(instrument.id)
        .bind(series.id)
        .execute(&mut *transaction)
        .await
        .map_err(database_error)?;
    }
    transaction.commit().await.map_err(database_error)?;
    Ok(published)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchivePublication {
    calendar: CalendarDeclaration,
    #[serde(default)]
    exclusions: Vec<ArchiveExclusion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveExclusion {
    time: i64,
    reason: String,
}

struct ArchiveLineage {
    id: i64,
    revision: String,
    exclusions: BTreeMap<i64, String>,
}

/// Publish a calendar-backed revision of a stored archive without re-uploading its candles.
pub async fn publish_archive(
    State(pool): State<PgPool>,
    Path(revision): Path<String>,
    Json(input): Json<ArchivePublication>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let mut transaction = pool.begin().await.map_err(database_error)?;
    let stored = lookup_revision(&mut transaction, &revision).await?;
    if stored.calendar_id.is_some() || stored.metadata.source == RECORDED_SOURCE {
        return Err(invalid(
            "Choose a historical archive revision without a pinned calendar",
        ));
    }
    let local_date = |time: DateTime<Utc>| (time + Duration::minutes(330)).date_naive();
    let first = local_date(stored.starts_at);
    let last = local_date(stored.ends_at - Duration::microseconds(1));
    if (last - first).num_days() > 2191 {
        return Err(invalid(
            "An archive publication supports up to 2192 calendar dates",
        ));
    }
    let schedule = declared_schedule(&input.calendar, first..=last, false)?;
    let mut days = Vec::with_capacity(schedule.len());
    let mut sessions = Vec::new();
    for (date, session) in schedule {
        if let Some(session) = session {
            let session = completed_session(session)?;
            days.push(RangeDay::open(&session));
            sessions.push((session, Vec::new()));
        } else {
            days.push(RangeDay::closed(date));
        }
    }
    if sessions.is_empty() {
        return Err(invalid("The calendar must contain an open trading date"));
    }
    let mut exclusions = BTreeMap::new();
    for exclusion in input.exclusions {
        if exclusion.reason.trim().is_empty()
            || exclusion.reason.len() > 512
            || exclusion.reason.chars().any(char::is_control)
        {
            return Err(invalid(
                "Give every excluded candle a reason of 1 to 512 bytes",
            ));
        }
        if exclusions
            .insert(exclusion.time, exclusion.reason)
            .is_some()
        {
            return Err(invalid("List each excluded candle timestamp only once"));
        }
    }
    let mut unmatched = exclusions
        .keys()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    let rows = read_candles(
        &mut transaction,
        stored.revision_id,
        stored.series_id,
        stored.starts_at,
        stored.ends_at,
    )
    .await
    .map_err(database_error)?;
    let mut by_date = sessions.iter_mut().peekable();
    for row in rows {
        let date = local_date(row.starts_at);
        while by_date
            .peek()
            .is_some_and(|(session, _)| session.date < date)
        {
            by_date.next();
        }
        let time = row.starts_at.timestamp();
        if let Some((_, candles)) = by_date.peek_mut().filter(|(session, _)| {
            session.date == date
                && time % MINUTE == 0
                && row.starts_at.timestamp_subsec_nanos() == 0
                && session.windows().any(|window| window.contains(&time))
        }) {
            candles.push(row);
        } else if !unmatched.remove(&time) {
            return Err(invalid(format!(
                "Archive candle {} is outside the declared trading windows; verify the calendar or explicitly document this exclusion",
                row.starts_at.to_rfc3339()
            )));
        }
    }
    if let Some(time) = unmatched.first() {
        return Err(invalid(format!(
            "Exclusion {time} does not match an out-of-window archive candle"
        )));
    }
    if sessions.iter().all(|(_, candles)| candles.is_empty()) {
        return Err(invalid("No archive candles remain in the trading windows"));
    }
    let coverage = RangeCoverage {
        calendar_id: declared_calendar_id(&input.calendar.source, &days),
        calendar_source: Some(input.calendar.source),
        days,
    };
    let lineage = ArchiveLineage {
        id: stored.revision_id,
        revision: revision.to_ascii_lowercase(),
        exclusions,
    };
    let published = publish_revision(
        &mut transaction,
        stored.series_id,
        stored.metadata,
        sessions,
        Some(coverage),
        Some(lineage),
        None,
    )
    .await?;
    transaction.commit().await.map_err(database_error)?;
    Ok(published)
}

async fn publish_revision(
    connection: &mut PgConnection,
    series_id: i64,
    metadata: SnapshotMetadata,
    sessions: Vec<(Session, Vec<StoredCandle>)>,
    range: Option<RangeCoverage>,
    archive: Option<ArchiveLineage>,
    pinned_calendar_ids: Option<&BTreeMap<NaiveDate, String>>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let (first, first_candles) = sessions.first().expect("validated session input");
    let (last, _) = sessions.last().expect("validated session input");
    let hash = if let Some(coverage) = &range {
        let mut hash = Sha256::new();
        hash.update(b"trend-buddy/historical-range-snapshot/v1\0");
        if let Some(ids) = pinned_calendar_ids {
            hash.update(b"backtest-input/v1\0");
            hash.update((ids.len() as u32).to_be_bytes());
            for (date, id) in ids {
                hash.update(date.num_days_from_ce().to_be_bytes());
                hash.update((id.len() as u32).to_be_bytes());
                hash.update(id.as_bytes());
            }
        }
        hash.update((coverage.calendar_id.len() as u32).to_be_bytes());
        hash.update(coverage.calendar_id.as_bytes());
        // Each open session contributes its bounds and normalized candles.
        // The pinned calendar and the outer session dates determine every closed date.
        for (session, candles) in &sessions {
            hash.update(content_hash(&metadata, session, candles));
        }
        if let Some(archive) = &archive {
            hash.update(b"archive-publication/v1\0");
            hash.update(archive.revision.as_bytes());
            for (time, reason) in &archive.exclusions {
                hash.update(time.to_be_bytes());
                hash.update((reason.len() as u32).to_be_bytes());
                hash.update(reason.as_bytes());
            }
        }
        hash.finalize()
    } else {
        content_hash(&metadata, first, first_candles)
    };

    // The unique hash is the publication lock. A competing retry waits for the first
    // transaction, and can report reuse only once the complete revision has committed.
    let revision: Option<i64> = sqlx::query_scalar(
        "INSERT INTO snapshot_revisions (content_hash) VALUES ($1)
         ON CONFLICT (content_hash) DO NOTHING RETURNING id",
    )
    .bind(&hash[..])
    .fetch_optional(&mut *connection)
    .await
    .map_err(database_error)?;

    if let Some(revision_id) = revision {
        if let Some(ids) = pinned_calendar_ids {
            sqlx::query("INSERT INTO backtest_input_pins (snapshot_revision_id, calendar_ids) VALUES ($1, $2)")
                .bind(revision_id)
                .bind(sqlx::types::Json(ids))
                .execute(&mut *connection)
                .await
                .map_err(database_error)?;
        }
        sqlx::query(
            "INSERT INTO snapshot_series (snapshot_revision_id, series_id, starts_at, ends_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(revision_id)
        .bind(series_id)
        .bind(range.as_ref().map_or(first.starts_at, |coverage| {
            let date = coverage
                .days
                .first()
                .expect("validated calendar")
                .session_date;
            if date == first.date {
                first.starts_at
            } else {
                local_midnight(date)
            }
        }))
        .bind(range.as_ref().map_or(last.ends_at, |coverage| {
            let date = coverage
                .days
                .last()
                .expect("validated calendar")
                .session_date;
            if date == last.date {
                last.ends_at
            } else {
                local_midnight(date) + Duration::days(1)
            }
        }))
        .execute(&mut *connection)
        .await
        .map_err(database_error)?;

        if let Some(coverage) = &range {
            sqlx::query(
                "INSERT INTO snapshot_ranges (snapshot_revision_id, series_id, calendar_id, calendar_source)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(revision_id)
            .bind(series_id)
            .bind(&coverage.calendar_id)
            .bind(&coverage.calendar_source)
            .execute(&mut *connection)
            .await
            .map_err(database_error)?;

            for days in coverage.days.chunks(1000) {
                let mut insert = QueryBuilder::<Postgres>::new(
                    "INSERT INTO snapshot_range_days
                     (snapshot_revision_id, session_date, starts_at, ends_at, breaks) ",
                );
                insert.push_values(days, |mut row, day| {
                    row.push_bind(revision_id)
                        .push_bind(day.session_date)
                        .push_bind(day.starts_at)
                        .push_bind(day.ends_at)
                        .push_bind(&day.breaks);
                });
                insert
                    .build()
                    .persistent(false)
                    .execute(&mut *connection)
                    .await
                    .map_err(database_error)?;
            }
        }

        if let Some(archive) = archive {
            sqlx::query(
                "INSERT INTO snapshot_archive_publications
                 (snapshot_revision_id, archive_revision_id, exclusions) VALUES ($1, $2, $3)",
            )
            .bind(revision_id)
            .bind(archive.id)
            .bind(sqlx::types::Json(archive.exclusions))
            .execute(&mut *connection)
            .await
            .map_err(database_error)?;
        }

        let candle_rows: Vec<_> = sessions.iter().flat_map(|(_, candles)| candles).collect();
        for batch in candle_rows.chunks(4000) {
            let mut insert = QueryBuilder::<Postgres>::new(
                "INSERT INTO historical_candles
                 (snapshot_revision_id, series_id, starts_at, open_price, high_price, low_price, close_price, volume) ",
            );
            insert.push_values(batch.iter().copied(), |mut row, candle| {
                row.push_bind(revision_id)
                    .push_bind(series_id)
                    .push_bind(candle.starts_at)
                    .push_bind(candle.open_price)
                    .push_bind(candle.high_price)
                    .push_bind(candle.low_price)
                    .push_bind(candle.close_price)
                    .push_bind(candle.volume);
            });
            insert
                .build()
                .persistent(false)
                .execute(&mut *connection)
                .await
                .map_err(database_error)?;
        }
    }

    let created = revision.is_some();
    let (session, candles) = sessions
        .into_iter()
        .next()
        .expect("validated session input");
    let snapshot = snapshot(metadata, format!("{hash:x}"), session, candles, range);
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(PublishedSnapshot { snapshot, created })))
}

#[derive(FromRow)]
pub(crate) struct StoredSnapshot {
    #[sqlx(flatten)]
    pub(crate) metadata: SnapshotMetadata,
    pub(crate) revision_id: i64,
    pub(crate) series_id: i64,
    pub(crate) starts_at: DateTime<Utc>,
    pub(crate) ends_at: DateTime<Utc>,
    calendar_id: Option<String>,
    calendar_source: Option<String>,
    #[sqlx(skip)]
    pub(crate) range: Option<RangeCoverage>,
}

#[derive(FromRow)]
pub(crate) struct SnapshotMetadata {
    pub(crate) symbol: String,
    pub(crate) currency: String,
    pub(crate) source: String,
    pub(crate) adjustment_policy: String,
    pub(crate) price_scale: i16,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogEntry {
    symbol: String,
    source: String,
    adjustment_policy: String,
    revision: String,
    first_date: NaiveDate,
    last_date: NaiveDate,
    backtest_source: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_dates: Option<Vec<NaiveDate>>,
}

pub(crate) async fn catalog(
    State(pool): State<PgPool>,
) -> Result<Json<Vec<CatalogEntry>>, ApiError> {
    sqlx::query_as(
        "SELECT instrument.symbol, source.code AS source, series.adjustment_policy,
                encode(revision.content_hash, 'hex') AS revision,
                (coverage.starts_at AT TIME ZONE 'Asia/Kolkata')::date AS first_date,
                ((coverage.ends_at - interval '1 microsecond') AT TIME ZONE 'Asia/Kolkata')::date AS last_date,
                (EXISTS (SELECT 1 FROM instrument_history_assignments a WHERE a.series_id = series.id)
                 AND EXISTS (SELECT 1 FROM historical_series_days d WHERE d.series_id = series.id
                             AND d.starts_at IS NOT NULL)) AS backtest_source,
                (SELECT array_agg(day.session_date ORDER BY day.session_date)
                 FROM snapshot_range_days day
                 WHERE day.snapshot_revision_id = revision.id AND day.starts_at IS NOT NULL) AS session_dates
         FROM snapshot_revisions revision
         JOIN snapshot_series coverage ON coverage.snapshot_revision_id = revision.id
         JOIN candle_series series ON series.id = coverage.series_id
         JOIN instruments instrument ON instrument.id = series.instrument_id
         JOIN venues venue ON venue.id = instrument.venue_id
         JOIN data_sources source ON source.id = series.data_source_id
         WHERE venue.code = 'NSE' AND instrument.asset_class = 'equity'
           AND NOT EXISTS (
               SELECT 1 FROM backtest_input_pins pin WHERE pin.snapshot_revision_id = revision.id
           )
           AND instrument.currency = 'INR' AND series.interval_code = '1m'
           AND series.quantity_scale = 0
           AND (source.code <> $1 OR series.adjustment_policy <> $2)
           AND NOT EXISTS (
               SELECT 1 FROM snapshot_series other
               WHERE other.snapshot_revision_id = revision.id AND other.series_id <> series.id
           )
         ORDER BY instrument.symbol, coverage.ends_at DESC, revision.created_at DESC, revision.id DESC",
    )
    .bind(RECORDED_SOURCE)
    .bind(RECORDED_POLICY)
    .fetch_all(&pool)
    .await
    .map(Json)
    .map_err(database_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotQuery {
    session_date: Option<String>,
}

pub async fn get(
    State(pool): State<PgPool>,
    Path(revision): Path<String>,
    query: Result<Query<SnapshotQuery>, QueryRejection>,
) -> Result<Json<Snapshot>, ApiError> {
    let Query(query) = query.map_err(|error| api_error(error.status(), error.body_text()))?;
    let date = query
        .session_date
        .as_deref()
        .map(parse_session_date)
        .transpose()?;
    read(&pool, &revision, date).await
}

pub(crate) fn parse_session_date(value: &str) -> Result<NaiveDate, ApiError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .filter(|date| value.len() == 10 && date.to_string() == value && date.year() > 0)
        .ok_or_else(|| api_error(StatusCode::BAD_REQUEST, "Use YYYY-MM-DD for sessionDate"))
}

async fn read(
    pool: &PgPool,
    revision: &str,
    date: Option<NaiveDate>,
) -> Result<Json<Snapshot>, ApiError> {
    let mut connection = pool.acquire().await.map_err(database_error)?;
    let (stored, session) = resolve(&mut connection, revision, date).await?;
    let candles = read_candles(
        &mut connection,
        stored.revision_id,
        stored.series_id,
        session.starts_at,
        session.ends_at,
    )
    .await
    .map_err(database_error)?;

    Ok(Json(snapshot(
        stored.metadata,
        revision.to_ascii_lowercase(),
        session,
        candles,
        stored.range,
    )))
}

pub(crate) async fn lookup_revision(
    connection: &mut PgConnection,
    revision: &str,
) -> Result<StoredSnapshot, ApiError> {
    if revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "Provide a 64-digit hexadecimal revision",
        ));
    }
    sqlx::query_as(
        "SELECT revision.id AS revision_id, series.id AS series_id, coverage.starts_at,
                coverage.ends_at, ranges.calendar_id, ranges.calendar_source, instrument.symbol,
                instrument.currency, source.code AS source,
                series.adjustment_policy, series.price_scale
         FROM snapshot_revisions revision
         JOIN snapshot_series coverage ON coverage.snapshot_revision_id = revision.id
         JOIN candle_series series ON series.id = coverage.series_id
         JOIN instruments instrument ON instrument.id = series.instrument_id
         JOIN venues venue ON venue.id = instrument.venue_id
         JOIN data_sources source ON source.id = series.data_source_id
         LEFT JOIN snapshot_ranges ranges ON ranges.snapshot_revision_id = revision.id
                                         AND ranges.series_id = coverage.series_id
         WHERE revision.content_hash = decode($1, 'hex') AND venue.code = 'NSE'
           AND instrument.asset_class = 'equity' AND series.interval_code = '1m'
           AND series.quantity_scale = 0
           AND NOT EXISTS (
               SELECT 1 FROM snapshot_series other
               WHERE other.snapshot_revision_id = revision.id AND other.series_id <> series.id
           )",
    )
    .bind(revision)
    .fetch_optional(&mut *connection)
    .await
    .map_err(database_error)?
    .ok_or_else(not_found)
}

pub(crate) async fn resolve(
    connection: &mut PgConnection,
    revision: &str,
    date: Option<NaiveDate>,
) -> Result<(StoredSnapshot, Session), ApiError> {
    let mut stored = lookup_revision(connection, revision).await?;

    // A regular NSE session opens and closes on the same calendar date in UTC and IST.
    let session = if let Some(calendar_id) = stored.calendar_id.take() {
        let date = date.ok_or_else(|| {
            api_error(
                StatusCode::BAD_REQUEST,
                "Choose a sessionDate for this range revision",
            )
        })?;
        let days: Vec<RangeDay> = sqlx::query_as(
            "SELECT session_date, starts_at, ends_at, breaks FROM snapshot_range_days
             WHERE snapshot_revision_id = $1 ORDER BY session_date",
        )
        .bind(stored.revision_id)
        .fetch_all(connection)
        .await
        .map_err(database_error)?;
        let day = days
            .iter()
            .find(|day| day.session_date == date)
            .ok_or_else(not_found)?;
        let Some(session) = day.session() else {
            return Err(api_error(
                StatusCode::NOT_FOUND,
                format!(
                    "The pinned calendar marks {date} as closed. Choose an open session in this revision"
                ),
            ));
        };
        stored.range = Some(RangeCoverage {
            calendar_id,
            calendar_source: stored.calendar_source.take(),
            days,
        });
        session
    } else if stored.metadata.source == RECORDED_SOURCE
        && stored.metadata.adjustment_policy == RECORDED_POLICY
    {
        Session::recorded_window(stored.starts_at, stored.ends_at)
            .filter(|session| date.is_none_or(|date| date == session.date))
            .ok_or_else(not_found)?
    } else {
        let session = Session::regular(date.unwrap_or_else(|| stored.starts_at.date_naive()));
        let covered = if date.is_some() {
            session.date.weekday().number_from_monday() <= 5
                && stored.starts_at <= session.starts_at
                && session.ends_at <= stored.ends_at
        } else {
            // A revision-only link selects the window only when it stores one session.
            stored.starts_at == session.starts_at && stored.ends_at == session.ends_at
        };
        if !covered {
            return Err(not_found());
        }
        session
    };

    Ok((stored, session))
}

/// Resolve a date range without assuming its endpoints are trading days.
pub(crate) async fn backtest_range(
    connection: &mut PgConnection,
    revision: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<(StoredSnapshot, Vec<StoredCandle>, Vec<Session>, String), ApiError> {
    let stored = lookup_revision(connection, revision).await?;
    let local_date = |time: DateTime<Utc>| (time + Duration::minutes(330)).date_naive();
    let first = local_date(stored.starts_at);
    let last = local_date(stored.ends_at - Duration::seconds(1));
    if from < first || to > last {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Snapshot does not cover the requested dates",
        ));
    }
    if let Some(id) = &stored.calendar_id {
        let days: Vec<RangeDay> = sqlx::query_as(
            "SELECT session_date, starts_at, ends_at, breaks FROM snapshot_range_days
             WHERE snapshot_revision_id = $1 AND session_date BETWEEN $2 AND $3 ORDER BY session_date",
        ).bind(stored.revision_id).bind(from).bind(to).fetch_all(&mut *connection)
            .await.map_err(database_error)?;
        let sessions: Vec<_> = days.iter().filter_map(RangeDay::session).collect();
        let candles = match (sessions.first(), sessions.last()) {
            (Some(first), Some(last)) => read_candles(
                connection,
                stored.revision_id,
                stored.series_id,
                first.starts_at,
                last.ends_at,
            )
            .await
            .map_err(database_error)?,
            _ => Vec::new(),
        };
        let calendar = id.clone();
        return Ok((stored, candles, sessions, calendar));
    }
    let start = Session::regular(from).starts_at.max(stored.starts_at);
    let end = Session::regular(to).ends_at.min(stored.ends_at);
    let mut candles = read_candles(connection, stored.revision_id, stored.series_id, start, end)
        .await
        .map_err(database_error)?;
    let (sessions, calendar) = if first == last {
        (
            vec![Session {
                date: first,
                starts_at: stored.starts_at,
                ends_at: stored.ends_at,
                breaks: Vec::new(),
            }],
            "single-snapshot-session-v1".into(),
        )
    } else {
        // Without a pinned calendar, replay only observed regular-hours candles.
        // The archive retains other rows for publication with a declared calendar.
        let mut sessions = BTreeMap::new();
        candles.retain(|candle| {
            let date = local_date(candle.starts_at);
            let session = Session::regular(date);
            let in_session = (session.starts_at..session.ends_at).contains(&candle.starts_at);
            if in_session {
                sessions.entry(date).or_insert(session);
            }
            in_session
        });
        (
            sessions.into_values().collect(),
            "archive-observed-sessions-v1".into(),
        )
    };
    Ok((stored, candles, sessions, calendar))
}

type DailyInput<'a> = (Session, &'a [UploadCandle]);

fn validate_upload(
    upload: &Upload,
) -> Result<(Vec<DailyInput<'_>>, Option<RangeCoverage>), ApiError> {
    if upload.venue != "NSE" || upload.interval != "1m" {
        return Err(invalid(
            "Upload candles for one NSE equity at the 1m interval",
        ));
    }
    if upload.session_kind != "regular" {
        return Err(invalid("Declare a regular NSE session"));
    }
    if !matches!(
        upload.adjustment_policy.as_str(),
        "raw" | "unknown" | "archive-adjustment-unknown"
    ) {
        return Err(invalid("Use raw or unknown adjustment policy"));
    }
    if !valid_label(&upload.source) || !valid_label(&upload.symbol) {
        return Err(invalid(
            "Provide a source and symbol using 1 to 128 bytes without surrounding whitespace or control characters",
        ));
    }
    match (
        &upload.session_date,
        &upload.candles,
        &upload.sessions,
        &upload.calendar,
    ) {
        (Some(date), Some(candles), None, None) => {
            if candles.is_empty() {
                return Err(invalid("Provide at least one candle row"));
            }
            let session = completed_session(Session::regular(upload_date(date)?))?;
            if session.date.weekday().number_from_monday() > 5 {
                return Err(invalid("A regular import requires a weekday session date"));
            }
            validate_row_count(candles.len())?;
            Ok((vec![(session, candles)], None))
        }
        (None, None, Some(days), calendar) => validate_range(days, calendar.as_ref()),
        (Some(_), Some(_), None, Some(_)) => Err(invalid("Use calendar with a sessions array")),
        _ => Err(invalid(
            "Provide sessionDate and candles for one session, or sessions for a range",
        )),
    }
}

fn validate_range<'a>(
    days: &'a [DailyUpload],
    declaration: Option<&CalendarDeclaration>,
) -> Result<(Vec<DailyInput<'a>>, Option<RangeCoverage>), ApiError> {
    let (minimum, limit) = if declaration.is_some() {
        (1, 366)
    } else {
        (2, 5)
    };
    if !(minimum..=limit).contains(&days.len()) {
        return Err(invalid(format!(
            "Provide {minimum} to {limit} daily sessions for this range import"
        )));
    }
    let mut listed = Vec::with_capacity(days.len());
    for day in days {
        let date = upload_date(&day.session_date)?;
        if declaration.is_none() && !is_verified_date(date) {
            return Err(invalid(format!(
                "NSE session {date} is unverified for range imports. Supply a source-backed calendar, or use verified dates from {RANGE_CALENDAR_MONTH}-23 through {RANGE_CALENDAR_MONTH}-30",
            )));
        }
        if listed.last().is_some_and(|(previous, _)| *previous >= date) {
            return Err(invalid(format!(
                "List each session once in ascending order. Check {date}"
            )));
        }
        validate_row_count(day.candles.len())?;
        listed.push((date, day.candles.as_slice()));
    }

    let first = listed.first().expect("validated range length").0;
    let last = listed.last().expect("validated range length").0;
    let schedule = match declaration {
        Some(calendar) => declared_schedule(calendar, first..=last, true)?,
        None => first
            .iter_days()
            .take_while(|date| *date <= last)
            .map(|date| (date, (!is_closed(date)).then(|| Session::regular(date))))
            .collect(),
    };
    let mut included = listed.into_iter().peekable();
    let mut inputs = Vec::with_capacity(days.len());
    let mut coverage = Vec::with_capacity(schedule.len());
    for (date, session) in schedule {
        let has_session = included.peek().is_some_and(|(listed, _)| *listed == date);
        let day = match (session, has_session) {
            (None, false) => RangeDay::closed(date),
            (None, true) => {
                return Err(invalid(format!(
                    "The calendar marks {date} as closed. Omit this date from sessions"
                )));
            }
            (Some(session), true) => {
                let (_, candles) = included.next().expect("session matches the schedule");
                let session = completed_session(session)?;
                let day = RangeDay::open(&session);
                inputs.push((session, candles));
                day
            }
            (Some(_), false) => {
                return Err(invalid(format!(
                    "Declare the open session {date}. Use an empty candles array if the source has no candles for this date"
                )));
            }
        };
        coverage.push(day);
    }
    if inputs.iter().all(|(_, candles)| candles.is_empty()) {
        return Err(invalid("Provide at least one candle row across the range"));
    }

    let (calendar_id, calendar_source) = match declaration {
        Some(calendar) => (
            declared_calendar_id(&calendar.source, &coverage),
            Some(calendar.source.clone()),
        ),
        None => (RANGE_CALENDAR_ID.into(), None),
    };
    Ok((
        inputs,
        Some(RangeCoverage {
            calendar_id,
            calendar_source,
            days: coverage,
        }),
    ))
}

fn declared_schedule(
    calendar: &CalendarDeclaration,
    dates: std::ops::RangeInclusive<NaiveDate>,
    allow_edge_closures: bool,
) -> Result<BTreeMap<NaiveDate, Option<Session>>, ApiError> {
    if calendar.source.is_empty()
        || calendar.source.len() > 512
        || calendar.source.trim() != calendar.source
        || calendar.source.chars().any(char::is_control)
    {
        return Err(invalid(
            "Provide a calendar.source reference using 1 to 512 bytes without surrounding whitespace or control characters",
        ));
    }
    let mut schedule = BTreeMap::new();
    for day in &calendar.days {
        let date = upload_date(&day.session_date)?;
        if !dates.contains(&date) && !(allow_edge_closures && matches!(day.kind, DayKind::Closed)) {
            let (first, last) = (dates.start(), dates.end());
            return Err(invalid(format!(
                "Calendar date {date} falls outside the first and last selected sessions ({first} to {last})",
            )));
        }
        let session = match (day.kind, &day.opens_at, &day.closes_at, &day.windows) {
            (DayKind::Regular, None, None, None) => Some(Session::regular(date)),
            (DayKind::Closed, None, None, None) => None,
            (DayKind::Special, Some(open), Some(close), None) => {
                Some(special_session(date, [(open.as_str(), close.as_str())])?)
            }
            (DayKind::Special, None, None, Some(windows)) => Some(special_session(
                date,
                windows
                    .iter()
                    .map(|window| (window.opens_at.as_str(), window.closes_at.as_str())),
            )?),
            (DayKind::Special, ..) => {
                return Err(invalid(format!(
                    "Declare either opensAt and closesAt or a windows array for special session {date}"
                )));
            }
            _ => {
                return Err(invalid(format!(
                    "Only special sessions can declare trading windows: {date}"
                )));
            }
        };
        if schedule.insert(date, session).is_some() {
            return Err(invalid(format!("Declare calendar date {date} only once")));
        }
    }
    let first = schedule
        .first_key_value()
        .map_or(*dates.start(), |(&date, _)| date.min(*dates.start()));
    let last = schedule
        .last_key_value()
        .map_or(*dates.end(), |(&date, _)| date.max(*dates.end()));
    if let Some(missing) = first
        .iter_days()
        .take_while(|date| *date <= last)
        .find(|date| !schedule.contains_key(date))
    {
        return Err(invalid(format!(
            "Declare calendar date {missing} as regular, closed, or special"
        )));
    }
    Ok(schedule)
}

fn local_midnight(date: NaiveDate) -> DateTime<Utc> {
    date.and_time(NaiveTime::MIN).and_utc() - Duration::minutes(330)
}

fn special_session<'a>(
    date: NaiveDate,
    windows: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Session, ApiError> {
    let parse = |value: &str| {
        NaiveTime::parse_from_str(value, "%H:%M")
            .ok()
            .filter(|time| time.format("%H:%M").to_string() == value)
            .map(|time| date.and_time(time).and_utc() - Duration::minutes(330))
            .ok_or_else(|| invalid(format!("Special session {date} requires HH:MM IST bounds")))
    };
    let mut bounds: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
    let mut breaks = Vec::new();
    for (open, close) in windows {
        let (start, end) = (parse(open)?, parse(close)?);
        if start >= end || bounds.is_some_and(|(_, last_end)| start <= last_end) {
            return Err(invalid(format!(
                "Special session {date} requires ordered, non-overlapping windows separated by a break"
            )));
        }
        let first = if let Some((first, last_end)) = bounds {
            let from = (last_end - first).num_minutes() as i32;
            let to = (start - first).num_minutes() as i32;
            breaks.push(PgRange::from(from..to));
            first
        } else {
            start
        };
        bounds = Some((first, end));
    }
    let (starts_at, ends_at) = bounds.ok_or_else(|| {
        invalid(format!(
            "Special session {date} requires at least one trading window"
        ))
    })?;
    Ok(Session {
        date,
        starts_at,
        ends_at,
        breaks,
    })
}

fn declared_calendar_id(source: &str, days: &[RangeDay]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"trend-buddy/nse-cm-declared-calendar/v1\0");
    hash.update((source.len() as u32).to_be_bytes());
    hash.update(source.as_bytes());
    for day in days {
        hash.update(day.session_date.num_days_from_ce().to_be_bytes());
        if let (Some(start), Some(end)) = (day.starts_at, day.ends_at) {
            hash.update([if day.breaks.is_empty() { 1 } else { 2 }]);
            hash.update(start.timestamp().to_be_bytes());
            hash.update(end.timestamp().to_be_bytes());
            if !day.breaks.is_empty() {
                let session = day.session().expect("open day");
                hash.update((day.breaks.len() as u32).to_be_bytes());
                for window in session.windows() {
                    hash.update(window.start.to_be_bytes());
                    hash.update(window.end.to_be_bytes());
                }
            }
        } else {
            hash.update([0]);
        }
    }
    format!("nse-cm-declared-{:x}", hash.finalize())
}

fn is_verified_date(date: NaiveDate) -> bool {
    date.year() == 2026
        && date.month() == 11
        && (FIRST_VERIFIED_DAY..=LAST_VERIFIED_DAY).contains(&date.day())
}

fn upload_date(value: &str) -> Result<NaiveDate, ApiError> {
    parse_session_date(value).map_err(|(_, Json(error))| invalid(error.error))
}

fn completed_session(session: Session) -> Result<Session, ApiError> {
    if session.ends_at > DateTime::<Utc>::from(SystemTime::now()) {
        return Err(invalid(format!(
            "The declared session {} must have ended",
            session.date
        )));
    }
    Ok(session)
}

fn validate_row_count(count: usize) -> Result<(), ApiError> {
    if count > MAX_UPLOAD_ROWS {
        return Err(invalid(format!(
            "Provide up to {MAX_UPLOAD_ROWS} candle rows per session, including any duplicate rows",
        )));
    }
    Ok(())
}

fn is_closed(date: NaiveDate) -> bool {
    // Only called within the verified calendar window. The 28 November mock was not live.
    matches!(date.day(), 24 | 28 | 29)
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 128
        && label.trim() == label
        && !label.chars().any(char::is_control)
}

fn normalize_candles(
    input: &[UploadCandle],
    session: &Session,
    price_scale: i16,
) -> Result<Vec<StoredCandle>, ApiError> {
    let mut candles = BTreeMap::new();
    let windows: Vec<_> = session.windows().collect();
    for (index, row) in input.iter().enumerate() {
        let row_number = index + 1;
        if row.time % MINUTE != 0 || !windows.iter().any(|window| window.contains(&row.time)) {
            if !session.breaks.is_empty() {
                return Err(invalid(format!(
                    "Candle {row_number} ({}) is outside the declared trading windows",
                    row.time
                )));
            }
            return Err(invalid(format!(
                "Candle {row_number} ({}) requires a UTC epoch minute start in [{}–{} IST)",
                row.time,
                (session.starts_at + Duration::minutes(330)).format("%H:%M"),
                (session.ends_at + Duration::minutes(330)).format("%H:%M"),
            )));
        }
        if !(0..=9_007_199_254_740_991).contains(&row.volume) {
            return Err(invalid(format!(
                "Candle {row_number} requires a nonnegative integer volume up to 9007199254740991"
            )));
        }

        let price = |raw: &RawValue| {
            parse_price(raw, price_scale).ok_or_else(|| invalid(format!(
                "Candle {row_number} requires positive decimal prices representable at {price_scale} decimal places",
            )))
        };
        let candle = StoredCandle {
            starts_at: DateTime::from_timestamp(row.time, 0).expect("time is inside the session"),
            open_price: price(&row.open)?,
            high_price: price(&row.high)?,
            low_price: price(&row.low)?,
            close_price: price(&row.close)?,
            volume: row.volume,
        };
        if candle.low_price > candle.open_price.min(candle.close_price)
            || candle.high_price < candle.open_price.max(candle.close_price)
        {
            return Err(invalid(format!(
                "Candle {row_number} has inconsistent OHLC prices"
            )));
        }

        match candles.entry(row.time) {
            std::collections::btree_map::Entry::Occupied(existing) if existing.get() != &candle => {
                return Err(invalid(format!(
                    "Conflicting candles at timestamp {}",
                    row.time
                )));
            }
            std::collections::btree_map::Entry::Occupied(_) => {}
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(candle);
            }
        }
    }
    Ok(candles.into_values().collect())
}

fn parse_price(raw: &RawValue, scale: i16) -> Option<i64> {
    let lexeme = raw.get();
    if lexeme.starts_with('"') {
        let decoded = serde_json::from_str::<String>(lexeme).ok()?;
        scale_decimal(&decoded, scale)
    } else {
        scale_decimal(lexeme, scale)
    }
}

fn scale_decimal(decimal: &str, scale: i16) -> Option<i64> {
    let (whole, fractional) = decimal.split_once('.').unwrap_or((decimal, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fractional.bytes().all(|byte| byte.is_ascii_digit())
        || decimal.ends_with('.')
    {
        return None;
    }

    let fractional = fractional.trim_end_matches('0');
    let scale = u32::try_from(scale).ok()?;
    let padding = scale.checked_sub(fractional.len().try_into().ok()?)?;
    let fraction = if fractional.is_empty() {
        0
    } else {
        fractional.parse::<i64>().ok()?
    };
    let scaled = whole
        .parse::<i64>()
        .ok()?
        .checked_mul(10_i64.checked_pow(scale)?)?;
    let price = scaled.checked_add(fraction.checked_mul(10_i64.checked_pow(padding)?)?)?;
    (price > 0).then_some(price)
}

fn content_hash(
    metadata: &SnapshotMetadata,
    session: &Session,
    candles: &[StoredCandle],
) -> Output<Sha256> {
    // A domain prefix and length-prefixed metadata prevent ambiguity between fields and formats.
    let mut hash = Sha256::new();
    hash.update(b"trend-buddy/regular-session-snapshot/v1\0");
    for field in [
        "NSE",
        metadata.symbol.as_str(),
        "1m",
        metadata.currency.as_str(),
        metadata.source.as_str(),
        metadata.adjustment_policy.as_str(),
        "regular",
    ] {
        hash.update((field.len() as u32).to_be_bytes());
        hash.update(field.as_bytes());
    }
    hash.update(metadata.price_scale.to_be_bytes());
    hash.update(0_i16.to_be_bytes()); // Quantity scale
    hash.update(session.starts_at.timestamp().to_be_bytes());
    hash.update(session.ends_at.timestamp().to_be_bytes());
    for candle in candles {
        for field in [
            candle.starts_at.timestamp(),
            candle.open_price,
            candle.high_price,
            candle.low_price,
            candle.close_price,
            candle.volume,
        ] {
            hash.update(field.to_be_bytes());
        }
    }
    hash.finalize()
}

fn snapshot(
    metadata: SnapshotMetadata,
    revision: String,
    session: Session,
    rows: Vec<StoredCandle>,
    range: Option<RangeCoverage>,
) -> Snapshot {
    let factor = 10_f64.powi(metadata.price_scale.into());
    let mut gaps = Vec::new();
    let mut rows_iter = rows.iter().peekable();
    let mut expected_count = 0;
    for window in session.windows() {
        expected_count += ((window.end - window.start) / MINUTE) as usize;
        let mut next = window.start;
        while let Some(row) = rows_iter.next_if(|row| row.starts_at.timestamp() < window.end) {
            let time = row.starts_at.timestamp();
            if next < time {
                gaps.push(Gap {
                    first: next,
                    last: time - MINUTE,
                    count: (time - next) / MINUTE,
                });
            }
            next = time + MINUTE;
        }
        if next < window.end {
            gaps.push(Gap {
                first: next,
                last: window.end - MINUTE,
                count: (window.end - next) / MINUTE,
            });
        }
    }
    let candles = rows
        .into_iter()
        .map(|row| Candle {
            time: row.starts_at.timestamp(),
            open: row.open_price as f64 / factor,
            high: row.high_price as f64 / factor,
            low: row.low_price as f64 / factor,
            close: row.close_price as f64 / factor,
            volume: row.volume,
        })
        .collect::<Vec<_>>();

    Snapshot {
        symbol: metadata.symbol,
        venue: "NSE",
        currency: metadata.currency,
        interval: "1m",
        source: metadata.source,
        revision,
        adjustment_policy: metadata.adjustment_policy,
        session_date: session.date.to_string(),
        range,
        trading_windows: if session.breaks.is_empty() {
            Vec::new()
        } else {
            session.windows().collect()
        },
        expected_count,
        observed_count: candles.len(),
        gaps,
        candles,
    }
}

fn invalid(message: impl Into<String>) -> ApiError {
    api_error(StatusCode::UNPROCESSABLE_ENTITY, message)
}

fn not_found() -> ApiError {
    api_error(
        StatusCode::NOT_FOUND,
        "The snapshot revision is unavailable",
    )
}

pub(crate) fn api_error(status: StatusCode, error: impl Into<String>) -> ApiError {
    (
        status,
        Json(ErrorBody {
            error: error.into(),
            missing_history: None,
        }),
    )
}

pub(crate) fn database_error(error: sqlx::Error) -> ApiError {
    if error
        .as_database_error()
        .and_then(|error| error.code())
        .is_some_and(|code| code == "40001" || code == "40P01")
    {
        return api_error(
            StatusCode::CONFLICT,
            "Market data changed concurrently. Retry the request.",
        );
    }
    eprintln!("Snapshot storage failed: {error}");
    match error {
        sqlx::Error::PoolClosed
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::WorkerCrashed => api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Market data database is unavailable",
        ),
        _ => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not access the snapshot",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    const SNAPSHOTS: &str = "/api/market-data/snapshots";

    async fn request(
        router: &axum::Router,
        method: Method,
        path: &str,
        body: Body,
    ) -> anyhow::Result<(StatusCode, Value)> {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("Host", "127.0.0.1:8080")
                    .header("Content-Type", "application/json")
                    .body(body)?,
            )
            .await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 256 * 1024).await?;
        Ok((status, serde_json::from_slice(&body)?))
    }

    async fn upload(router: &axum::Router, body: &Value) -> anyhow::Result<(StatusCode, Value)> {
        request(
            router,
            Method::POST,
            SNAPSHOTS,
            Body::from(body.to_string()),
        )
        .await
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn overlapping_imports_update_series_without_rewriting_revisions(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let mut file = json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m",
            "source": "Trader archive", "adjustmentPolicy": "raw",
            "sessionDate": "2025-12-31", "sessionKind": "regular",
            "instrument": {"tickSize": "0.05", "lotSize": 1},
            "candles": [
                {"time": 1767152700, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 10},
                {"time": 1767152760, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 20}
            ]
        });
        let original = file.clone();
        let (status, first) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{first}");
        file["candles"].as_array_mut().unwrap().pop();
        file["candles"][0]["volume"] = json!(30);
        let (status, correction) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{correction}");
        assert_eq!(upload(&router, &original).await?.0, StatusCode::OK);

        file["source"] = json!(RECORDED_SOURCE);
        assert_eq!(upload(&router, &file).await?.0, StatusCode::CREATED);
        let mut aborted = pool.begin().await?;
        sqlx::query(
            "INSERT INTO historical_candles
             SELECT h.snapshot_revision_id, h.series_id, h.starts_at + interval '2 minutes',
                    h.open_price, h.high_price, h.low_price, h.close_price, 99
             FROM historical_candles h
             JOIN snapshot_revisions r ON r.id = h.snapshot_revision_id
             WHERE r.content_hash = decode($1, 'hex') ORDER BY h.starts_at LIMIT 1",
        )
        .bind(first["revision"].as_str().unwrap())
        .execute(&mut *aborted)
        .await?;
        aborted.rollback().await?;
        let indexed: Vec<(String, i64)> = sqlx::query_as(
            "SELECT d.code, c.volume FROM historical_series_candles c
             JOIN candle_series s ON s.id = c.series_id
             JOIN data_sources d ON d.id = s.data_source_id
             WHERE d.code IN ('recorded-demo', 'Trader archive')
             ORDER BY d.code COLLATE \"C\", c.starts_at",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            indexed,
            vec![
                ("Trader archive".into(), 30),
                ("Trader archive".into(), 20),
                (RECORDED_SOURCE.into(), 30),
            ]
        );
        let (_, saved) = request(
            &router,
            Method::GET,
            &format!("{SNAPSHOTS}/{}", first["revision"].as_str().unwrap()),
            Body::empty(),
        )
        .await?;
        assert_eq!(saved["candles"][0]["volume"], 10);
        assert_eq!(saved["candles"][1]["volume"], 20);
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn archive_publication_preserves_reopening_and_audits_exclusions(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let day = "2021-02-24";
        let epoch = |time: &str| {
            DateTime::parse_from_rfc3339(&format!("{day}T{time}:00+05:30"))
                .unwrap()
                .timestamp()
        };
        let (open, halt, preopen, reopen, close) = (
            epoch("09:15"),
            epoch("11:40"),
            epoch("15:30"),
            epoch("15:45"),
            epoch("17:00"),
        );
        let mut file = json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m", "source": "Test archive",
            "adjustmentPolicy": "raw", "sessionKind": "regular", "sessionDate": day,
            "instrument": {"tickSize": "0.05", "lotSize": 1},
            "candles": [{"time": open, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 10}]
        });
        let (status, original) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{original}");
        let archive = original["revision"].as_str().unwrap();
        let stored = lookup_revision(&mut *pool.acquire().await?, archive)
            .await
            .map_err(|(_, Json(error))| anyhow::anyhow!(error.error))?;
        sqlx::query("UPDATE snapshot_series SET ends_at = to_timestamp($2::bigint) WHERE snapshot_revision_id = $1")
            .bind(stored.revision_id).bind(close).execute(&pool).await?;
        for time in [preopen, reopen] {
            sqlx::query(
                "INSERT INTO historical_candles
                 SELECT snapshot_revision_id, series_id, to_timestamp($2::bigint),
                        open_price, high_price, low_price, close_price, volume
                 FROM historical_candles
                 WHERE snapshot_revision_id = $1 AND starts_at = to_timestamp($3::bigint)",
            )
            .bind(stored.revision_id)
            .bind(time)
            .bind(open)
            .execute(&pool)
            .await?;
        }
        file["candles"][0]["volume"] = json!(30);
        assert_eq!(upload(&router, &file).await?.0, StatusCode::CREATED);

        let path = format!("{SNAPSHOTS}/{archive}/publish-calendar");
        let mut input = json!({
            "calendar": {
                "source": "NSE annual report 2021 and SEBI report on the 24 February halt",
                "days": [{"sessionDate": day, "kind": "special", "windows": [
                    {"opensAt": "09:15", "closesAt": "11:40"},
                    {"opensAt": "15:45", "closesAt": "17:00"}
                ]}]
            }
        });
        let body = |value: &Value| Body::from(value.to_string());
        let (status, invalid) = request(&router, Method::POST, &path, body(&input)).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("explicitly document")
        );
        input["exclusions"] = json!([{"time": reopen, "reason": "Cannot exclude executable data"}]);
        let (status, _) = request(&router, Method::POST, &path, body(&input)).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        input["exclusions"] = json!([{"time": preopen, "reason": "Reopening pre-open"}]);
        let (status, published) = request(&router, Method::POST, &path, body(&input)).await?;
        assert_eq!(status, StatusCode::CREATED, "{published}");
        let revision = published["revision"].as_str().unwrap();
        assert_ne!(revision, archive);
        assert_eq!(published["expectedCount"], 220);
        assert_eq!(published["observedCount"], 2);
        assert_eq!(
            published["tradingWindows"],
            json!([{"start": open, "end": halt}, {"start": reopen, "end": close}])
        );
        assert_eq!(published["gaps"][0]["last"], halt - 60);
        assert_eq!(published["gaps"][1]["first"], reopen + 60);
        let (status, retry) = request(&router, Method::POST, &path, body(&input)).await?;
        assert_eq!(status, StatusCode::OK, "{retry}");
        assert_eq!(retry["revision"], revision);

        let audit: Value = sqlx::query_scalar(
            "SELECT exclusions FROM snapshot_archive_publications WHERE archive_revision_id = $1",
        )
        .bind(stored.revision_id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(audit[preopen.to_string()], "Reopening pre-open");
        let original_count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM historical_candles WHERE snapshot_revision_id = $1",
        )
        .bind(stored.revision_id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(original_count, 3);

        for rebuild in [false, true] {
            if rebuild {
                let mut tx = pool.begin().await?;
                sqlx::raw_sql(
                    "DROP TRIGGER historical_import_inserted ON historical_candles;
                     DROP TRIGGER historical_calendar_inserted ON snapshot_range_days;
                     DROP FUNCTION index_historical_import(), index_historical_calendar();
                     DROP TABLE instrument_history_assignments;
                     DROP INDEX candle_series_instrument_series_key;
                     DROP TABLE backtest_input_pins;
                     DROP TABLE historical_series_candles, historical_series_days;",
                )
                .execute(&mut *tx)
                .await?;
                sqlx::raw_sql(include_str!(
                    "../migrations/0021_historical_time_series.sql"
                ))
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
            }
            let volume: i64 = sqlx::query_scalar(
                "SELECT volume FROM historical_series_candles
                 WHERE series_id = $1 AND starts_at = to_timestamp($2::bigint)",
            )
            .bind(stored.series_id)
            .bind(open)
            .fetch_one(&pool)
            .await?;
            assert_eq!(
                volume, 30,
                "calendar publication must not undo an observation correction"
            );
            let indexed: RangeDay = sqlx::query_as(
                "SELECT session_date, starts_at, ends_at, breaks FROM historical_series_days
                 WHERE series_id = $1 AND session_date = $2",
            )
            .bind(stored.series_id)
            .bind(day.parse::<NaiveDate>()?)
            .fetch_one(&pool)
            .await?;
            assert_eq!(
                indexed.session().unwrap().windows().collect::<Vec<_>>(),
                [open..halt, reopen..close]
            );
        }

        let mut connection = pool.acquire().await?;
        let (_, candles, sessions, _) =
            backtest_range(&mut connection, revision, day.parse()?, day.parse()?)
                .await
                .map_err(|(_, Json(error))| anyhow::anyhow!(error.error))?;
        assert_eq!(
            sessions[0].windows().collect::<Vec<_>>(),
            [open..halt, reopen..close]
        );
        assert_eq!(
            candles
                .iter()
                .map(|row| row.starts_at.timestamp())
                .collect::<Vec<_>>(),
            [open, reopen]
        );
        let launch = json!({
            "strategy": "infosys-sma-cross-v1", "version": 1,
            "parameters": {"fastPeriod": 2, "slowPeriod": 5},
            "stocks": [{"symbol": "INFY", "revision": revision}],
            "from": day, "to": day, "startingCashPaise": 10000000,
            "costs": {"chargePaise": 0, "slippagePaise": 0}
        });
        let (status, launched) =
            request(&router, Method::POST, "/api/backtests", body(&launch)).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{launched}");
        assert!(
            launched["error"]
                .as_str()
                .unwrap()
                .contains("Omit candle revisions")
        );
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn first_upload_opens_a_snapshot_and_registers_its_symbol(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool, crate::auth::Auth::Local);
        let mut file = json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m",
            "source": "Trader archive", "adjustmentPolicy": "raw",
            "sessionDate": "2025-12-31", "sessionKind": "regular",
            "candles": [{"time": 1767152700, "open": "100.05", "high": 101,
                         "low": 99, "close": 100, "volume": 10}]
        });
        let legacy = file.clone();
        file["instrument"] = json!({"tickSize": "0.05", "lotSize": 1});

        for (field, value) in [
            ("tickSize", json!("0.0000001")),
            ("tickSize", json!("0")),
            ("lotSize", json!(0)),
        ] {
            let mut bad_metadata = file.clone();
            bad_metadata["instrument"][field] = value;
            let (status, rejected) = upload(&router, &bad_metadata).await?;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(rejected["error"].as_str().unwrap().contains(field));
        }

        let mut bad_candle = file.clone();
        bad_candle["candles"][0]["volume"] = json!(-1);
        let (status, rejected) = upload(&router, &bad_candle).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(rejected["error"].as_str().unwrap().contains("Candle 1"));
        let (status, missing) = upload(&router, &legacy).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            missing["error"]
                .as_str()
                .unwrap()
                .contains("instrument.tickSize")
        );

        let (first, retry) = tokio::join!(upload(&router, &file), upload(&router, &file));
        let (status, published) = first?;
        let (retry_status, reused) = retry?;
        assert!(
            (status == StatusCode::CREATED && retry_status == StatusCode::OK)
                || (status == StatusCode::OK && retry_status == StatusCode::CREATED),
            "Expected creation and reuse, got {status} {published} and {retry_status} {reused}"
        );
        assert_eq!(published["revision"], reused["revision"]);
        let revision = published["revision"].as_str().unwrap();
        let (status, opened) = request(
            &router,
            Method::GET,
            &format!("{SNAPSHOTS}/{revision}"),
            Body::empty(),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(opened["symbol"], "INFY");
        assert_eq!(opened["currency"], "INR");
        assert_eq!(opened["source"], "Trader archive");
        assert_eq!(opened["adjustmentPolicy"], "raw");
        assert_eq!(opened["sessionDate"], "2025-12-31");
        assert_eq!(opened["expectedCount"], 375);
        assert_eq!(opened["observedCount"], 1);
        assert_eq!(
            opened["gaps"],
            json!([
                {"first": 1767152760, "last": 1767175140, "count": 374}
            ])
        );

        let (status, reused) = upload(&router, &legacy).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reused["revision"], revision);
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn range_revision_opens_each_declared_day_independently(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let mut file = json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m",
            "source": "Test archive", "adjustmentPolicy": "raw", "sessionKind": "regular",
            "instrument": {"tickSize": "0.05", "lotSize": 1},
            "sessions": [
                {"sessionDate":"2026-11-26","candles":[
                    {"time":1795664700,"open":100,"high":100,"low":100,"close":100,"volume":10}
                ]},
                {"sessionDate":"2026-11-27","candles":[]},
                {"sessionDate":"2026-11-30","candles":[
                    {"time":1796010300,"open":101,"high":101,"low":101,"close":101,"volume":11}
                ]}
            ]
        });

        let mut incomplete = file.clone();
        incomplete["sessions"].as_array_mut().unwrap().remove(1);
        let (status, rejected) = upload(&router, &incomplete).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("Declare the open session 2026-11-27")
        );
        let (_, catalog) = request(&router, Method::GET, SNAPSHOTS, Body::empty()).await?;
        assert_eq!(catalog, json!([]));

        let (first, retry) = tokio::join!(upload(&router, &file), upload(&router, &file));
        let (status, published) = first?;
        let (retry_status, reused) = retry?;
        assert!(
            (status == StatusCode::CREATED && retry_status == StatusCode::OK)
                || (status == StatusCode::OK && retry_status == StatusCode::CREATED),
            "Expected creation and reuse, got {status} {published} and {retry_status} {reused}"
        );
        assert_eq!(published["revision"], reused["revision"]);
        assert_eq!(published["sessionDate"], "2026-11-26");
        assert_eq!(published["observedCount"], 1);
        let revision = published["revision"].as_str().unwrap();
        assert_eq!(
            revision,
            "438acb89ffdca80b0fe9483199f773113cbca2bffe719ed833d045833c1e8c23"
        );
        let read = |date: &str| format!("{SNAPSHOTS}/{revision}?sessionDate={date}");

        let (status, empty) =
            request(&router, Method::GET, &read("2026-11-27"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["revision"], revision);
        assert_eq!(empty["expectedCount"], 375);
        assert_eq!(empty["observedCount"], 0);
        assert_eq!(
            empty["gaps"],
            json!([{"first":1795751100,"last":1795773540,"count":375}])
        );
        assert_eq!(empty["range"]["calendarId"], "nse-cm-2026-11-23-to-30-v1");
        assert_eq!(
            empty["range"]["days"][2],
            json!({"sessionDate":"2026-11-28","startsAt":null,"endsAt":null})
        );
        assert_eq!(
            empty["range"]["days"][4],
            json!({
                "sessionDate":"2026-11-30","startsAt":"2026-11-30T03:45:00Z","endsAt":"2026-11-30T10:00:00Z"
            })
        );

        let (status, closed) =
            request(&router, Method::GET, &read("2026-11-28"), Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(closed["error"].as_str().unwrap().contains("closed"));
        let (status, _) = request(&router, Method::GET, &read("2026-11-25"), Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (_, catalog) = request(&router, Method::GET, SNAPSHOTS, Body::empty()).await?;
        assert_eq!(
            catalog[0]["sessionDates"],
            json!(["2026-11-26", "2026-11-27", "2026-11-30"])
        );

        file["sessions"][2]["candles"][0]["volume"] = json!(12);
        let (status, correction) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED);
        assert_ne!(correction["revision"], revision);
        let (status, original) =
            request(&router, Method::GET, &read("2026-11-30"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(original["observedCount"], 1);
        assert_eq!(original["candles"][0]["volume"], 11);

        let days: Vec<(NaiveDate, bool, i64)> = sqlx::query_as(
            "SELECT d.session_date, d.starts_at IS NOT NULL, count(c.starts_at)
             FROM historical_series_days d JOIN candle_series s ON s.id = d.series_id
             JOIN data_sources source ON source.id = s.data_source_id
             LEFT JOIN historical_series_candles c ON c.series_id = d.series_id
                 AND c.starts_at >= d.starts_at AND c.starts_at < d.ends_at
             WHERE source.code = 'Test archive'
             GROUP BY d.session_date, d.starts_at ORDER BY d.session_date",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            days,
            [
                ("2026-11-26".parse()?, true, 1),
                ("2026-11-27".parse()?, true, 0),
                ("2026-11-28".parse()?, false, 0),
                ("2026-11-29".parse()?, false, 0),
                ("2026-11-30".parse()?, true, 1),
            ]
        );

        Ok(())
    }

    fn calendar_range_upload() -> Value {
        json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m",
            "source": "Test archive", "adjustmentPolicy": "raw", "sessionKind": "regular",
            "instrument": {"tickSize": "0.05", "lotSize": 1},
            "calendar": {
                "source": "Test exchange calendar",
                "days": [
                    {"sessionDate": "2025-12-24", "kind": "regular"},
                    {"sessionDate": "2025-12-25", "kind": "closed"},
                    {"sessionDate": "2025-12-26", "kind": "regular"}
                ]
            },
            "sessions": [
                {"sessionDate": "2025-12-24", "candles": [
                    {"time": 1766547900, "open": 100, "high": 100, "low": 100,
                     "close": 100, "volume": 10}
                ]},
                {"sessionDate": "2025-12-26", "candles": []}
            ]
        })
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn range_revision_reopens_with_the_pinned_declared_calendar(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool, crate::auth::Auth::Local);
        let mut file = calendar_range_upload();
        let (status, published) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{published}");
        let revision = published["revision"].as_str().unwrap();
        let (_, catalog) = request(&router, Method::GET, SNAPSHOTS, Body::empty()).await?;
        assert_eq!(catalog[0]["revision"], revision);
        assert_eq!(
            catalog[0]["sessionDates"],
            json!(["2025-12-24", "2025-12-26"])
        );

        let read = |date| format!("{SNAPSHOTS}/{revision}?sessionDate={date}");
        let (status, opened) =
            request(&router, Method::GET, &read("2025-12-26"), Body::empty()).await?;
        assert_eq!(status, StatusCode::OK, "{opened}");
        assert_eq!(opened["range"]["calendarSource"], "Test exchange calendar");
        assert_eq!(opened["range"], published["range"]);
        assert_eq!(opened["observedCount"], 0);
        assert_eq!(
            opened["range"]["days"][1],
            json!({
                "sessionDate": "2025-12-25", "startsAt": null, "endsAt": null
            })
        );
        let (status, _) = request(&router, Method::GET, &read("2025-12-25"), Body::empty()).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);

        file["calendar"]["days"].as_array_mut().unwrap().reverse();
        let (status, retry) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::OK, "{retry}");
        assert_eq!(retry["revision"], revision);

        let mut updated_schedule = file.clone();
        updated_schedule["calendar"]["days"][1]["kind"] = json!("regular");
        updated_schedule["sessions"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!({"sessionDate": "2025-12-25", "candles": []}));
        let (status, corrected) = upload(&router, &updated_schedule).await?;
        assert_eq!(status, StatusCode::CREATED, "{corrected}");
        assert_ne!(
            corrected["range"]["calendarId"],
            opened["range"]["calendarId"]
        );

        file["calendar"]["source"] = json!("Reissued test exchange calendar");
        let (status, corrected) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{corrected}");
        assert_ne!(corrected["revision"], revision);
        assert_ne!(
            corrected["range"]["calendarId"],
            opened["range"]["calendarId"]
        );
        let (_, original) =
            request(&router, Method::GET, &read("2025-12-24"), Body::empty()).await?;
        assert_eq!(original["range"], opened["range"]);
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn range_ending_on_special_session_reads_evening_candles(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let mut file = calendar_range_upload();
        let day = "2022-10-24";
        let previous = "2022-10-23";
        // Muhurat normal market ran from 18:15 to 19:15 IST.
        let start = DateTime::parse_from_rfc3339("2022-10-24T18:15:00+05:30")?.timestamp();
        let row = |time| {
            json!({
                "time": time, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 10
            })
        };
        file["calendar"] = json!({
            "source": "https://archives.nseindia.com/content/circulars/CMTR54023.pdf",
            "days": [
                {"sessionDate": "2022-10-21", "kind": "regular"},
                {"sessionDate": "2022-10-22", "kind": "closed"},
                {"sessionDate": previous, "kind": "closed"},
                {"sessionDate": day, "kind": "special", "opensAt": "18:15", "closesAt": "19:15"}
            ]
        });
        file["sessions"] = json!([
            {"sessionDate": "2022-10-21", "candles": []},
            {"sessionDate": day, "candles": [row(start), row(start + 59 * 60)]}
        ]);

        let mut at_close = file.clone();
        at_close["sessions"][1]["candles"][1] = row(start + 60 * 60);
        let (status, rejected) = upload(&router, &at_close).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("18:15–19:15 IST")
        );

        let (status, published) = upload(&router, &file).await?;
        assert_eq!(status, StatusCode::CREATED, "{published}");
        let revision = published["revision"].as_str().unwrap();
        let path = format!("{SNAPSHOTS}/{revision}?sessionDate={day}");
        let (status, opened) = request(&router, Method::GET, &path, Body::empty()).await?;
        assert_eq!(status, StatusCode::OK, "{opened}");
        assert_eq!(opened["expectedCount"], 60);
        assert_eq!(opened["observedCount"], 2);

        let mut connection = pool.acquire().await?;
        let (_, candles, sessions, _) =
            backtest_range(&mut connection, revision, previous.parse()?, day.parse()?)
                .await
                .map_err(|(status, body)| anyhow::anyhow!("{status}: {}", body.error))?;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].starts_at.timestamp(), start);
        assert_eq!(sessions[0].ends_at.timestamp(), start + 60 * 60);
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[1].starts_at.timestamp(), start + 59 * 60);
        Ok(())
    }

    #[tokio::test]
    async fn range_upload_rejects_inconsistent_declared_calendars() -> anyhow::Result<()> {
        let pool = PgPoolOptions::new().connect_lazy("postgres://unused@localhost/unused")?;
        pool.close().await;
        let router = crate::app(pool, crate::auth::Auth::Local);
        let file = calendar_range_upload();

        let mut missing = file.clone();
        missing["calendar"]["days"]
            .as_array_mut()
            .unwrap()
            .remove(1);
        let mut duplicate = file.clone();
        duplicate["calendar"]["days"][1] = file["calendar"]["days"][0].clone();
        let mut outside = file.clone();
        outside["calendar"]["days"]
            .as_array_mut()
            .unwrap()
            .push(json!({"sessionDate": "2025-12-27", "kind": "regular"}));
        let mut missing_source = file.clone();
        missing_source["calendar"]["source"] = json!(" ");
        let mut unsupported = file.clone();
        unsupported["calendar"]["days"][1]["kind"] = json!("special");
        let mut malformed = file.clone();
        malformed["calendar"]["days"][1]["sessionDate"] = json!("2025-12-32");
        let mut closed = file.clone();
        closed["sessions"][0]["sessionDate"] = json!("2025-12-25");
        closed["calendar"]["days"].as_array_mut().unwrap().remove(0);
        let mut missing_session = file.clone();
        missing_session["calendar"]["days"][1]["kind"] = json!("regular");

        for (body, message) in [
            (missing, "2025-12-25"),
            (duplicate, "once"),
            (outside, "first and last"),
            (missing_source, "calendar.source"),
            (unsupported, "special"),
            (malformed, "YYYY-MM-DD"),
            (closed, "closed"),
            (missing_session, "Declare the open session 2025-12-25"),
        ] {
            let (status, rejected) = upload(&router, &body).await?;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
            assert!(
                rejected["error"].as_str().unwrap().contains(message),
                "{rejected}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn range_upload_reports_closed_and_unverified_dates_before_database_access()
    -> anyhow::Result<()> {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")
            .unwrap();
        pool.close().await;
        for (date, reason) in [("2026-11-24", "closed"), ("2026-11-08", "unverified")] {
            let upload = serde_json::from_str::<Upload>(
                &json!({
                    "symbol": "INFY", "venue": "NSE", "interval": "1m",
                    "source": "test", "adjustmentPolicy": "raw", "sessionKind": "regular",
                    "sessions": [
                        {"sessionDate": date, "candles": []},
                        {"sessionDate": "2026-11-25", "candles": []}
                    ]
                })
                .to_string(),
            )?;
            let Err((status, Json(body))) = publish(
                State(pool.clone()),
                Query(ImportOptions::default()),
                Ok(Json(upload)),
            )
            .await
            else {
                panic!("the date {date} should be rejected");
            };
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(body.error.contains(date), "{}", body.error);
            assert!(body.error.contains(reason), "{}", body.error);
        }
        Ok(())
    }

    #[tokio::test]
    async fn adjusted_upload_is_rejected_before_database_access() {
        let upload = serde_json::from_str(
            r#"{
                "symbol":"INFY","venue":"NSE","interval":"1m",
                "source":"test","adjustmentPolicy":"split-adjusted",
                "sessionDate":"2025-12-31","sessionKind":"regular",
                "candles":[{"time":1767152700,"open":"100.01","high":101,
                    "low":99,"close":"100","volume":10}]
            }"#,
        )
        .unwrap();
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://unused@localhost/unused")
            .unwrap();
        pool.close().await;

        let result = publish(
            State(pool),
            Query(ImportOptions::default()),
            Ok(Json(upload)),
        )
        .await;
        assert!(matches!(result, Err((StatusCode::UNPROCESSABLE_ENTITY, _))));
    }
}
