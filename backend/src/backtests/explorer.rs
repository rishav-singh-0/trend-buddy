use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool, types::Json as DbJson};

use super::{ApiError, EventRow, Run, get_run};
use crate::snapshot_import::{api_error, database_error, lookup_revision};

fn completed(run: &Run) -> Result<&Value, ApiError> {
    run.result.as_ref().map(|result| &result.0).ok_or_else(|| {
        api_error(
            StatusCode::CONFLICT,
            "Trade Explorer requires a completed backtest",
        )
    })
}

#[derive(FromRow, Serialize)]
pub(super) struct Activity {
    date: NaiveDate,
    symbol: String,
    buys: i64,
    sells: i64,
}

pub(super) async fn activity(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Activity>>, ApiError> {
    let run = get_run(&pool, id).await?;
    completed(&run)?;
    Ok(Json(sqlx::query_as(
        "SELECT (to_timestamp((event->>'time')::bigint) AT TIME ZONE 'Asia/Kolkata')::date AS date,
                event->'decision'->>'symbol' AS symbol,
                count(*) FILTER (WHERE event->'decision'->>'side' = 'buy') AS buys,
                count(*) FILTER (WHERE event->'decision'->>'side' = 'sell') AS sells
         FROM backtest_events WHERE run_id = $1 AND event->>'kind' = 'fill'
         GROUP BY date, symbol ORDER BY date, min(seq)",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .map_err(database_error)?))
}

/// Scheduled-close replay holds at most one whole-share position per symbol. Pair sell fills with
/// the prior buy across session and page boundaries, including old saved runs.
pub(super) async fn session_fills(
    pool: &PgPool,
    id: i64,
    session: NaiveDate,
    after: i64,
) -> Result<Json<Vec<EventRow>>, ApiError> {
    let rows = sqlx::query_as(
        "WITH fills AS (
             SELECT seq, event,
                    (to_timestamp((event->>'time')::bigint) AT TIME ZONE 'Asia/Kolkata')::date AS date,
                    event->'decision' AS fill,
                    lag(event->'decision') OVER (PARTITION BY event->'decision'->>'symbol' ORDER BY seq) AS prior
             FROM backtest_events WHERE run_id = $1 AND event->>'kind' = 'fill'
         )
         SELECT seq, CASE WHEN fill->>'side' = 'sell' AND prior->>'side' = 'buy'
                          AND fill->>'shares' = prior->>'shares'
                     THEN event || jsonb_build_object('realizedPnlPaise',
                         (fill->>'shares')::numeric *
                           ((fill->>'pricePaise')::numeric - (prior->>'pricePaise')::numeric)
                             - (fill->>'chargesPaise')::numeric - (prior->>'chargesPaise')::numeric)
                     ELSE event END AS event
         FROM fills WHERE date = $2 AND seq > $3 ORDER BY seq LIMIT 200",
    )
    .bind(id)
    .bind(session)
    .bind(after)
    .fetch_all(pool)
    .await
    .map_err(database_error)?;
    Ok(Json(rows))
}

#[derive(FromRow, Serialize)]
pub(super) struct SessionCandle {
    time: NaiveDate,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
}

pub(super) async fn candles(
    State(pool): State<PgPool>,
    Path((id, symbol)): Path<(i64, String)>,
) -> Result<Json<Vec<SessionCandle>>, ApiError> {
    let run = get_run(&pool, id).await?;
    let result = completed(&run)?;
    let stock = run
        .inputs
        .stocks
        .iter()
        .find(|stock| stock.symbol == symbol)
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "Symbol was not part of this run"))?;
    let windows = result["coverage"]
        .as_array()
        .and_then(|coverage| coverage.iter().find(|item| item["symbol"] == symbol))
        .and_then(|item| item["sessionWindows"].as_array())
        .ok_or_else(|| {
            api_error(
                StatusCode::NOT_FOUND,
                "No saved candle windows for this symbol",
            )
        })?;
    let Some(first) = windows.first().and_then(|window| window["start"].as_i64()) else {
        return Ok(Json(Vec::new()));
    };
    let last = windows
        .last()
        .and_then(|window| window["end"].as_i64())
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "No end to the saved candle windows"))?;

    let mut connection = pool.acquire().await.map_err(database_error)?;
    let snapshot = lookup_revision(&mut connection, &stock.revision).await?;
    let scale = 10_f64.powi(i32::from(snapshot.metadata.price_scale));
    let rows = sqlx::query_as(
        r#"SELECT (to_timestamp(w.start) AT TIME ZONE 'Asia/Kolkata')::date AS time,
                first(h.open_price, h.starts_at)::float8 / $6 AS open,
                max(h.high_price)::float8 / $6 AS high,
                min(h.low_price)::float8 / $6 AS low,
                last(h.close_price, h.starts_at)::float8 / $6 AS close
         FROM jsonb_to_recordset($3) AS w(start bigint, "end" bigint)
         JOIN historical_candles h ON h.starts_at >= to_timestamp(w.start)
                                  AND h.starts_at < to_timestamp(w."end")
         WHERE h.snapshot_revision_id = $1 AND h.series_id = $2
           AND h.starts_at >= to_timestamp($4) AND h.starts_at < to_timestamp($5)
         GROUP BY w.start ORDER BY w.start"#,
    )
    .bind(snapshot.revision_id)
    .bind(snapshot.series_id)
    .bind(DbJson(json!(windows)))
    .bind(first)
    .bind(last)
    .bind(scale)
    .fetch_all(&mut *connection)
    .await
    .map_err(database_error)?;
    Ok(Json(rows))
}
