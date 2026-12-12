use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection};

#[derive(Debug, FromRow, PartialEq, Eq)]
pub(crate) struct StoredCandle {
    pub starts_at: DateTime<Utc>,
    pub open_price: i64,
    pub high_price: i64,
    pub low_price: i64,
    pub close_price: i64,
    pub volume: i64,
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
