mod candles;
mod explorer;
mod native_replay;
pub(crate) use native_replay::native_costs;
#[cfg(test)]
pub(crate) use native_replay::{NativeConfig, run_backtest};
mod scheduled_close;
mod signal_bars;

use crate::{broker::Zerodha, providers::Settings};
use std::{collections::BTreeSet, io, sync::Arc, time::Duration};

#[derive(Clone, Copy)]
struct Acquisition<'a> {
    settings: Settings,
    broker: Option<&'a Zerodha>,
}

#[cfg(test)]
use crate::strategies::SMA;
use crate::strategies::{HISTORICAL, definition, scheduled_backtests};
use anyhow::ensure;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, postgres::PgConnection, types::Json as DbJson};

use crate::snapshot_import::{ErrorBody, api_error, database_error};
use trend_buddy_strategy_core::replay::{
    MAX_FIXED_COST_PAISE, NativeBroker, NativeCosts,
    historical::{HistoricalInput, Prepared},
};

use trend_buddy_strategy_core::settings::Timeframe;

type ApiError = (StatusCode, Json<ErrorBody>);

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Launch {
    strategy: String,
    version: u32,
    parameters: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeframe: Option<Timeframe>,
    stocks: Vec<Stock>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    observations: Map<String, Value>,
    from: NaiveDate,
    to: NaiveDate,
    starting_cash_paise: u64,
    costs: NativeCosts,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stock {
    symbol: String,
    #[serde(default)]
    revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warmup: Option<WarmupPin>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WarmupPin {
    revision: String,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: i64,
    created_at: DateTime<Utc>,
    status: String,
    inputs: DbJson<Launch>,
    build: String,
    result: Option<DbJson<Value>>,
    error: Option<String>,
}

fn discovered(
    input: &Launch,
) -> Option<&'static trend_buddy_strategy_core::scheduled_close::CloseBacktest> {
    scheduled_backtests().find(|item| {
        item.definition.id == input.strategy && item.definition.version == input.version
    })
}

async fn prepare(
    connection: &mut PgConnection,
    input: &mut Launch,
    acquisition: Option<Acquisition<'_>>,
) -> Result<Prepared, ApiError> {
    if let Some(strategy) = discovered(input) {
        return scheduled_close::prepare(connection, input, strategy, acquisition).await;
    }
    let strategy = HISTORICAL
        .iter()
        .find(|item| {
            item.definition.id == input.strategy && item.definition.version == input.version
        })
        .ok_or_else(|| invalid("This strategy version has no backtest adapter"))?;
    if input.costs.broker.is_some() {
        return Err(invalid(
            "Choose no charges or a fixed charge for this backtest",
        ));
    }
    input.costs.validate().map_err(invalid)?;
    let plan = (strategy.prepare)(HistoricalInput {
        from: input.from,
        to: input.to,
        parameters: input.parameters.clone(),
        observations: input.observations.clone(),
        costs: input.costs,
        starting_cash_paise: input.starting_cash_paise,
    })
    .map_err(invalid)?;
    let mut stocks = Vec::with_capacity(input.stocks.len());
    for stock in &mut input.stocks {
        let series = candles::load_candles(
            connection,
            plan.first_candle_date,
            input.to,
            stock,
            acquisition,
        )
        .await?;
        native_replay::validate_candles(input.costs, &series.candles).map_err(invalid)?;
        stocks.push(series);
    }
    (plan.bind)(stocks).map_err(invalid)
}

async fn build() -> anyhow::Result<&'static String> {
    static BUILD: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    BUILD
        .get_or_try_init(|| async {
            tokio::task::spawn_blocking(|| {
                let path = if cfg!(target_os = "linux") {
                    "/proc/self/exe".into()
                } else {
                    std::env::current_exe()?
                };
                let mut file = std::fs::File::open(path)?;
                let mut hash = Sha256::new();
                io::copy(&mut file, &mut hash)?;
                anyhow::Ok(format!("{:x}", hash.finalize()))
            })
            .await?
        })
        .await
}

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/backtests", get(list).post(launch))
        .route("/backtests/capabilities", get(capabilities))
        .route("/backtests/{id}", get(read))
        .route("/backtests/{id}/events", get(events))
        .route("/backtests/{id}/activity", get(explorer::activity))
        .route("/backtests/{id}/candles/{symbol}", get(explorer::candles))
        .route("/backtests/{id}/rerun", axum::routing::post(rerun))
        .with_state(pool)
}

async fn capabilities() -> Result<Json<Value>, ApiError> {
    let versions = scheduled_backtests()
        .map(|item| {
            json!({
                "strategy": item.definition.id, "version": item.definition.version,
                "observationFile": false, "supportsBrokerTariffs": true,
                "timeframes": item.definition.metadata.run_timeframes.unwrap_or(&Timeframe::ALL),
            })
        })
        .chain(HISTORICAL.iter().map(|item| {
            json!({
                "strategy": item.definition.id, "version": item.definition.version,
                "observationFile": true, "supportsBrokerTariffs": false,
                "timeframes": item.definition.metadata.run_timeframes.unwrap_or_default(),
                "observationHelp": item.observation_help,
            })
        }))
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "build": build().await.map_err(internal)?,
        "versions": versions,
        "maxCostPaise": MAX_FIXED_COST_PAISE,
        "brokerTariffs": [
            {"id":NativeBroker::ZerodhaNseCashV1,"label":"Zerodha"},
            {"id":NativeBroker::GrowwNseCashV1,"label":"Groww"}
        ],
    })))
}

const MAX_LIST_LIMIT: u32 = 50;

#[derive(Deserialize)]
struct ListQuery {
    limit: Option<u32>,
}

async fn list(
    State(pool): State<PgPool>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<Run>>, ApiError> {
    let limit = query.limit.unwrap_or(MAX_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT);
    let runs = sqlx::query_as(
        "SELECT id, created_at, status, inputs - 'observations' AS inputs, build, result - 'coverage' - 'equity' AS result, error FROM backtests ORDER BY id DESC LIMIT $1",
    )
    .bind(i64::from(limit))
    .fetch_all(&pool)
    .await
    .map_err(database_error)?;
    Ok(Json(runs))
}

async fn get_run(pool: &PgPool, id: i64) -> Result<Run, ApiError> {
    sqlx::query_as("SELECT * FROM backtests WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(database_error)?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "Backtest not found"))
}

async fn read(State(pool): State<PgPool>, Path(id): Path<i64>) -> Result<Json<Run>, ApiError> {
    Ok(Json(get_run(&pool, id).await?))
}

#[derive(Deserialize)]
struct EventPage {
    #[serde(default)]
    after: i64,
    #[serde(default)]
    fills: bool,
    session: Option<NaiveDate>,
}

#[derive(FromRow, Serialize)]
struct EventRow {
    seq: i64,
    event: DbJson<Value>,
}

async fn events(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
    Query(page): Query<EventPage>,
) -> Result<Json<Vec<EventRow>>, ApiError> {
    let run = get_run(&pool, id).await?;
    if let Some(session) = page.session.filter(|_| {
        page.fills && discovered(&run.inputs).is_some() && run.inputs.costs.broker.is_none()
    }) {
        return explorer::session_fills(&pool, id, session, page.after).await;
    }
    Ok(Json(
        sqlx::query_as(
            "SELECT seq, event FROM backtest_events
         WHERE run_id = $1 AND seq > $2 AND (NOT $3 OR event->>'kind' = 'fill')
           AND ($4::date IS NULL OR (to_timestamp((event->>'time')::bigint)
                AT TIME ZONE 'Asia/Kolkata')::date = $4)
         ORDER BY seq LIMIT 200",
        )
        .bind(id)
        .bind(page.after)
        .bind(page.fills)
        .bind(page.session)
        .fetch_all(&pool)
        .await
        .map_err(database_error)?,
    ))
}

async fn launch(
    State(pool): State<PgPool>,
    broker: Option<axum::Extension<Arc<Zerodha>>>,
    Json(input): Json<Launch>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if input.stocks.iter().any(|stock| !stock.revision.is_empty()) {
        return Err(invalid(
            "New backtests use the assigned historical series. Omit candle revisions, or rerun a saved backtest.",
        ));
    }
    enqueue_with_provider(
        &pool,
        input,
        None,
        broker.as_ref().map(|ext| ext.0.as_ref()),
    )
    .await
}

async fn rerun(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let original = get_run(&pool, id).await?;
    enqueue(&pool, original.inputs.0, Some(&original.build)).await
}

async fn enqueue(
    pool: &PgPool,
    input: Launch,
    expected_build: Option<&str>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    enqueue_with_provider(pool, input, expected_build, None).await
}

async fn enqueue_with_provider(
    pool: &PgPool,
    mut input: Launch,
    expected_build: Option<&str>,
    broker: Option<&Zerodha>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let build = build().await.map_err(internal)?;
    if expected_build.is_some_and(|expected| expected != build) {
        return Err(api_error(
            StatusCode::CONFLICT,
            "The original backtest build is not available on this deployment",
        ));
    }
    if matches!(input.costs.broker, Some(NativeBroker::Custom { .. })) {
        return Err(invalid(
            "Choose a listed broker tariff or use the fixed charge",
        ));
    }
    let version = definition(&input.strategy, input.version)
        .ok_or_else(|| invalid("Unknown strategy version"))?;
    let allowed_timeframes = version.metadata.run_timeframes.unwrap_or(&Timeframe::ALL);
    if input
        .timeframe
        .is_some_and(|timeframe| !allowed_timeframes.contains(&timeframe))
    {
        return Err(invalid(
            "This strategy version does not support the requested timeframe",
        ));
    }
    input.timeframe = input
        .timeframe
        .or_else(|| allowed_timeframes.first().copied());
    input.parameters = version.resolve(input.parameters).map_err(invalid)?;
    if input.to < input.from
        || input.stocks.is_empty()
        || input.starting_cash_paise == 0
        || input.starting_cash_paise > 100_000_000_000_000
    {
        return Err(invalid(
            "Choose an ordered date range, a stock pool, and positive starting cash within the supported range",
        ));
    }
    let mut symbols = BTreeSet::new();
    for stock in &mut input.stocks {
        if !symbols.insert(&stock.symbol) {
            return Err(invalid("A stock may appear only once in the stock pool"));
        }
        stock.revision.make_ascii_lowercase();
        if expected_build.is_none() {
            stock.warmup = None;
        }
    }
    let acquisition = if expected_build.is_none() {
        Some(Acquisition {
            settings: crate::providers::settings(
                &mut *pool.acquire().await.map_err(database_error)?,
            )
            .await?,
            broker,
        })
    } else {
        None
    };
    // A losing writer of the same content-addressed pin must refresh its transaction snapshot.
    for _ in 0..2 {
        match validate_and_enqueue(pool, input.clone(), build, acquisition).await {
            Err((StatusCode::CONFLICT, _)) => continue,
            done => return done,
        }
    }
    validate_and_enqueue(pool, input, build, acquisition).await
}

async fn validate_and_enqueue(
    pool: &PgPool,
    mut input: Launch,
    build: &str,
    acquisition: Option<Acquisition<'_>>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let mut tx = pool.begin().await.map_err(database_error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    drop(prepare(&mut tx, &mut input, acquisition).await?);
    let id: i64 =
        sqlx::query_scalar("INSERT INTO backtests (inputs, build) VALUES ($1, $2) RETURNING id")
            .bind(DbJson(input))
            .bind(build)
            .fetch_one(&mut *tx)
            .await
            .map_err(database_error)?;
    tx.commit().await.map_err(database_error)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))))
}

pub async fn start_worker(pool: PgPool) -> anyhow::Result<()> {
    crate::strategies::validate_catalog()?;
    sqlx::query("UPDATE backtests SET status = 'failed', error = 'The server stopped before the result was saved. Run again with the same inputs.' WHERE status = 'running'")
        .execute(&pool).await?;
    tokio::spawn(async move {
        loop {
            match process_one(&pool).await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => eprintln!("Backtest worker: {error:#}"),
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });
    Ok(())
}

async fn process_one(pool: &PgPool) -> anyhow::Result<bool> {
    let run: Option<Run> = sqlx::query_as(
        "UPDATE backtests SET status = 'running' WHERE id = (
            SELECT id FROM backtests WHERE status = 'queued' ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED
        ) RETURNING *",
    ).fetch_optional(pool).await?;
    let Some(run) = run else { return Ok(false) };
    if let Err(error) = execute_run(pool, &run).await {
        eprintln!("Backtest {}: {error:#}", run.id);
        sqlx::query("UPDATE backtests SET status = 'failed', error = $2 WHERE id = $1")
            .bind(run.id)
            .bind(error.to_string())
            .execute(pool)
            .await?;
    }
    Ok(true)
}

async fn execute_run(pool: &PgPool, run: &Run) -> anyhow::Result<()> {
    ensure!(
        &run.build == build().await?,
        "The original backtest build is not available"
    );
    let mut input = run.inputs.0.clone();
    ensure!(
        input.stocks.iter().all(|stock| !stock.revision.is_empty()),
        "The backtest has unpinned market data"
    );
    let mut connection = pool.acquire().await?;
    let prepared = prepare(&mut connection, &mut input, None)
        .await
        .map_err(api_context)?;
    drop(connection);
    let output = tokio::task::spawn_blocking(prepared).await??;
    let mut tx = pool.begin().await?;
    for (index, chunk) in output.events.chunks(1000).enumerate() {
        sqlx::query(
            "INSERT INTO backtest_events (run_id, seq, event)
             SELECT $1, $2 + ordinal, event FROM jsonb_array_elements($3) WITH ORDINALITY AS rows(event, ordinal)",
        ).bind(run.id).bind((index * 1000) as i64).bind(DbJson(chunk)).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE backtests SET status = 'completed', result = $2 WHERE id = $1")
        .bind(run.id)
        .bind(DbJson(output.result))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

fn invalid(message: impl ToString) -> ApiError {
    api_error(StatusCode::UNPROCESSABLE_ENTITY, message.to_string())
}

fn internal(error: anyhow::Error) -> ApiError {
    eprintln!("Backtest startup: {error:#}");
    api_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Backtest build could not be identified",
    )
}

fn api_context((_, body): ApiError) -> anyhow::Error {
    anyhow::anyhow!("{}", body.error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn symbol_launch_blocks_gaps_and_runs_with_immutable_complete_inputs(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let post = |uri, body: Value| {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::post(uri)
                            .header("Host", "127.0.0.1:8080")
                            .header("Content-Type", "application/json")
                            .body(Body::from(body.to_string()))?,
                    )
                    .await?;
                let status = response.status();
                let body = to_bytes(response.into_body(), 512 * 1024).await?;
                anyhow::Ok((status, serde_json::from_slice::<Value>(&body)?))
            }
        };
        let start = crate::snapshot_import::Session::regular("2025-12-26".parse()?)
            .starts_at
            .timestamp();
        let observation = |index: i64, volume| {
            json!({
                "time": start + index * 60, "open": 100, "high": 100,
                "low": 100, "close": 100, "volume": volume
            })
        };
        let upload = |candles| {
            json!({
                "symbol": "TITAN", "venue": "NSE", "interval": "1m", "source": "Test archive",
                "adjustmentPolicy": "raw", "sessionKind": "regular",
                "instrument": {"tickSize": "0.05", "lotSize": 1},
                "sessions": [{"sessionDate": "2025-12-26", "candles": candles}],
                "calendar": {"source": "Test exchange calendar",
                    "days": [
                        {"sessionDate": "2025-12-25", "kind": "closed"},
                        {"sessionDate": "2025-12-26", "kind": "regular"},
                        {"sessionDate": "2025-12-27", "kind": "closed"}
                    ]}
            })
        };
        let launch = json!({
            "strategy": SMA, "version": 1, "parameters": {"fastPeriod": 1, "slowPeriod": 2},
            "stocks": [{"symbol": "TITAN"}],
            "from": "2025-12-25", "to": "2025-12-27", "startingCashPaise": 100_000,
            "costs": {"chargePaise": 0, "slippagePaise": 0}
        });
        let candles: Vec<_> = (0..375)
            .filter(|index| *index != 100)
            .map(|index| observation(index, 100))
            .collect();
        let file = upload(candles);
        let (status, result) = post("/api/market-data/snapshots", file.clone()).await?;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        let original_calendar = result["range"]["calendarId"].clone();
        assert!(original_calendar.is_string());
        let (status, unassigned) = post("/api/backtests", launch.clone()).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            unassigned["error"]
                .as_str()
                .unwrap()
                .contains("no compatible historical source assigned")
        );

        let (status, reused) = post("/api/market-data/snapshots?assignHistory=true", file).await?;
        assert_eq!(status, StatusCode::OK, "{reused}");
        assert_eq!(reused["revision"], result["revision"]);

        let (status, gap) = post("/api/backtests", launch.clone()).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{gap}");
        assert_eq!(
            gap["missingHistory"],
            json!({
                "symbol": "TITAN", "provider": "Assigned imports",
                "missingMinutes": 1, "rangeCount": 1,
                "gaps": [{"first": start + 6000, "last": start + 6000, "count": 1}]
            }),
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backtests")
                .fetch_one(&pool)
                .await?,
            0
        );
        let (status, result) = post(
            "/api/market-data/snapshots",
            upload(vec![observation(100, 100)]),
        )
        .await?;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        let mut unverified = launch.clone();
        unverified["from"] = json!("2025-12-24");
        let (status, missing_day) = post("/api/backtests", unverified).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{missing_day}");
        assert!(
            missing_day["error"]
                .as_str()
                .unwrap()
                .contains("unverified for 2025-12-24")
        );

        let mut invalid_pool = launch.clone();
        invalid_pool["stocks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"symbol": "NOTASSIGNED"}));
        let (status, failure) = post("/api/backtests", invalid_pool).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{failure}");
        let unpublished: i64 = sqlx::query_scalar("SELECT count(*) FROM backtest_input_pins")
            .fetch_one(&pool)
            .await?;
        assert_eq!(unpublished, 0);

        let mut five_minute = launch.clone();
        five_minute["timeframe"] = json!("5m");
        let (first, second) = tokio::join!(
            post("/api/backtests", launch),
            post("/api/backtests", five_minute),
        );
        let (status, accepted) = first?;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let (status, another) = second?;
        assert_eq!(status, StatusCode::ACCEPTED, "{another}");
        let pins: Vec<Value> = sqlx::query_scalar("SELECT calendar_ids FROM backtest_input_pins")
            .fetch_all(&pool)
            .await?;
        assert_eq!(
            pins,
            [json!({
                "2025-12-25": original_calendar,
                "2025-12-26": original_calendar,
                "2025-12-27": original_calendar
            })]
        );
        let id = accepted["id"].as_i64().unwrap();
        let run = get_run(&pool, id).await.map_err(api_context)?;
        let revision = &run.inputs.0.stocks[0].revision;
        let (status, result) = post(
            "/api/market-data/snapshots",
            upload(vec![observation(100, 250)]),
        )
        .await?;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        let (current, pinned): (i64, i64) = sqlx::query_as(
            "SELECT c.volume, h.volume FROM historical_candles h
             JOIN snapshot_revisions r ON r.id = h.snapshot_revision_id
             JOIN backtest_input_pins pin ON pin.snapshot_revision_id = r.id
             JOIN historical_series_candles c USING (series_id, starts_at)
             WHERE r.content_hash = decode($1, 'hex')
                   AND h.starts_at = to_timestamp($2::bigint)",
        )
        .bind(revision)
        .bind(start + 100 * 60)
        .fetch_one(&pool)
        .await?;
        assert_eq!((current, pinned), (250, 100));
        assert!(process_one(&pool).await?);
        assert!(process_one(&pool).await?);
        let run = get_run(&pool, id).await.map_err(api_context)?;
        assert_eq!(run.status, "completed", "{:?}", run.error);
        assert_eq!(run.result.unwrap().0["coverage"][0]["missing"], 0);
        assert_eq!(run.inputs.timeframe, Some(Timeframe::Minute));
        let run = get_run(&pool, another["id"].as_i64().unwrap())
            .await
            .map_err(api_context)?;
        assert_eq!(run.status, "completed", "{:?}", run.error);
        assert_eq!(run.inputs.timeframe, Some(Timeframe::FiveMinutes));
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn sma_launch_runs_to_saved_result_and_reruns_same_inputs(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let call = |method, uri: String, body: Value| {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(uri)
                            .header("Host", "127.0.0.1:8080")
                            .header("Content-Type", "application/json")
                            .body(Body::from(body.to_string()))?,
                    )
                    .await?;
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024).await?;
                anyhow::Ok((status, serde_json::from_slice::<Value>(&bytes)?))
            }
        };
        let candles: Vec<_> = [100, 99, 103, 104, 105]
            .into_iter()
            .enumerate()
            .map(|(index, price)| {
                json!({"time":1767152700 + index * 60,
                "open":price,"close":price,"low":price,"high":price,"volume":1000})
            })
            .collect();
        let (status, snapshot) = call("POST", "/api/market-data/snapshots".into(), json!({
            "symbol":"TITAN", "venue":"NSE", "interval":"1m", "source":"Synthetic SMA integration test",
            "adjustmentPolicy":"raw", "sessionDate":"2025-12-31", "sessionKind":"regular",
            "instrument":{"tickSize":"0.05","lotSize":1}, "candles":candles,
        })).await?;
        assert_eq!(status, StatusCode::CREATED, "{snapshot}");
        let payload = json!({
            "strategy":SMA, "version":1, "parameters":{"fastPeriod":1,"slowPeriod":2},
            "stocks":[{"symbol":"TITAN","revision":snapshot["revision"]}],
            "from":"2025-12-31","to":"2025-12-31","startingCashPaise":100_000,
            "costs":{"chargePaise":15,"slippagePaise":10}
        });
        // Exercise the legacy pinned path retained for previously saved runs.
        let enqueue_legacy = |payload| async {
            let draft: Launch = serde_json::from_value(payload).unwrap();
            enqueue(&pool, draft, None).await
        };
        let (status, Json(accepted)) =
            enqueue_legacy(payload.clone()).await.map_err(api_context)?;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let id = accepted["id"].as_i64().unwrap();
        assert!(process_one(&pool).await?);
        let path = format!("/api/backtests/{id}");
        let (_, saved) = call("GET", path.clone(), Value::Null).await?;
        assert_eq!(saved["status"], "completed", "{saved}");
        assert_eq!(saved["result"]["coverage"][0]["missing"], 370);
        assert_eq!(saved["result"]["strategy"]["pnlPaise"], 50);
        assert_eq!(saved["result"]["benchmark"]["pnlPaise"], 4290);
        let (_, events) = call("GET", format!("{path}/events"), Value::Null).await?;
        let decisions: Vec<_> = events
            .as_array()
            .unwrap()
            .iter()
            .map(|row| &row["event"]["decision"])
            .collect();
        assert_eq!(
            decisions[0]["reason"],
            "Warming up after backtest start or a gap"
        );
        assert_eq!(decisions[0]["consecutiveCandles"], 1);
        assert_eq!(
            decisions[1]["reason"],
            "First complete lookback establishes the crossover baseline"
        );
        assert_eq!(decisions[1]["fastPaise"], 9900);
        assert_eq!(decisions[1]["slowPaise"], 9950);
        assert!(
            decisions.iter().any(
                |event| event["reason"] == "No crossover that changes this strategy's position"
            )
        );
        assert!(
            decisions
                .iter()
                .any(|event| event["reason"] == "One-minute candle is missing")
        );
        let (_, fills) = call("GET", format!("{path}/events?fills=true"), Value::Null).await?;
        assert_eq!(
            fills[0]["event"]["decision"]["executionCandleTime"],
            1767152880
        );
        assert_eq!(fills[0]["event"]["decision"]["pricePaise"], 10410);
        assert_eq!(fills[1]["event"]["decision"]["cutoff"], true);

        let (status, activity) = call("GET", format!("{path}/activity"), Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{activity}");
        assert_eq!(
            activity,
            json!([{"date":"2025-12-31","symbol":"TITAN","buys":1,"sells":1}])
        );
        let (status, daily) = call("GET", format!("{path}/candles/TITAN"), Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{daily}");
        assert_eq!(
            daily,
            json!([{
                "time":"2025-12-31","open":100.0,"high":105.0,"low":99.0,"close":105.0
            }])
        );
        let (_, session_fills) = call(
            "GET",
            format!("{path}/events?fills=true&session=2025-12-31"),
            Value::Null,
        )
        .await?;
        assert_eq!(session_fills[0], fills[0]);
        assert_eq!(session_fills[1]["event"]["realizedPnlPaise"], 50);
        assert_eq!(
            session_fills[1]["event"]["decision"],
            fills[1]["event"]["decision"]
        );
        let (_, other_session) = call(
            "GET",
            format!("{path}/events?fills=true&session=2025-12-30"),
            Value::Null,
        )
        .await?;
        assert_eq!(other_session, json!([]));

        let (status, again) = call("POST", format!("{path}/rerun"), Value::Null).await?;
        assert_eq!(status, StatusCode::ACCEPTED, "{again}");
        assert_ne!(again["id"], id);
        assert!(process_one(&pool).await?);
        let (_, repeated) = call(
            "GET",
            format!("/api/backtests/{}", again["id"]),
            Value::Null,
        )
        .await?;
        assert_eq!(repeated["inputs"], saved["inputs"]);
        assert_eq!(repeated["result"], saved["result"]);

        // Simulate an upgrade that also retired this strategy version.
        sqlx::query("UPDATE backtests SET build = 'retired', inputs = jsonb_set(inputs, '{version}', '99') WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await?;
        let (status, archived) = call("GET", path.clone(), Value::Null).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(archived["result"], saved["result"]);
        let (status, rejected) = call("POST", format!("{path}/rerun"), Value::Null).await?;
        assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("original backtest build")
        );

        for tariff in ["zerodhaNseCashV1", "growwNseCashV1"] {
            let mut costed = payload.clone();
            costed["costs"]["broker"] = json!({"type":tariff});
            let (status, _) = enqueue_legacy(costed.clone())
                .await
                .err()
                .expect("invalid tariff");
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

            costed["costs"]["chargePaise"] = json!(0);
            let (status, Json(accepted)) = enqueue_legacy(costed).await.map_err(api_context)?;
            assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
            assert!(process_one(&pool).await?);
            let path = format!("/api/backtests/{}", accepted["id"]);
            let (_, run) = call("GET", path.clone(), Value::Null).await?;
            assert_eq!(run["status"], "completed", "{run}");
            assert_eq!(run["inputs"]["costs"]["broker"]["type"], tariff);
            assert!(run["result"]["benchmark"].is_null());
            assert!(run["result"]["wins"].is_null());
            assert_eq!(run["result"]["tradesClosed"], 1);
            let (_, fills) = call(
                "GET",
                format!("{path}/events?fills=true&session=2025-12-31"),
                Value::Null,
            )
            .await?;
            let buy = &fills[0]["event"]["decision"];
            let sell = &fills[1]["event"]["decision"];
            assert!(buy["chargeBreakdown"].is_object());
            assert!(sell["chargeBreakdown"].is_object());
            assert!(fills[1]["event"].get("realizedPnlPaise").is_none());
            let value = |fill: &Value, key: &str| fill[key].as_i64().unwrap();
            let net = value(sell, "pricePaise")
                - value(buy, "pricePaise")
                - value(buy, "chargesPaise")
                - value(sell, "chargesPaise");
            assert_eq!(run["result"]["strategy"]["pnlPaise"], net);

            let (status, again) = call("POST", format!("{path}/rerun"), Value::Null).await?;
            assert_eq!(status, StatusCode::ACCEPTED, "{again}");
            assert!(process_one(&pool).await?);
            let rerun_path = format!("/api/backtests/{}", again["id"]);
            let (_, repeated) = call("GET", rerun_path.clone(), Value::Null).await?;
            assert_eq!(repeated["inputs"]["costs"], run["inputs"]["costs"]);
            assert_eq!(repeated["result"], run["result"]);
            let (_, repeated_fills) = call(
                "GET",
                format!("{rerun_path}/events?fills=true&session=2025-12-31"),
                Value::Null,
            )
            .await?;
            assert_eq!(repeated_fills, fills);
        }
        Ok(())
    }

    async fn check_observation_rerun(pool: &PgPool, original: &Run) -> anyhow::Result<()> {
        let state = State(pool.clone());
        let (status, Json(accepted)) = rerun(state.clone(), Path(original.id))
            .await
            .map_err(api_context)?;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(process_one(pool).await?);
        let id = accepted["id"].as_i64().unwrap();
        assert_ne!(id, original.id);
        let Json(repeated) = read(state, Path(id)).await.map_err(api_context)?;
        assert_eq!(json!(repeated.inputs), json!(original.inputs));
        assert_eq!(repeated.result, original.result);

        let history = |id| {
            events(
                State(pool.clone()),
                Path(id),
                Query(EventPage {
                    after: 0,
                    fills: false,
                    session: None,
                }),
            )
        };
        let Json(saved) = history(original.id).await.map_err(api_context)?;
        let Json(replayed) = history(id).await.map_err(api_context)?;
        assert_eq!(
            saved
                .iter()
                .filter(|row| row.event["kind"] == "fill")
                .count(),
            2
        );
        assert_eq!(json!(replayed), json!(saved));
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn turn_of_the_month_round_trip_pins_observations(pool: PgPool) -> anyhow::Result<()> {
        use crate::snapshot_import::Session;
        use chrono::{Datelike, Days};
        let from = NaiveDate::from_ymd_opt(2025, 1, 31).unwrap();
        let to = from + Days::new(3);
        let open = |date| Session::regular(date).starts_at.timestamp();
        let actual = (0..=3).map(|offset| {
            let date = from + Days::new(offset);
            json!({"sessionDate":date, "kind": if offset == 0 || offset == 3 {"regular"} else {"closed"}})
        }).collect::<Vec<_>>();
        let sessions = [(from, 100), (to, 110)].map(|(date, price)| json!({
            "sessionDate":date,
            "candles":[{"time":open(date),"open":price,"high":price,"low":price,"close":price,"volume":1000}]
        }));
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let response = router.oneshot(Request::post("/api/market-data/snapshots")
            .header("Host", "127.0.0.1:8080")
            .header("Content-Type", "application/json")
            .body(Body::from(json!({
                "symbol":"NIFTYBEES","venue":"NSE","interval":"1m","source":"Synthetic ETF candles",
                "adjustmentPolicy":"raw","sessionKind":"regular","instrument":{"tickSize":"0.05","lotSize":1},
                "calendar":{"source":"Synthetic exchange calendar","days":actual},"sessions":sessions,
            }).to_string()))?).await?;
        assert_eq!(response.status(), StatusCode::CREATED);
        let stored: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 2 * 1024 * 1024).await?)?;
        let published = (0..=31)
            .rev()
            .map(|offset| to - Days::new(offset))
            .filter(|day| day.weekday().number_from_monday() <= 5)
            .collect::<Vec<_>>();
        let turnover: Map<String, Value> = published
            .iter()
            .map(|d| (d.to_string(), json!(100_000_000)))
            .collect();
        let observations = json!({
            "source":"Synthetic integration test",
            "calendars":[{
                "publishedAt":"2025-01-01T00:00:00Z", "through":"2025-03-31",
                "sessions":published.iter().map(|d| json!({"date":d,"shortened":false})).collect::<Vec<_>>(),
            }],
            "turnoverPaise":turnover,
            "actionsVerifiedFrom":from, "actionsVerifiedThrough":to, "splitDates":[], "distributions":[],
        });
        let mut draft: Launch = serde_json::from_value(json!({
            "strategy":"turn_of_the_month","version":1,"parameters":{"exitSession":1},
            "stocks":[{"symbol":"NIFTYBEES","revision":stored["revision"]}],
            "from":from,"to":to,"startingCashPaise":100_000,
            "costs":{"chargePaise":10,"slippagePaise":5},
            "observations":observations,
        }))?;
        // Include one more prior session than needed, and a known session in March's horizon.
        draft.observations["calendars"][0]["sessions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"date":"2025-02-04","shortened":false}));
        let (_, Json(accepted)) = enqueue(&pool, draft.clone(), None)
            .await
            .map_err(api_context)?;
        assert!(process_one(&pool).await?);
        let id = accepted["id"].as_i64().unwrap();
        let run = get_run(&pool, id).await.map_err(api_context)?;
        assert_eq!(run.status, "completed", "{:?}", run.error);
        assert_eq!(run.inputs.observations, draft.observations);
        let result = &run.result.as_ref().unwrap().0;
        assert_eq!(result["tradesClosed"], 1);
        assert_eq!(result["openUnits"], 0);
        assert_eq!(result["strategy"]["pnlPaise"], 8_890);
        assert!(result["benchmark"].is_object());
        assert!(result["calendarControl"].is_object());
        assert_eq!(result["exposureMinutes"], 375);
        check_observation_rerun(&pool, &run).await
    }
    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn breakout_launch_reads_warmup_and_saves_trades(pool: PgPool) -> anyhow::Result<()> {
        use crate::snapshot_import::Session;
        use chrono::{Datelike, Days};
        let first = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let scored = first + Days::new(30);
        let dates = (0..=30)
            .map(|offset| first + Days::new(offset))
            .collect::<Vec<_>>();
        let regular = |day: NaiveDate| day.weekday().number_from_monday() <= 5;
        let calendar = dates
            .iter()
            .map(|date| {
                if regular(*date) {
                    json!({"sessionDate":date, "kind":"regular"})
                } else {
                    json!({"sessionDate":date,"kind":"closed"})
                }
            })
            .collect::<Vec<_>>();
        let sessions = dates
            .iter()
            .filter(|day| regular(**day))
            .map(|&date| {
                let open = Session::regular(date).starts_at.timestamp();
                let candles = (0..375)
                    .map(|minute| {
                        let (price, high, low, volume) = match (date == scored, minute) {
                            (true, 5..=9) => (503, 503, 502, 400),
                            (true, 10..=14) => (503, 510, 499, 400),
                            _ => (500, 502, 498, 200),
                        };
                        json!({"time":open + minute * 60,"open":price,"close":price,
                    "high":high,"low":low,"volume":volume})
                    })
                    .collect::<Vec<_>>();
                json!({"sessionDate":date,"candles":candles})
            })
            .collect::<Vec<_>>();
        let rows: Map<String, Value> = dates
            .iter()
            .filter(|day| regular(**day))
            .map(|date| {
                (
                    date.to_string(),
                    json!({"turnoverPaise":20_000_000_000_u64,"eligible":true,"action":false}),
                )
            })
            .collect();
        let router = crate::app(pool.clone(), crate::auth::Auth::Local);
        let post = |path, body: Value| {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::post(path)
                            .header("Host", "127.0.0.1:8080")
                            .header("Content-Type", "application/json")
                            .body(Body::from(body.to_string()))?,
                    )
                    .await?;
                let status = response.status();
                let response: Value = serde_json::from_slice(
                    &to_bytes(response.into_body(), 2 * 1024 * 1024).await?,
                )?;
                anyhow::Ok((status, response))
            }
        };
        let mut incomplete = sessions.clone();
        incomplete[0]["candles"].as_array_mut().unwrap().pop();
        let imported = |sessions| {
            json!({
                "symbol":"ACC","venue":"NSE","interval":"1m","source":"Synthetic breakout candles",
                "adjustmentPolicy":"raw","sessionKind":"regular",
                "instrument":{"tickSize":"0.05","lotSize":1},
                "calendar":{"source":"Synthetic exchange schedule","days":calendar},"sessions":sessions,
            })
        };
        let (status, result) = post("/api/market-data/snapshots", imported(incomplete)).await?;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        sqlx::query(
            "INSERT INTO instrument_history_assignments
             SELECT s.instrument_id, s.id FROM candle_series s JOIN data_sources d
             ON d.id = s.data_source_id WHERE d.code = 'Synthetic breakout candles'",
        )
        .execute(&pool)
        .await?;
        let launch = json!({
            "strategy":"opening_range_breakout","version":1,"parameters":{"rangeBars":1},
            "stocks":[{"symbol":"ACC"}],
            "from":scored,"to":scored,"startingCashPaise":10_000_000,
            "costs":{"chargePaise":0,"slippagePaise":0},
            "observations":{"source":"Synthetic research inputs","historyFrom":first,"stocks":{"ACC":rows}},
        });
        let (status, gap) = post("/api/backtests", launch.clone()).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{gap}");
        assert!(gap["error"].as_str().unwrap().contains("2025-01-01"));
        let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM backtests")
            .fetch_one(&pool)
            .await?;
        assert_eq!(queued, 0);
        assert_eq!(
            post("/api/market-data/snapshots", imported(sessions))
                .await?
                .0,
            StatusCode::CREATED
        );
        let (status, accepted) = post("/api/backtests", launch).await?;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        assert!(process_one(&pool).await?);
        let run = get_run(&pool, accepted["id"].as_i64().unwrap())
            .await
            .map_err(api_context)?;
        assert_eq!(run.status, "completed", "{:?}", run.error);
        let result = &run.result.as_ref().unwrap().0;
        assert_eq!(result["coverage"][0]["observed"], 375);
        assert_eq!(result["tradesClosed"], 1);
        assert_eq!(result["openUnits"], 0);
        assert!(result["volumeControl"].is_object());
        assert!(result["benchmark"].is_object());
        check_observation_rerun(&pool, &run).await
    }
}
