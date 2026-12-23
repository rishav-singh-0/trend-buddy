mod explorer;
mod native_sma;
mod report;
mod sma;

use std::{collections::BTreeSet, io, time::Duration};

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
use trend_buddy_strategy_core::settings::{SMA, definition};

use crate::snapshot_import::{ErrorBody, api_error, database_error};
use native_sma::NativeCosts;

type ApiError = (StatusCode, Json<ErrorBody>);

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Launch {
    strategy: String,
    version: u32,
    parameters: Map<String, Value>,
    stocks: Vec<Stock>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    observations: Map<String, Value>,
    from: NaiveDate,
    to: NaiveDate,
    starting_cash_paise: u64,
    costs: Costs,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stock {
    symbol: String,
    revision: String,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Costs {
    charge_paise: u64,
    slippage_paise: u64,
}

impl From<Costs> for NativeCosts {
    fn from(costs: Costs) -> Self {
        Self {
            charge_paise: costs.charge_paise,
            slippage_paise: costs.slippage_paise,
            broker: None,
        }
    }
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

struct Simulation {
    result: Value,
    events: Vec<Value>,
}

// The API and persistence are strategy-neutral. Each executable adapter chooses
// how to resolve its version's observations and how to submit its order intents.
struct Adapter {
    strategy: &'static str,
    version: u32,
    prepare: for<'a> fn(
        &'a mut PgConnection,
        &'a Launch,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<Prepared, ApiError>> + Send + 'a>,
    >,
}

type Prepared = Box<dyn FnOnce() -> anyhow::Result<Simulation> + Send>;

const ADAPTERS: &[Adapter] = &[Adapter {
    strategy: SMA,
    version: 1,
    prepare: |conn, request| Box::pin(sma::prepare(conn, request)),
}];

fn adapter(input: &Launch) -> Result<&'static Adapter, ApiError> {
    ADAPTERS
        .iter()
        .find(|item| item.strategy == input.strategy && item.version == input.version)
        .ok_or_else(|| invalid("This strategy version has no backtest adapter"))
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

async fn capabilities() -> Json<Value> {
    Json(json!({
        "versions": ADAPTERS.iter().map(|item| json!({"strategy":item.strategy,"version":item.version})).collect::<Vec<_>>(),
        "maxCostPaise": native_sma::MAX_FIXED_COST_PAISE,
    }))
}

async fn list(State(pool): State<PgPool>) -> Result<Json<Vec<Run>>, ApiError> {
    let runs = sqlx::query_as(
        "SELECT id, created_at, status, inputs, build, result - 'coverage' - 'equity' AS result, error FROM backtests ORDER BY id DESC LIMIT 50",
    ).fetch_all(&pool).await.map_err(database_error)?;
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
    if let Some(session) = page.session.filter(|_| page.fills && run.inputs.strategy == SMA) {
        return explorer::session_fills(&pool, id, session, page.after).await;
    }
    Ok(Json(sqlx::query_as(
        "SELECT seq, event FROM backtest_events
         WHERE run_id = $1 AND seq > $2 AND (NOT $3 OR event->>'kind' = 'fill')
           AND ($4::date IS NULL OR (to_timestamp((event->>'time')::bigint)
                AT TIME ZONE 'Asia/Kolkata')::date = $4)
         ORDER BY seq LIMIT 200",
    ).bind(id).bind(page.after).bind(page.fills).bind(page.session).fetch_all(&pool).await.map_err(database_error)?))
}

async fn launch(
    State(pool): State<PgPool>,
    Json(input): Json<Launch>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    enqueue(&pool, input, None).await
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
    mut input: Launch,
    expected_build: Option<&str>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let adapter = adapter(&input)?;
    let version =
        definition(&input.strategy, input.version).expect("adapters have version definitions");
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
    }
    let build = build().await.map_err(internal)?;
    if expected_build.is_some_and(|expected| expected != build) {
        return Err(api_error(
            StatusCode::CONFLICT,
            "The original backtest build is not available on this deployment",
        ));
    }
    // Resolve pinned inputs again in the worker. This check keeps invalid drafts in setup.
    let mut connection = pool.acquire().await.map_err(database_error)?;
    drop((adapter.prepare)(&mut connection, &input).await?);
    let id: i64 =
        sqlx::query_scalar("INSERT INTO backtests (inputs, build) VALUES ($1, $2) RETURNING id")
            .bind(DbJson(input))
            .bind(build)
            .fetch_one(&mut *connection)
            .await
            .map_err(database_error)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))))
}

pub async fn start_worker(pool: PgPool) -> anyhow::Result<()> {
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
    let input = &run.inputs.0;
    let selected = adapter(input).map_err(api_context)?;
    let mut connection = pool.acquire().await?;
    let prepared = (selected.prepare)(&mut connection, input)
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
        let (status, accepted) = call("POST", "/api/backtests".into(), payload).await?;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let id = accepted["id"].as_i64().unwrap();
        assert!(process_one(&pool).await?);
        let path = format!("/api/backtests/{id}");
        let (_, saved) = call("GET", path.clone(), Value::Null).await?;
        assert_eq!(saved["status"], "completed", "{saved}");
        assert_eq!(saved["result"]["coverage"][0]["missing"], 370);
        assert_eq!(saved["result"]["strategy"]["pnlPaise"], 50);
        assert_eq!(saved["result"]["benchmark"]["pnlPaise"], 4290);
        let (_, fills) = call("GET", format!("{path}/events?fills=true"), Value::Null).await?;
        assert_eq!(
            fills[0]["event"]["decision"]["executionCandleTime"],
            1767152880
        );
        assert_eq!(fills[0]["event"]["decision"]["pricePaise"], 10410);
        assert_eq!(fills[1]["event"]["decision"]["cutoff"], true);

        let (status, activity) = call("GET", format!("{path}/activity"), Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{activity}");
        assert_eq!(activity, json!([{"date":"2025-12-31","symbol":"TITAN","buys":1,"sells":1}]));
        let (status, daily) = call("GET", format!("{path}/candles/TITAN"), Value::Null).await?;
        assert_eq!(status, StatusCode::OK, "{daily}");
        assert_eq!(daily, json!([{
            "time":"2025-12-31","open":100.0,"high":105.0,"low":99.0,"close":105.0
        }]));
        let (_, session_fills) = call("GET", format!("{path}/events?fills=true&session=2025-12-31"), Value::Null).await?;
        assert_eq!(session_fills[0], fills[0]);
        assert_eq!(session_fills[1]["event"]["realizedPnlPaise"], 50);
        assert_eq!(session_fills[1]["event"]["decision"], fills[1]["event"]["decision"]);
        let (_, other_session) = call("GET", format!("{path}/events?fills=true&session=2025-12-30"), Value::Null).await?;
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
        assert_eq!(repeated["result"], saved["result"]);
        Ok(())
    }
}
