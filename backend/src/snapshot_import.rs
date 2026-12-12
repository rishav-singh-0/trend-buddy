use std::collections::BTreeMap;
use std::time::SystemTime;

use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256, digest::Output};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, QueryBuilder, Transaction};

use crate::market_data::{self, StoredCandle};

const MINUTE: i64 = 60;
const REGULAR_MINUTES: usize = 375;
const MAX_UPLOAD_ROWS: usize = REGULAR_MINUTES * 2;
// See the exchange source links in backend/README.md.
const RANGE_CALENDAR_ID: &str = "nse-cm-2026-11-23-to-30-v1";
const RANGE_CALENDAR_MONTH: &str = "2026-11";
const FIRST_VERIFIED_DAY: u32 = 23;
const LAST_VERIFIED_DAY: u32 = 30;
const DEFAULT_PRICE_SCALE: i16 = 6;
pub(crate) const RECORDED_SOURCE: &str = "recorded-demo";
pub(crate) const RECORDED_POLICY: &str = "synthetic";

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
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DayKind {
    Regular,
    Closed,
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
}

impl Session {
    pub(crate) fn regular(date: NaiveDate) -> Self {
        let offset = FixedOffset::east_opt(5 * 3_600 + 30 * 60).expect("valid IST offset");
        let starts_at = date
            .and_hms_opt(9, 15, 0)
            .expect("valid session opening time")
            .and_local_timezone(offset)
            .single()
            .expect("IST is a fixed offset")
            .to_utc();

        Self {
            date,
            starts_at,
            ends_at: starts_at + Duration::minutes(REGULAR_MINUTES as i64),
        }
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
            })
    }
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RangeDay {
    pub(crate) session_date: NaiveDate,
    pub(crate) starts_at: Option<DateTime<Utc>>,
    pub(crate) ends_at: Option<DateTime<Utc>>,
}

impl RangeDay {
    fn closed(date: NaiveDate) -> Self {
        Self {
            session_date: date,
            starts_at: None,
            ends_at: None,
        }
    }

    fn regular(session: &Session) -> Self {
        Self {
            session_date: session.date,
            starts_at: Some(session.starts_at),
            ends_at: Some(session.ends_at),
        }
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
    error: String,
}

pub(crate) type ApiError = (StatusCode, Json<ErrorBody>);

pub async fn publish(
    State(pool): State<PgPool>,
    payload: Result<Json<Upload>, JsonRejection>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let Json(upload) = payload.map_err(|error| api_error(error.status(), error.body_text()))?;
    let (inputs, range) = validate_upload(&upload)?;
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
    publish_revision(transaction, series.id, metadata, session_candles, range).await
}

pub(crate) async fn publish_recorded_capture(
    pool: &PgPool,
    series_id: i64,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let session = Session::recorded_window(starts_at, ends_at).ok_or_else(|| {
        invalid("The recording must cover minutes within one regular NSE session")
    })?;
    let mut transaction = pool.begin().await.map_err(database_error)?;
    let metadata = sqlx::query_as(
        "SELECT instrument.symbol, instrument.currency, source.code AS source,
                series.adjustment_policy, series.price_scale
         FROM candle_series series
         JOIN data_sources source ON source.id = series.data_source_id
         JOIN instruments instrument ON instrument.id = series.instrument_id
         JOIN venues venue ON venue.id = instrument.venue_id
         WHERE series.id = $1 AND source.code = $2 AND series.adjustment_policy = $3
           AND venue.code = 'NSE' AND instrument.asset_class = 'equity'
           AND series.interval_code = '1m' AND series.quantity_scale = 0",
    )
    .bind(series_id)
    .bind(RECORDED_SOURCE)
    .bind(RECORDED_POLICY)
    .fetch_one(&mut *transaction)
    .await
    .map_err(database_error)?;
    let candles: Vec<StoredCandle> = sqlx::query_as(
        "SELECT starts_at, open_price, high_price, low_price, close_price, volume
         FROM live_candles
         WHERE series_id = $1 AND starts_at >= $2 AND starts_at < $3 AND is_closed
           AND received_at >= starts_at + interval '1 minute'
         ORDER BY starts_at
         LIMIT $4",
    )
    .bind(series_id)
    .bind(starts_at)
    .bind(ends_at)
    .bind((ends_at - starts_at).num_minutes() + 1)
    .fetch_all(&mut *transaction)
    .await
    .map_err(database_error)?;
    if candles.is_empty() {
        return Err(api_error(
            StatusCode::CONFLICT,
            "The recording has no closed candles to capture",
        ));
    }
    if candles.iter().any(|row| {
        row.starts_at.timestamp_subsec_nanos() != 0 || row.starts_at.timestamp() % MINUTE != 0
    }) {
        return Err(invalid(
            "Recorded candle timestamps must align to whole minutes",
        ));
    }
    publish_revision(
        transaction,
        series_id,
        metadata,
        vec![(session, candles)],
        None,
    )
    .await
}

async fn publish_revision(
    mut transaction: Transaction<'_, Postgres>,
    series_id: i64,
    metadata: SnapshotMetadata,
    sessions: Vec<(Session, Vec<StoredCandle>)>,
    range: Option<RangeCoverage>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    let (first, first_candles) = sessions.first().expect("validated session input");
    let (last, _) = sessions.last().expect("validated session input");
    let hash = if let Some(coverage) = &range {
        let mut hash = Sha256::new();
        hash.update(b"trend-buddy/historical-range-snapshot/v1\0");
        hash.update((coverage.calendar_id.len() as u32).to_be_bytes());
        hash.update(coverage.calendar_id.as_bytes());
        // Each regular session contributes its bounds and normalized candles.
        // The pinned calendar and the outer session dates determine every closed date.
        for (session, candles) in &sessions {
            hash.update(content_hash(&metadata, session, candles));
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
    .fetch_optional(&mut *transaction)
    .await
    .map_err(database_error)?;

    if let Some(revision_id) = revision {
        sqlx::query(
            "INSERT INTO snapshot_series (snapshot_revision_id, series_id, starts_at, ends_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(revision_id)
        .bind(series_id)
        .bind(first.starts_at)
        .bind(last.ends_at)
        .execute(&mut *transaction)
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
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;

            for days in coverage.days.chunks(1000) {
                let mut insert = QueryBuilder::<Postgres>::new(
                    "INSERT INTO snapshot_range_days
                     (snapshot_revision_id, session_date, starts_at, ends_at) ",
                );
                insert.push_values(days, |mut row, day| {
                    row.push_bind(revision_id)
                        .push_bind(day.session_date)
                        .push_bind(day.starts_at)
                        .push_bind(day.ends_at);
                });
                insert
                    .build()
                    .persistent(false)
                    .execute(&mut *transaction)
                    .await
                    .map_err(database_error)?;
            }
        }

        let mut insert = QueryBuilder::<Postgres>::new(
            "INSERT INTO historical_candles
             (snapshot_revision_id, series_id, starts_at, open_price, high_price, low_price, close_price, volume) ",
        );
        insert.push_values(
            sessions.iter().flat_map(|(_, candles)| candles),
            |mut row, candle| {
                row.push_bind(revision_id)
                    .push_bind(series_id)
                    .push_bind(candle.starts_at)
                    .push_bind(candle.open_price)
                    .push_bind(candle.high_price)
                    .push_bind(candle.low_price)
                    .push_bind(candle.close_price)
                    .push_bind(candle.volume);
            },
        );
        insert
            .build()
            .persistent(false)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
    }

    transaction.commit().await.map_err(database_error)?;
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

impl StoredSnapshot {
    pub(crate) fn range_bounds(
        &self,
        start: &Session,
        end: NaiveDate,
    ) -> Result<(&[RangeDay], DateTime<Utc>), ApiError> {
        let invalid_range = || {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Choose an ordered range from one verified revision with both dates on trading sessions",
            )
        };
        let coverage = self.range.as_ref().ok_or_else(invalid_range)?;
        let first = coverage
            .days
            .partition_point(|day| day.session_date < start.date);
        let last = coverage.days.partition_point(|day| day.session_date <= end);
        let days = coverage.days.get(first..last).ok_or_else(invalid_range)?;
        let mut dates = start.date.iter_days().take_while(|day| *day <= end);
        if days
            .iter()
            .any(|day| Some(day.session_date) != dates.next())
            || dates.next().is_some()
        {
            return Err(invalid_range());
        }
        let close = days
            .last()
            .and_then(|day| day.ends_at)
            .ok_or_else(invalid_range)?;
        if close > self.ends_at || start.starts_at < self.starts_at {
            return Err(invalid_range());
        }
        Ok((days, close))
    }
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

pub async fn infosys(State(pool): State<PgPool>) -> Result<Json<Snapshot>, ApiError> {
    let date = market_data::infosys_bounds().0.date_naive();
    read(&pool, market_data::REVISION, Some(date)).await
}

async fn read(
    pool: &PgPool,
    revision: &str,
    date: Option<NaiveDate>,
) -> Result<Json<Snapshot>, ApiError> {
    let mut connection = pool.acquire().await.map_err(database_error)?;
    let (stored, session) = resolve(&mut connection, revision, date).await?;
    let candles = market_data::read_candles(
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

pub(crate) async fn resolve(
    connection: &mut PgConnection,
    revision: &str,
    date: Option<NaiveDate>,
) -> Result<(StoredSnapshot, Session), ApiError> {
    if revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "Provide a 64-digit hexadecimal revision",
        ));
    }
    let mut stored: StoredSnapshot = sqlx::query_as(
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
    .ok_or_else(not_found)?;

    // A regular NSE session opens and closes on the same calendar date in UTC and IST.
    let session = if let Some(calendar_id) = stored.calendar_id.take() {
        let date = date.ok_or_else(|| {
            api_error(
                StatusCode::BAD_REQUEST,
                "Choose a sessionDate for this range revision",
            )
        })?;
        let days: Vec<RangeDay> = sqlx::query_as(
            "SELECT session_date, starts_at, ends_at FROM snapshot_range_days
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
        let (Some(starts_at), Some(ends_at)) = (day.starts_at, day.ends_at) else {
            return Err(api_error(
                StatusCode::NOT_FOUND,
                format!(
                    "The pinned calendar marks {date} as closed. Choose a regular session in this revision"
                ),
            ));
        };
        stored.range = Some(RangeCoverage {
            calendar_id,
            calendar_source: stored.calendar_source.take(),
            days,
        });
        Session {
            date,
            starts_at,
            ends_at,
        }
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
            let session = completed_session(upload_date(date)?)?;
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
    if !(2..=5).contains(&days.len()) {
        return Err(invalid(
            "Provide two to five daily sessions for a range import",
        ));
    }
    let mut inputs = Vec::with_capacity(days.len());
    for day in days {
        let date = upload_date(&day.session_date)?;
        if declaration.is_none() && !is_verified_date(date) {
            return Err(invalid(format!(
                "NSE session {date} is unverified for range imports. Supply a source-backed calendar, or use verified dates from {RANGE_CALENDAR_MONTH}-23 through {RANGE_CALENDAR_MONTH}-30",
            )));
        }
        if inputs
            .last()
            .is_some_and(|(previous, _): &DailyInput<'_>| previous.date >= date)
        {
            return Err(invalid(format!(
                "List each session once in ascending order. Check {date}"
            )));
        }
        validate_row_count(day.candles.len())?;
        inputs.push((completed_session(date)?, day.candles.as_slice()));
    }

    let first = inputs.first().expect("validated range length").0.date;
    let last = inputs.last().expect("validated range length").0.date;
    let schedule = match declaration {
        Some(calendar) => declared_schedule(calendar, first, last)?,
        None => first
            .iter_days()
            .take_while(|date| *date <= last)
            .map(|date| {
                let kind = if is_closed(date) {
                    DayKind::Closed
                } else {
                    DayKind::Regular
                };
                (date, kind)
            })
            .collect(),
    };
    let mut included = inputs.iter().peekable();
    let mut coverage = Vec::with_capacity(schedule.len());
    for (date, kind) in schedule {
        let has_session = included
            .peek()
            .is_some_and(|(session, _)| session.date == date);
        let day = match (kind, has_session) {
            (DayKind::Closed, false) => RangeDay::closed(date),
            (DayKind::Closed, true) => {
                return Err(invalid(format!(
                    "The calendar marks {date} as closed. Omit this date from sessions"
                )));
            }
            (DayKind::Regular, true) => {
                let (session, _) = included.next().expect("session matches the schedule");
                RangeDay::regular(session)
            }
            (DayKind::Regular, false) => {
                return Err(invalid(format!(
                    "Declare the regular session {date}. Use an empty candles array if the source has no candles for this date",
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
    first: NaiveDate,
    last: NaiveDate,
) -> Result<BTreeMap<NaiveDate, DayKind>, ApiError> {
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
        if date < first || date > last {
            return Err(invalid(format!(
                "Calendar date {date} falls outside the first and last selected sessions ({first} to {last})",
            )));
        }
        if schedule.insert(date, day.kind).is_some() {
            return Err(invalid(format!("Declare calendar date {date} only once")));
        }
    }
    if let Some(missing) = first
        .iter_days()
        .take_while(|date| *date <= last)
        .find(|date| !schedule.contains_key(date))
    {
        return Err(invalid(format!(
            "Declare calendar date {missing} as regular or closed"
        )));
    }
    Ok(schedule)
}

fn declared_calendar_id(source: &str, days: &[RangeDay]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"trend-buddy/nse-cm-declared-calendar/v1\0");
    hash.update((source.len() as u32).to_be_bytes());
    hash.update(source.as_bytes());
    for day in days {
        hash.update(day.session_date.num_days_from_ce().to_be_bytes());
        if let (Some(start), Some(end)) = (day.starts_at, day.ends_at) {
            hash.update([1]);
            hash.update(start.timestamp().to_be_bytes());
            hash.update(end.timestamp().to_be_bytes());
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

fn completed_session(date: NaiveDate) -> Result<Session, ApiError> {
    let session = Session::regular(date);
    if session.ends_at > DateTime::<Utc>::from(SystemTime::now()) {
        return Err(invalid(format!(
            "The declared session {date} must have ended"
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
    let session_range = session.starts_at.timestamp()..session.ends_at.timestamp();
    for (index, row) in input.iter().enumerate() {
        let row_number = index + 1;
        if !session_range.contains(&row.time) || row.time % MINUTE != 0 {
            return Err(invalid(format!(
                "Candle {row_number} requires a UTC epoch timestamp at a minute start from 09:15 through 15:29 IST",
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
    let mut next = session.starts_at.timestamp();
    let mut gaps = Vec::new();
    let candles = rows
        .into_iter()
        .map(|row| {
            let time = row.starts_at.timestamp();
            if next < time {
                gaps.push(Gap {
                    first: next,
                    last: time - MINUTE,
                    count: (time - next) / MINUTE,
                });
            }
            next = time + MINUTE;
            Candle {
                time,
                open: row.open_price as f64 / factor,
                high: row.high_price as f64 / factor,
                low: row.low_price as f64 / factor,
                close: row.close_price as f64 / factor,
                volume: row.volume,
            }
        })
        .collect::<Vec<_>>();
    let end = session.ends_at.timestamp();
    if next < end {
        gaps.push(Gap {
            first: next,
            last: end - MINUTE,
            count: (end - next) / MINUTE,
        });
    }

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
        expected_count: (session.ends_at - session.starts_at).num_minutes() as usize,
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
        }),
    )
}

pub(crate) fn database_error(error: sqlx::Error) -> ApiError {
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
        let router = crate::app(pool, crate::auth::Auth::Local);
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
                .contains("Declare the regular session 2026-11-27")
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

        let selection = json!({
            "fastPeriod": 2,
            "slowPeriod": 5,
            "selection": {"symbol": "INFY", "sessionDate": "2026-11-30", "revision": revision}
        });
        let (status, run) = request(
            &router,
            Method::POST,
            "/api/replays",
            Body::from(selection.to_string()),
        )
        .await?;
        assert_eq!(status, StatusCode::OK, "{run}");
        assert_eq!(run["revision"], revision);
        assert_eq!(run["sessionDate"], "2026-11-30");
        assert_eq!(run["totalSteps"], 375);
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
            .push(json!({"sessionDate": "2025-12-27", "kind": "closed"}));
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
            (missing_session, "Declare the regular session 2025-12-25"),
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
            let Err((status, Json(body))) = publish(State(pool.clone()), Ok(Json(upload))).await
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

        let result = publish(State(pool), Ok(Json(upload))).await;
        assert!(matches!(result, Err((StatusCode::UNPROCESSABLE_ENTITY, _))));
    }
}
