use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection};

pub(crate) const REVISION: &str =
    "26d9d4fcc827a2fbf67f14b69d70f9eff7d88529708e908db509de1b982c73ff";
pub(crate) const SESSION_DATE: &str = "2025-12-31";
const SESSION_START: &str = "2025-12-31T09:15:00+05:30";
const SESSION_END: &str = "2025-12-31T15:30:00+05:30";

#[derive(FromRow)]
pub(crate) struct SnapshotSeries {
    pub revision_id: i64,
    pub series_id: i64,
    pub price_scale: i16,
    pub quantity_scale: i16,
}

#[derive(Debug, FromRow, PartialEq, Eq)]
pub(crate) struct StoredCandle {
    pub starts_at: DateTime<Utc>,
    pub open_price: i64,
    pub high_price: i64,
    pub low_price: i64,
    pub close_price: i64,
    pub volume: i64,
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
        SELECT revision.id AS revision_id, series.id AS series_id,
               series.price_scale, series.quantity_scale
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
