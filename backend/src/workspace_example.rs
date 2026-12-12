use axum::Json;
use axum::extract::{State, rejection::JsonRejection};
use axum::http::StatusCode;
use nautilus_model::identifiers::Symbol;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};

use crate::market_data;
use crate::replay_runs::STRATEGY;
use crate::snapshot_import::{
    ApiError, Session, api_error, database_error, parse_session_date, resolve,
};

#[derive(Deserialize, FromRow, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Example {
    strategy: String,
    symbol: String,
    revision: String,
    session_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_session_date: Option<String>,
}

pub(crate) async fn get(State(pool): State<PgPool>) -> Result<Json<Example>, ApiError> {
    let saved = sqlx::query_as(
        "SELECT strategy, symbol, encode(revision, 'hex') AS revision,
                to_char(session_date, 'YYYY-MM-DD') AS session_date,
                to_char(end_session_date, 'YYYY-MM-DD') AS end_session_date
         FROM workspace_example",
    )
    .fetch_optional(&pool)
    .await
    .map_err(database_error)?;
    Ok(Json(saved.unwrap_or_else(|| Example {
        strategy: STRATEGY.into(),
        symbol: "INFY".into(),
        revision: market_data::REVISION.into(),
        session_date: market_data::infosys_bounds().0.date_naive().to_string(),
        end_session_date: None,
    })))
}

pub(crate) async fn save(
    State(pool): State<PgPool>,
    request: Result<Json<Example>, JsonRejection>,
) -> Result<Json<Example>, ApiError> {
    let Json(mut example) =
        request.map_err(|error| api_error(error.status(), error.body_text()))?;
    if example.strategy != STRATEGY {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose an available backtest strategy version",
        ));
    }
    let date = parse_session_date(&example.session_date)?;
    let end_date = example
        .end_session_date
        .as_deref()
        .map(parse_session_date)
        .transpose()?
        .filter(|end| *end != date);
    let mut transaction = pool.begin().await.map_err(database_error)?;
    let (stored, session) = resolve(&mut transaction, &example.revision, Some(date)).await?;
    if example.symbol != stored.metadata.symbol {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose the symbol shown for this snapshot revision in Market Data",
        ));
    }
    let regular = Session::regular(date);
    if session.starts_at != regular.starts_at
        || session.ends_at != regular.ends_at
        || stored.metadata.currency != "INR"
        || Symbol::new_checked(&example.symbol).is_err()
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose a snapshot with one full regular NSE equity session priced in INR",
        ));
    }
    let ends_at = if let Some(end_date) = end_date {
        stored.range_bounds(&session, end_date)?.1
    } else {
        session.ends_at
    };
    let has_candles: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM historical_candles
             WHERE snapshot_revision_id = $1 AND series_id = $2 AND starts_at >= $3 AND starts_at < $4
         )",
    )
    .bind(stored.revision_id)
    .bind(stored.series_id)
    .bind(session.starts_at)
    .bind(ends_at)
    .fetch_one(&mut *transaction)
    .await
    .map_err(database_error)?;
    if !has_candles {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            if end_date.is_some() {
                "This range has no candles. Choose another range or revision"
            } else {
                "This session has no candles. Choose another session or revision"
            },
        ));
    }

    sqlx::query(
        "INSERT INTO workspace_example (strategy, symbol, revision, session_date, end_session_date)
         VALUES ($1, $2, decode($3, 'hex'), $4, $5)
         ON CONFLICT (singleton) DO UPDATE
         SET strategy = excluded.strategy, symbol = excluded.symbol,
             revision = excluded.revision, session_date = excluded.session_date,
             end_session_date = excluded.end_session_date",
    )
    .bind(&example.strategy)
    .bind(&example.symbol)
    .bind(&example.revision)
    .bind(date)
    .bind(end_date)
    .execute(&mut *transaction)
    .await
    .map_err(database_error)?;
    transaction.commit().await.map_err(database_error)?;

    example.revision.make_ascii_lowercase();
    example.end_session_date = end_date.map(|date| date.to_string());
    Ok(Json(example))
}
