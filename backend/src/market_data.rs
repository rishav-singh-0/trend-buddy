use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, PgPool};

pub(crate) const REVISION: &str =
    "26d9d4fcc827a2fbf67f14b69d70f9eff7d88529708e908db509de1b982c73ff";
pub(crate) const SESSION_DATE: &str = "2025-12-31";
const SESSION_START: &str = "2025-12-31T09:15:00+05:30";
const SESSION_END: &str = "2025-12-31T15:30:00+05:30";

#[derive(FromRow)]
pub(crate) struct SnapshotSeries {
    pub revision_id: i64,
    pub series_id: i64,
    symbol: String,
    venue: String,
    currency: String,
    interval: String,
    source: String,
    adjustment_policy: String,
    pub price_scale: i16,
    pub quantity_scale: i16,
}

#[derive(FromRow)]
pub(crate) struct StoredCandle {
    pub starts_at: DateTime<Utc>,
    pub open_price: i64,
    pub high_price: i64,
    pub low_price: i64,
    pub close_price: i64,
    pub volume: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    symbol: String,
    venue: String,
    currency: String,
    interval: String,
    source: String,
    revision: &'static str,
    adjustment_policy: String,
    session_date: &'static str,
    expected_count: i64,
    observed_count: usize,
    candles: Vec<Candle>,
}

#[derive(Serialize)]
struct Candle {
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

#[derive(Serialize)]
pub struct ErrorBody {
    error: &'static str,
}

type ApiError = (StatusCode, Json<ErrorBody>);

pub async fn infosys(State(pool): State<PgPool>) -> Result<Json<Snapshot>, ApiError> {
    let (start, end) = infosys_bounds();
    let mut connection = pool.acquire().await.map_err(database_error)?;
    let series = infosys_series(&mut connection)
        .await
        .map_err(database_error)?
        .ok_or((
            StatusCode::NOT_FOUND,
            Json(ErrorBody {
                error: "The stored Infosys snapshot is unavailable for this session",
            }),
        ))?;
    let rows = read_candles(
        &mut connection,
        series.revision_id,
        series.series_id,
        start,
        end,
    )
    .await
    .map_err(database_error)?;

    let price_factor = 10_f64.powi(series.price_scale.into());
    let quantity_factor = 10_f64.powi(series.quantity_scale.into());
    let observed_count = rows.len();
    let candles = rows
        .into_iter()
        .map(|row| Candle {
            time: row.starts_at.timestamp(),
            open: row.open_price as f64 / price_factor,
            high: row.high_price as f64 / price_factor,
            low: row.low_price as f64 / price_factor,
            close: row.close_price as f64 / price_factor,
            volume: row.volume as f64 / quantity_factor,
        })
        .collect();

    Ok(Json(Snapshot {
        symbol: series.symbol,
        venue: series.venue,
        currency: series.currency,
        interval: series.interval,
        source: series.source,
        revision: REVISION,
        adjustment_policy: series.adjustment_policy,
        session_date: SESSION_DATE,
        expected_count: (end - start).num_minutes(),
        observed_count,
        candles,
    }))
}

pub(crate) fn infosys_bounds() -> (DateTime<Utc>, DateTime<Utc>) {
    let parse = |value| {
        DateTime::parse_from_rfc3339(value)
            .expect("valid session bound")
            .to_utc()
    };
    (parse(SESSION_START), parse(SESSION_END))
}

pub(crate) async fn infosys_series(
    connection: &mut PgConnection,
) -> sqlx::Result<Option<SnapshotSeries>> {
    let (start, end) = infosys_bounds();
    sqlx::query_as::<_, SnapshotSeries>(
        r#"
        SELECT revision.id AS revision_id, series.id AS series_id, instrument.symbol,
               venue.code AS venue, instrument.currency, series.interval_code AS interval,
               source.code AS source, series.adjustment_policy, series.price_scale,
               series.quantity_scale
        FROM snapshot_revisions revision
        JOIN snapshot_series coverage ON coverage.snapshot_revision_id = revision.id
        JOIN candle_series series ON series.id = coverage.series_id
        JOIN instruments instrument ON instrument.id = series.instrument_id
        JOIN venues venue ON venue.id = instrument.venue_id
        JOIN data_sources source ON source.id = series.data_source_id
        WHERE revision.content_hash = decode($1, 'hex')
          AND venue.code = 'NSE' AND instrument.symbol = 'INFY' AND instrument.asset_class = 'equity'
          AND series.interval_code = '1m' AND source.code = 'ganeshbiyer/Nse_Historical_Data'
          AND series.adjustment_policy = 'archive-adjustment-unknown'
          AND coverage.starts_at <= $2 AND coverage.ends_at >= $3
        "#,
    )
    .bind(REVISION)
    .bind(start)
    .bind(end)
    .fetch_optional(connection)
    .await
}

pub(crate) async fn read_candles(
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

fn database_error(error: sqlx::Error) -> ApiError {
    eprintln!("Could not read the Infosys snapshot: {error}");
    match error {
        sqlx::Error::PoolClosed
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::WorkerCrashed => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorBody {
                error: "Market data database is unavailable",
            }),
        ),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody {
                error: "Could not read the stored Infosys snapshot",
            }),
        ),
    }
}
