use std::time::SystemTime;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, types::Json as DbJson};

use super::{CoinHolding, Holding, Holdings, KITE_CLI, ZERODHA, merge_holdings};

pub(super) async fn finish_holdings(
    pool: &PgPool,
    broker: (&'static str, &'static str),
    account: &str,
    holdings: Vec<Holding>,
    funds: Result<Vec<CoinHolding>, StatusCode>,
) -> Result<Json<Holdings>, StatusCode> {
    match funds {
        Ok(funds) => save_holdings(pool, broker, account, merge_holdings(holdings, funds)).await,
        Err(error) => {
            // A partial sync must not replace a previously complete snapshot.
            let mut response = match saved_holdings(pool, Some(account), error).await {
                Ok(saved) => saved,
                Err(status) if status == error => {
                    holdings_response(broker.1, SystemTime::now().into(), false, holdings)
                }
                Err(status) => return Err(status),
            };
            response.funds_unavailable = true;
            Ok(response)
        }
    }
}

pub(super) async fn save_holdings(
    pool: &PgPool,
    broker: (&'static str, &'static str),
    account: &str,
    holdings: Vec<Holding>,
) -> Result<Json<Holdings>, StatusCode> {
    let fetched_at: DateTime<Utc> = SystemTime::now().into();
    sqlx::query(
        "INSERT INTO broker_portfolio_snapshots (broker, broker_account, fetched_at, holdings)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (broker_account, snapshot_date) DO UPDATE SET
             broker = EXCLUDED.broker, fetched_at = EXCLUDED.fetched_at, holdings = EXCLUDED.holdings
         WHERE broker_portfolio_snapshots.fetched_at <= EXCLUDED.fetched_at",
    )
    .bind(broker.0)
    .bind(account)
    .bind(fetched_at)
    .bind(DbJson(holdings))
    .execute(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut response =
        saved_holdings(pool, Some(account), StatusCode::INTERNAL_SERVER_ERROR).await?;
    response.cached = false;
    Ok(response)
}

#[derive(sqlx::FromRow)]
struct Latest {
    broker_account: String,
    broker: String,
    fetched_at: DateTime<Utc>,
    holdings: DbJson<Vec<Holding>>,
    saved_dates: Vec<NaiveDate>,
}

pub(super) async fn saved_holdings(
    pool: &PgPool,
    account: Option<&str>,
    missing: StatusCode,
) -> Result<Json<Holdings>, StatusCode> {
    let latest = sqlx::query_as::<_, Latest>(
        "SELECT latest.broker_account, latest.broker, latest.fetched_at, latest.holdings,
             ARRAY(SELECT older.snapshot_date FROM broker_portfolio_snapshots older
                   WHERE older.broker_account = latest.broker_account
                     AND older.snapshot_date < latest.snapshot_date
                   ORDER BY older.snapshot_date DESC) AS saved_dates
         FROM (
             SELECT broker_account, broker, snapshot_date, fetched_at, holdings
             FROM broker_portfolio_snapshots
             WHERE broker_account = COALESCE($1, (
                 SELECT broker_account FROM broker_portfolio_snapshots
                 ORDER BY fetched_at DESC, broker_account LIMIT 1
             ))
             ORDER BY snapshot_date DESC LIMIT 1
         ) latest",
    )
    .bind(account)
    .fetch_optional(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(missing)?;
    let broker = if latest.broker == KITE_CLI.0 {
        KITE_CLI.1
    } else {
        ZERODHA.1
    };
    let mut response = holdings_response(broker, latest.fetched_at, true, latest.holdings.0);
    response.account_id = Some(latest.broker_account);
    response.saved_dates = latest.saved_dates;
    Ok(response)
}

#[derive(Deserialize)]
pub(super) struct SnapshotAccount {
    #[serde(rename = "accountId")]
    account_id: String,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub(super) fetched_at: DateTime<Utc>,
    holdings: DbJson<Vec<Holding>>,
}

pub(super) async fn snapshot(
    State(pool): State<PgPool>,
    Path(date): Path<NaiveDate>,
    Query(account): Query<SnapshotAccount>,
) -> Result<Json<Snapshot>, StatusCode> {
    read_snapshot(&pool, &account.account_id, date)
        .await
        .map(Json)
}

pub(super) async fn read_snapshot(
    pool: &PgPool,
    account: &str,
    date: NaiveDate,
) -> Result<Snapshot, StatusCode> {
    sqlx::query_as(
        "SELECT fetched_at, holdings FROM broker_portfolio_snapshots
         WHERE broker_account = $1 AND snapshot_date = $2",
    )
    .bind(account)
    .bind(date)
    .fetch_optional(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)
}

pub(super) fn holdings_response(
    broker: &'static str,
    fetched_at: DateTime<Utc>,
    cached: bool,
    holdings: Vec<Holding>,
) -> Json<Holdings> {
    Json(Holdings {
        broker,
        currency: "INR",
        fetched_at,
        cached,
        funds_unavailable: false,
        holdings,
        account_id: None,
        saved_dates: Vec::new(),
    })
}
