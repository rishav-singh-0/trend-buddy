use std::collections::BTreeSet;
use std::convert::Infallible;
use std::io::{self, Write};
use std::ops::Range;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, ensure};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use futures_util::{Stream, StreamExt, stream};
use nautilus_model::identifiers::{InstrumentId, Symbol, Venue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection, PgPool, types::Json as SqlJson};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::auth::SessionLease;
use crate::compiled_replay::{self, ArtifactIssue, CompiledBuild, WORKER_CHECKSUM_ENV};
use crate::market_data::{self, StoredCandle};
use crate::replay_engine::{
    INITIAL_CASH_PAISE, OpeningFramePlacement, ReplayBroker, ReplayCandle, ReplayConfig,
    ReplayCosts, ReplayFrame, run_replay, run_scheduled_replay, run_scheduled_replay_with_costs,
    run_stock_pool, run_stock_pool_with_costs, validate_schedule,
};

use crate::snapshot_import::{self, ApiError, api_error};

pub(crate) const STRATEGY: &str = "infosys-sma-cross-v1";
// Bump when the runner, execution dependencies, or input decoding change replay behavior.
const ENGINE_VERSION: i16 = 1;
const SCHEDULED_ENGINE_VERSION: i16 = 2;
const LEGACY_STOCK_POOL_ENGINE_VERSION: i16 = 3;
const STOCK_POOL_ENGINE_VERSION: i16 = 4;
const COSTED_ENGINE_VERSION: i16 = 5;
const BROKER_ENGINE_VERSION: i16 = 6;
const COST_PROFILE_MODEL: &str = "fixed-charge-adverse-slippage-v1";
const CUSTOM_COST_PROFILE_MODEL: &str = "custom-side-charge-v1";
const ZERODHA_COST_PROFILE_MODEL: &str = "zerodha-nse-cash-v1";
const GROWW_COST_PROFILE_MODEL: &str = "groww-nse-cash-v1";
const BUILT_IN_COST_PROFILES: [(i64, &str, ReplayBroker); 2] = [
    (
        -1,
        "Zerodha NSE Cash & Carry",
        ReplayBroker::ZerodhaNseCashV1,
    ),
    (-2, "Groww NSE Cash Equity", ReplayBroker::GrowwNseCashV1),
];
const REGULAR_SESSION_ID: &str = "nse-declared-regular-session-v1";
const WRITER_LOCK: i64 = 741692584;
const INDIA_OFFSET: FixedOffset = FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
const WORKER_TIMEOUT: Duration = Duration::from_secs(30);

// The outer joins keep the run and its committed frames readable if its inputs are unavailable.
const SAVED_RUNS: &str = "
    SELECT run.*, encode(revision.content_hash, 'hex') AS revision, instrument.symbol,
           venue.code AS venue, instrument.currency, instrument.asset_class, series.interval_code AS interval,
           source.code AS source, series.adjustment_policy, series.price_scale, series.quantity_scale,
           COALESCE(coverage.starts_at <= run.start_time AND coverage.ends_at >= run.end_time, false)
               AND EXISTS (
                   SELECT FROM historical_candles candle
                   WHERE candle.snapshot_revision_id = run.snapshot_revision_id
                     AND candle.series_id = run.series_id
                     AND candle.starts_at >= run.start_time AND candle.starts_at < run.end_time
               ) AS has_saved_candles
    FROM replay_runs run
    LEFT JOIN snapshot_revisions revision ON revision.id = run.snapshot_revision_id
    LEFT JOIN snapshot_series coverage
        ON coverage.snapshot_revision_id = run.snapshot_revision_id AND coverage.series_id = run.series_id
    LEFT JOIN candle_series series ON series.id = run.series_id
    LEFT JOIN instruments instrument ON instrument.id = series.instrument_id
    LEFT JOIN venues venue ON venue.id = instrument.venue_id
    LEFT JOIN data_sources source ON source.id = series.data_source_id";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CostProfileIdentity {
    id: i64,
    name: String,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    broker: Option<ReplayBroker>,
}

impl CostProfileIdentity {
    fn model(broker: Option<ReplayBroker>) -> &'static str {
        match broker {
            None => COST_PROFILE_MODEL,
            Some(ReplayBroker::Custom { .. }) => CUSTOM_COST_PROFILE_MODEL,
            Some(ReplayBroker::ZerodhaNseCashV1) => ZERODHA_COST_PROFILE_MODEL,
            Some(ReplayBroker::GrowwNseCashV1) => GROWW_COST_PROFILE_MODEL,
        }
    }

    fn engine_version(&self) -> i16 {
        if self.broker.is_some() {
            BROKER_ENGINE_VERSION
        } else {
            COSTED_ENGINE_VERSION
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CostProfile {
    id: i64,
    name: String,
    model: String,
    #[serde(flatten)]
    costs: ReplayCosts,
}

impl CostProfile {
    fn new(identity: CostProfileIdentity, costs: ReplayCosts) -> Self {
        Self {
            id: identity.id,
            name: identity.name,
            model: identity.model,
            costs,
        }
    }

    fn identity(&self) -> CostProfileIdentity {
        CostProfileIdentity {
            id: self.id,
            name: self.name.clone(),
            model: self.model.clone(),
            broker: self.costs.broker,
        }
    }

    fn built_in((id, name, broker): (i64, &str, ReplayBroker)) -> Self {
        Self {
            id,
            name: name.to_owned(),
            model: CostProfileIdentity::model(Some(broker)).to_owned(),
            costs: ReplayCosts {
                broker: Some(broker),
                ..ReplayCosts::default()
            },
        }
    }
}

#[derive(FromRow)]
struct StoredCostProfile {
    id: i64,
    name: String,
    charge_paise: i64,
    slippage_paise: i64,
    buy_charge_paise: Option<i64>,
    sell_charge_paise: Option<i64>,
}

impl From<StoredCostProfile> for CostProfile {
    fn from(stored: StoredCostProfile) -> Self {
        let broker = stored
            .buy_charge_paise
            .zip(stored.sell_charge_paise)
            .map(|(buy, sell)| ReplayBroker::Custom {
                buy_charge_paise: buy as u64,
                sell_charge_paise: sell as u64,
            });
        Self {
            id: stored.id,
            name: stored.name,
            model: CostProfileIdentity::model(broker).to_owned(),
            costs: ReplayCosts {
                charge_paise: stored.charge_paise as u64,
                slippage_paise: stored.slippage_paise as u64,
                broker,
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewCostProfile {
    name: String,
    charge_paise: Option<u64>,
    buy_charge_paise: Option<u64>,
    sell_charge_paise: Option<u64>,
    slippage_paise: u64,
}

#[derive(FromRow)]
struct Run {
    id: i64,
    snapshot_revision_id: i64,
    series_id: i64,
    start_time: DateTime<Utc>,
    end_time: DateTime<Utc>,
    strategy: String,
    fast_period: i16,
    slow_period: i16,
    initial_cash_paise: i64,
    charge_paise: i64,
    slippage_paise: i64,
    total_steps: i16,
    cursor: i16,
    engine_version: Option<i16>,
    candle_fingerprint: Option<Vec<u8>>,
    calendar_id: Option<String>,
    session_windows: Option<SqlJson<Vec<Range<i64>>>>,
    observed_count: Option<i16>,
    stock_pool: Option<SqlJson<Vec<PinnedStock>>>,
    cost_profile: Option<SqlJson<CostProfileIdentity>>,
    compiled_build: Option<SqlJson<CompiledBuild>>,
    revision: Option<String>,
    symbol: Option<String>,
    venue: Option<String>,
    currency: Option<String>,
    asset_class: Option<String>,
    interval: Option<String>,
    source: Option<String>,
    adjustment_policy: Option<String>,
    price_scale: Option<i16>,
    quantity_scale: Option<i16>,
    has_saved_candles: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunSummary {
    id: i64,
    strategy: String,
    revision: Option<String>,
    symbol: Option<String>,
    venue: Option<String>,
    currency: Option<String>,
    interval: Option<String>,
    source: Option<String>,
    adjustment_policy: Option<String>,
    series_id: i64,
    session_date: NaiveDate,
    end_session_date: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    calendar_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observed_count: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stock_pool: Option<Vec<StockCoverage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_profile: Option<CostProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compiled_build: Option<CompiledBuild>,
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_version: Option<i16>,
    start_time: DateTime<Utc>,
    end_time: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_issue: Option<&'static str>,
    status: &'static str,
    cursor: i16,
    total_steps: i16,
    config: ReplayConfig,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunView {
    #[serde(flatten)]
    summary: RunSummary,
    initial_cash_paise: i64,
    cash_paise: u64,
    spendable_cash_paise: u64,
    equity_paise: u64,
    shares: u64,
    charge_paise: i64,
    slippage_paise: i64,
    frames: Vec<ReplayFrame>,
}

impl Run {
    fn config(&self) -> ReplayConfig {
        ReplayConfig {
            fast_period: self.fast_period as usize,
            slow_period: self.slow_period as usize,
        }
    }

    fn costs(&self) -> ReplayCosts {
        ReplayCosts {
            charge_paise: self.charge_paise as u64,
            slippage_paise: self.slippage_paise as u64,
            broker: self
                .cost_profile
                .as_ref()
                .and_then(|profile| profile.broker),
        }
    }

    fn cost_profile(&self) -> Option<CostProfile> {
        self.cost_profile
            .as_ref()
            .map(|profile| CostProfile::new(profile.0.clone(), self.costs()))
    }

    fn metadata_issue(&self) -> Option<ResumeIssue> {
        if self.cursor == self.total_steps {
            return None;
        }
        let engine_version = self.engine_version.unwrap_or(ENGINE_VERSION);
        let compatible_engine = if let Some(profile) = &self.cost_profile {
            engine_version == profile.engine_version()
        } else if self.stock_pool.is_some() {
            matches!(
                engine_version,
                LEGACY_STOCK_POOL_ENGINE_VERSION | STOCK_POOL_ENGINE_VERSION
            )
        } else if self.session_windows.is_some() {
            engine_version == SCHEDULED_ENGINE_VERSION
        } else {
            engine_version == ENGINE_VERSION
        };
        let valid_costs = match &self.cost_profile {
            Some(profile) => {
                profile.model == CostProfileIdentity::model(profile.broker)
                    && self.costs() != ReplayCosts::default()
                    && self.costs().validate().is_ok()
            }
            None => self.costs() == ReplayCosts::default(),
        };
        if !compatible_engine
            || self.strategy != STRATEGY
            || u64::try_from(self.initial_cash_paise) != Ok(INITIAL_CASH_PAISE)
            || !valid_costs
        {
            return Some(ResumeIssue::IncompatibleEngine);
        }
        if !self.has_saved_candles || self.revision.is_none() || self.price_scale.is_none() {
            return Some(ResumeIssue::UnavailableCandles);
        }
        if self
            .symbol
            .as_deref()
            .and_then(|symbol| equity_id(symbol).ok())
            .is_none()
            || self.asset_class.as_deref() != Some("equity")
            || self.venue.as_deref() != Some("NSE")
            || self.interval.as_deref() != Some("1m")
            || self.quantity_scale != Some(0)
            || self.currency.as_deref() != Some("INR")
        {
            return Some(ResumeIssue::IncompatibleCandles);
        }
        None
    }

    fn summary(&self, issue: Option<ResumeIssue>) -> RunSummary {
        RunSummary {
            id: self.id,
            strategy: self.strategy.clone(),
            revision: self.revision.clone(),
            symbol: self.symbol.clone(),
            venue: self.venue.clone(),
            currency: self.currency.clone(),
            interval: self.interval.clone(),
            source: self.source.clone(),
            adjustment_policy: self.adjustment_policy.clone(),
            series_id: self.series_id,
            session_date: self.start_time.with_timezone(&INDIA_OFFSET).date_naive(),
            end_session_date: self.end_time.with_timezone(&INDIA_OFFSET).date_naive(),
            calendar_id: self.calendar_id.clone(),
            observed_count: self
                .stock_pool
                .is_none()
                .then_some(self.observed_count)
                .flatten(),
            stock_pool: self
                .stock_pool
                .as_ref()
                .map(|pool| pool.0.iter().map(|stock| stock.coverage.clone()).collect()),
            cost_profile: self.cost_profile(),
            compiled_build: self.compiled_build.as_ref().map(|build| build.0.clone()),
            engine_version: self.engine_version,
            start_time: self.start_time,
            end_time: self.end_time,
            resume_issue: issue.map(ResumeIssue::message),
            status: status(self.cursor, self.total_steps),
            cursor: self.cursor,
            total_steps: self.total_steps,
            config: self.config(),
        }
    }
}

fn status(cursor: i16, total_steps: i16) -> &'static str {
    if cursor == total_steps {
        "completed"
    } else if cursor == 0 {
        "ready"
    } else {
        "running"
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Step,
    Finish,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Advance {
    action: Action,
    expected_cursor: Option<i16>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerCommand {
    run_id: i64,
    action: Action,
    expected_cursor: i16,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum WorkerResult {
    Committed { cursor: i16 },
    Busy,
    Stale,
    Missing,
    Blocked { issue: ResumeIssue },
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ResumeIssue {
    IncompatibleEngine,
    UnavailableCandles,
    IncompatibleCandles,
    ChangedCandles,
    ChangedPrefix,
    Artifact(ArtifactIssue),
}

impl ResumeIssue {
    fn message(self) -> &'static str {
        match self {
            Self::Artifact(issue) => issue.message(),
            Self::IncompatibleEngine => {
                "Use an application version with a compatible replay engine, strategy, and execution settings to resume."
            }
            Self::UnavailableCandles => {
                "Restore the saved candle series and snapshot revision for this replay's bounds to resume."
            }
            Self::IncompatibleCandles => {
                "Use a compatible replay engine for this saved candle series and date range."
            }
            Self::ChangedCandles => {
                "The saved candles or trading calendar changed within this replay's bounds. Restore the original inputs to resume."
            }
            Self::ChangedPrefix => {
                "The saved inputs or replay engine produce different results from the committed progress. Restore the original inputs and a compatible engine to resume."
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartReplay {
    strategy_version: Option<String>,
    worker_checksum: Option<String>,
    fast_period: usize,
    slow_period: usize,
    selection: Option<Selection>,
    pool: Option<PoolSelection>,
    cost_profile_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    symbol: String,
    session_date: String,
    end_session_date: Option<String>,
    revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PoolSelection {
    session_date: String,
    end_session_date: Option<String>,
    stocks: Vec<StockSelection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StockSelection {
    symbol: String,
    revision: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct StockCoverage {
    symbol: String,
    revision: String,
    source: String,
    adjustment_policy: String,
    observed_count: i16,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct PinnedStock {
    coverage: StockCoverage,
    revision_id: i64,
    series_id: i64,
    price_scale: i16,
    fingerprint: [u8; 32],
}

struct ReplayInput {
    revision_id: i64,
    series_id: i64,
    price_scale: i16,
    symbol: String,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    calendar_id: Option<String>,
    declared_calendar: Option<String>,
    source: String,
    adjustment_policy: String,
    windows: Vec<Range<i64>>,
}

async fn resolve_input(
    connection: &mut PgConnection,
    selection: Selection,
) -> Result<ReplayInput, ApiError> {
    let date = snapshot_import::parse_session_date(&selection.session_date)?;
    let end_date = selection
        .end_session_date
        .as_deref()
        .map(snapshot_import::parse_session_date)
        .transpose()?
        .unwrap_or(date);
    let (stored, session) = snapshot_import::resolve(connection, &selection.revision, Some(date))
        .await
        .map_err(|error| {
            if error.0 == StatusCode::NOT_FOUND {
                api_error(
                    StatusCode::NOT_FOUND,
                    "Choose an available snapshot revision that covers the selected NSE session and contains one equity candle series",
                )
            } else {
                error
            }
        })?;
    if selection.symbol != stored.metadata.symbol {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose the symbol shown for this snapshot revision in Market Data",
        ));
    }
    if stored.metadata.currency != "INR" || equity_id(&stored.metadata.symbol).is_err() {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose an NSE equity snapshot priced in INR",
        ));
    }
    let declared_calendar = stored.range.as_ref().map(|range| range.calendar_id.clone());
    let (end, calendar_id, windows) = if end_date == date {
        let regular = snapshot_import::Session::regular(date);
        if session.starts_at != regular.starts_at || session.ends_at != regular.ends_at {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Choose a snapshot with a full regular NSE equity session priced in INR",
            ));
        }
        (
            session.ends_at,
            None,
            vec![session.starts_at.timestamp()..session.ends_at.timestamp()],
        )
    } else {
        let (days, end) = stored.range_bounds(&session, end_date)?;
        let windows: Vec<_> = days
            .iter()
            .filter_map(|day| Some(day.starts_at?.timestamp()..day.ends_at?.timestamp()))
            .collect();
        (end, declared_calendar.clone(), windows)
    };
    Ok(ReplayInput {
        revision_id: stored.revision_id,
        series_id: stored.series_id,
        price_scale: stored.metadata.price_scale,
        symbol: stored.metadata.symbol,
        start: session.starts_at,
        end,
        calendar_id,
        declared_calendar,
        source: stored.metadata.source,
        adjustment_policy: stored.metadata.adjustment_policy,
        windows,
    })
}

impl ReplayInput {
    fn pool_calendar(&self) -> &str {
        self.declared_calendar
            .as_deref()
            .unwrap_or(REGULAR_SESSION_ID)
    }
}

async fn resolve_pool_inputs(
    connection: &mut PgConnection,
    pool: PoolSelection,
) -> Result<Vec<(ReplayInput, String)>, ApiError> {
    let mut symbols = BTreeSet::new();
    if pool.stocks.len() < 2
        || pool
            .stocks
            .iter()
            .any(|stock| !symbols.insert(&stock.symbol))
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose one snapshot revision for each of at least two distinct stocks",
        ));
    }
    let mut inputs = Vec::with_capacity(pool.stocks.len());
    for stock in pool.stocks {
        let revision = stock.revision.to_ascii_lowercase();
        let input = resolve_input(
            connection,
            Selection {
                symbol: stock.symbol,
                session_date: pool.session_date.clone(),
                end_session_date: pool.end_session_date.clone(),
                revision: revision.clone(),
            },
        )
        .await?;
        inputs.push((input, revision));
    }
    let (first, _) = &inputs[0];
    if inputs
        .iter()
        .any(|(input, _)| input.windows != first.windows)
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose snapshot revisions with the same selected NSE session windows",
        ));
    }
    Ok(inputs)
}

fn pin_stock(
    input: &ReplayInput,
    revision: String,
    rows: &[StoredCandle],
) -> anyhow::Result<PinnedStock> {
    Ok(PinnedStock {
        coverage: StockCoverage {
            symbol: input.symbol.clone(),
            revision,
            source: input.source.clone(),
            adjustment_policy: input.adjustment_policy.clone(),
            observed_count: i16::try_from(rows.len())?,
        },
        revision_id: input.revision_id,
        series_id: input.series_id,
        price_scale: input.price_scale,
        fingerprint: candle_fingerprint(
            rows,
            &input.symbol,
            input.price_scale,
            input.start,
            input.end,
            Some((input.pool_calendar(), &input.windows)),
        ),
    })
}

fn pool_fingerprint(stocks: &[PinnedStock]) -> anyhow::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"trend-buddy/replay-candles/v3\0");
    hash.update(serde_json::to_vec(stocks)?);
    Ok(hash.finalize().into())
}

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/replays", get(latest).post(create))
        .route("/replays/history", get(history))
        .route("/replays/compiled-builds", get(compiled_builds))
        .route(
            "/replays/cost-profiles",
            get(cost_profiles).post(create_cost_profile),
        )
        .route("/replays/{id}", get(read))
        .route("/replays/{id}/advance", post(advance))
        .route("/replays/{id}/events", get(events))
        .with_state(pool)
}

async fn latest(State(pool): State<PgPool>) -> Result<Json<RunView>, ApiError> {
    let run = sqlx::query_as::<_, Run>(&format!("{SAVED_RUNS} ORDER BY run.id DESC LIMIT 1"))
        .fetch_optional(&pool)
        .await
        .map_err(database_error)?
        .ok_or_else(run_missing)?;
    view(&pool, run).await
}

async fn history(State(pool): State<PgPool>) -> Result<Json<Vec<RunSummary>>, ApiError> {
    let runs = sqlx::query_as::<_, Run>(&format!("{SAVED_RUNS} ORDER BY run.id DESC LIMIT 50"))
        .fetch_all(&pool)
        .await
        .map_err(database_error)?;
    let mut summaries = Vec::with_capacity(runs.len());
    let mut connection = pool.acquire().await.map_err(database_error)?;
    for run in runs {
        let issue = resume_issue(&mut connection, &run)
            .await
            .map_err(database_error)?;
        summaries.push(run.summary(issue));
    }
    Ok(Json(summaries))
}

async fn compiled_builds(
    State(pool): State<PgPool>,
    current: Option<Extension<CompiledBuild>>,
) -> Result<Json<Vec<CompiledBuild>>, ApiError> {
    let Some(Extension(build)) = current else {
        return Ok(Json(Vec::new()));
    };
    let mut connection = pool.acquire().await.map_err(database_error)?;
    let issue = build
        .issue(&mut connection, STRATEGY)
        .await
        .map_err(database_error)?;
    Ok(Json(if issue.is_none() {
        vec![build]
    } else {
        Vec::new()
    }))
}

async fn cost_profiles(State(pool): State<PgPool>) -> Result<Json<Vec<CostProfile>>, ApiError> {
    let profiles = sqlx::query_as::<_, StoredCostProfile>(
        "SELECT id, name, charge_paise, slippage_paise, buy_charge_paise, sell_charge_paise
         FROM replay_cost_profiles ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .map_err(database_error)?;
    Ok(Json(
        BUILT_IN_COST_PROFILES
            .into_iter()
            .map(CostProfile::built_in)
            .chain(profiles.into_iter().map(CostProfile::from))
            .collect(),
    ))
}

async fn create_cost_profile(
    State(pool): State<PgPool>,
    payload: Result<Json<NewCostProfile>, JsonRejection>,
) -> Result<(StatusCode, Json<CostProfile>), ApiError> {
    let Json(request) = payload.map_err(|error| api_error(error.status(), error.body_text()))?;
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a profile name of 1 to 80 characters",
        ));
    }
    let (charge_paise, broker) = match (
        request.charge_paise,
        request.buy_charge_paise,
        request.sell_charge_paise,
    ) {
        (Some(charge), None, None) => (charge, None),
        (None, Some(buy), Some(sell)) => (
            0,
            Some(ReplayBroker::Custom {
                buy_charge_paise: buy,
                sell_charge_paise: sell,
            }),
        ),
        _ => {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Enter either a flat charge or both a buy and a sell charge",
            ));
        }
    };
    let costs = ReplayCosts {
        charge_paise,
        slippage_paise: request.slippage_paise,
        broker,
    };
    costs
        .validate()
        .map_err(|error| api_error(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    if costs.slippage_paise == 0
        && costs.charge_paise == 0
        && request.buy_charge_paise.unwrap_or(0) == 0
        && request.sell_charge_paise.unwrap_or(0) == 0
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a positive charge or slippage for a cost profile",
        ));
    }
    let profile = sqlx::query_as::<_, StoredCostProfile>(
        "INSERT INTO replay_cost_profiles (name, charge_paise, slippage_paise, buy_charge_paise, sell_charge_paise)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (name) DO NOTHING
         RETURNING id, name, charge_paise, slippage_paise, buy_charge_paise, sell_charge_paise",
    )
    .bind(name)
    .bind(costs.charge_paise as i64)
    .bind(costs.slippage_paise as i64)
    .bind(request.buy_charge_paise.map(|charge| charge as i64))
    .bind(request.sell_charge_paise.map(|charge| charge as i64))
    .fetch_optional(&pool)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        api_error(
            StatusCode::CONFLICT,
            "A simulation cost profile already uses that name",
        )
    })?;
    Ok((StatusCode::CREATED, Json(profile.into())))
}

async fn create(
    State(pool): State<PgPool>,
    current: Option<Extension<CompiledBuild>>,
    payload: Result<Option<Json<StartReplay>>, JsonRejection>,
) -> Result<Json<RunView>, ApiError> {
    let request = payload.map_err(|error| api_error(error.status(), error.body_text()))?;
    let mut transaction = pool.begin().await.map_err(database_error)?;
    if !try_lock_writer(&mut transaction)
        .await
        .map_err(database_error)?
    {
        return Err(busy());
    }

    let existing =
        sqlx::query_as::<_, Run>(&format!("{SAVED_RUNS} WHERE run.cursor < run.total_steps"))
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?;
    if request.is_none()
        && let Some(run) = existing
    {
        transaction.commit().await.map_err(database_error)?;
        return view(&pool, run).await;
    }

    let Json(request) = request.ok_or_else(selection_required)?;
    let selected = request.worker_checksum.as_deref();
    let requested_version = request.strategy_version.as_deref();
    let build = current.as_ref().map(|Extension(build)| build);
    let selected_build = existing
        .as_ref()
        .map_or(build, |run| run.compiled_build.as_deref());
    if requested_version.is_some_and(|version| version != STRATEGY)
        || selected.is_some_and(|checksum| {
            selected_build.is_none_or(|build| build.worker_checksum != checksum)
        })
    {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The selected compiled build is unavailable. Choose an available build in Backtest setup.",
        ));
    }

    let config = ReplayConfig {
        fast_period: request.fast_period,
        slow_period: request.slow_period,
    };
    let selection = request.selection;
    let pool_selection = request.pool;
    let profile_id = request.cost_profile_id;
    if selection.is_some() && pool_selection.is_some() {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose either a single stock or a stock pool",
        ));
    }
    let profile = if let Some(run) = &existing {
        let profile = run.cost_profile();
        if profile_id != profile.as_ref().map(|profile| profile.id) {
            return Err(active_mismatch());
        }
        profile
    } else if let Some(id) = profile_id {
        if let Some(preset) = BUILT_IN_COST_PROFILES
            .into_iter()
            .find(|(preset_id, _, _)| *preset_id == id)
        {
            Some(CostProfile::built_in(preset))
        } else {
            let stored = sqlx::query_as::<_, StoredCostProfile>(
                "SELECT id, name, charge_paise, slippage_paise, buy_charge_paise, sell_charge_paise
             FROM replay_cost_profiles WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(database_error)?
            .ok_or_else(|| {
                api_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Choose a saved named simulation cost profile for a costed replay",
                )
            })?;
            Some(CostProfile::from(stored))
        }
    } else {
        None
    };
    let costs = profile
        .as_ref()
        .map_or_else(ReplayCosts::default, |profile| profile.costs);
    let pool_inputs = if let Some(selection) = pool_selection {
        resolve_pool_inputs(&mut transaction, selection).await?
    } else {
        Vec::new()
    };
    let single_input;
    let input = if let Some((first, _)) = pool_inputs.first() {
        first
    } else {
        let selection = selection.ok_or_else(selection_required)?;
        single_input = resolve_input(&mut transaction, selection).await?;
        &single_input
    };
    let total_steps = i16::try_from(
        input
            .windows
            .iter()
            .map(|window| (window.end - window.start) / 60)
            .sum::<i64>(),
    )
    .map_err(internal_error)?;
    config.validate(total_steps as usize).map_err(|_| {
        api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Lookbacks must satisfy 0 < fast < slow <= the replay length in minutes",
        )
    })?;

    let calendar_id = if pool_inputs.is_empty() {
        input.calendar_id.as_deref()
    } else {
        Some(input.pool_calendar())
    };
    let mut pins = Vec::new();
    for (stock, revision) in &pool_inputs {
        let rows = market_data::read_candles(
            &mut transaction,
            stock.revision_id,
            stock.series_id,
            stock.start,
            stock.end,
        )
        .await
        .map_err(database_error)?;
        let pin = pin_stock(stock, revision.clone(), &rows).map_err(internal_error)?;
        validate_stock_candles(rows, stock, config, costs)?;
        pins.push(pin);
    }

    let id = if let Some(run) = existing {
        if run.strategy != STRATEGY
            || config != run.config()
            || input.revision_id != run.snapshot_revision_id
            || input.series_id != run.series_id
            || input.start != run.start_time
            || input.end != run.end_time
            || calendar_id != run.calendar_id.as_deref()
            || run
                .stock_pool
                .as_ref()
                .map_or(!pins.is_empty(), |pool| pool.0 != pins)
            || run
                .session_windows
                .as_ref()
                .is_some_and(|windows| windows.0 != input.windows)
        {
            return Err(active_mismatch());
        }
        run.id
    } else {
        if let Some(build) = build
            && let Some(issue) = build
                .issue(&mut transaction, STRATEGY)
                .await
                .map_err(database_error)?
        {
            return Err(api_error(StatusCode::CONFLICT, issue.message()));
        }
        let (fingerprint, observed_count, engine_version) = if let Some(primary) = pins.first() {
            (
                pool_fingerprint(&pins).map_err(internal_error)?,
                primary.coverage.observed_count,
                STOCK_POOL_ENGINE_VERSION,
            )
        } else {
            let rows = market_data::read_candles(
                &mut transaction,
                input.revision_id,
                input.series_id,
                input.start,
                input.end,
            )
            .await
            .map_err(database_error)?;
            let fingerprint = candle_fingerprint(
                &rows,
                &input.symbol,
                input.price_scale,
                input.start,
                input.end,
                calendar_id.map(|calendar| (calendar, input.windows.as_slice())),
            );
            let observed_count = i16::try_from(rows.len()).map_err(internal_error)?;
            validate_stock_candles(rows, input, config, costs)?;
            (
                fingerprint,
                observed_count,
                if calendar_id.is_some() {
                    SCHEDULED_ENGINE_VERSION
                } else {
                    ENGINE_VERSION
                },
            )
        };
        let profile_identity = profile.as_ref().map(CostProfile::identity);
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO replay_runs (
                snapshot_revision_id, series_id, start_time, end_time, strategy,
                fast_period, slow_period, initial_cash_paise, charge_paise, slippage_paise, total_steps,
                engine_version, candle_fingerprint, calendar_id, session_windows, observed_count, stock_pool, cost_profile, compiled_build
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)
             RETURNING id",
        )
        .bind(input.revision_id)
        .bind(input.series_id)
        .bind(input.start)
        .bind(input.end)
        .bind(STRATEGY)
        .bind(i16::try_from(config.fast_period).map_err(internal_error)?)
        .bind(i16::try_from(config.slow_period).map_err(internal_error)?)
        .bind(i64::try_from(INITIAL_CASH_PAISE).map_err(internal_error)?)
        .bind(costs.charge_paise as i64)
        .bind(costs.slippage_paise as i64)
        .bind(total_steps)
        .bind(profile_identity.as_ref().map_or(engine_version, CostProfileIdentity::engine_version))
        .bind(fingerprint.as_slice())
        .bind(calendar_id)
        .bind(calendar_id.map(|_| SqlJson(&input.windows)))
        .bind(calendar_id.map(|_| observed_count))
        .bind((!pins.is_empty()).then_some(SqlJson(&pins)))
        .bind(profile_identity.as_ref().map(SqlJson))
        .bind(build.map(SqlJson))
        .fetch_one(&mut *transaction)
        .await
        .map_err(database_error)?
    };
    transaction.commit().await.map_err(database_error)?;
    view(&pool, load_run(&pool, id).await?).await
}

fn validate_stock_candles(
    rows: Vec<StoredCandle>,
    input: &ReplayInput,
    config: ReplayConfig,
    costs: ReplayCosts,
) -> Result<(), ApiError> {
    if rows.is_empty() {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "The {} revision has no candles in the selected range. Choose another range or revision",
                input.symbol
            ),
        ));
    }
    replay_candles(rows, input.price_scale)
        .and_then(|candles| {
            validate_schedule(&candles, &input.windows, config)?;
            costs.validate_candles(&candles)
        })
        .map_err(|error| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!(
                    "{}: {error}. Choose another snapshot revision, session or cost profile",
                    input.symbol
                ),
            )
        })
}

async fn read(State(pool): State<PgPool>, Path(id): Path<i64>) -> Result<Json<RunView>, ApiError> {
    let run = load_run(&pool, id).await?;
    view(&pool, run).await
}

#[derive(Serialize)]
struct Progress {
    cursor: i16,
    status: &'static str,
}

async fn events(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
    lease: Option<Extension<SessionLease>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let run = load_run(&pool, id).await?;
    let events = stream::unfold((pool, None), move |(pool, previous)| async move {
        let cursor = if let Some(previous) = previous {
            if previous == run.total_steps {
                return std::future::pending().await;
            }
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                match sqlx::query_scalar::<_, i16>("SELECT cursor FROM replay_runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&pool)
                    .await
                {
                    Ok(cursor) if cursor == previous => continue,
                    Ok(cursor) => break cursor,
                    Err(error) => {
                        eprintln!("Could not read replay progress: {error}");
                        return None;
                    }
                }
            }
        } else {
            run.cursor
        };
        let progress = Progress {
            cursor,
            status: status(cursor, run.total_steps),
        };
        let event = Event::default()
            .event("progress")
            .id(cursor.to_string())
            .json_data(progress)
            .expect("Replay progress serializes as JSON");
        Some((Ok(event), (pool, Some(cursor))))
    });
    let session_end = async move {
        if let Some(Extension(lease)) = lease {
            lease.invalidated().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    Ok(Sse::new(events.take_until(session_end)).keep_alive(KeepAlive::default()))
}

async fn advance(
    State(pool): State<PgPool>,
    current: Option<Extension<CompiledBuild>>,
    Path(id): Path<i64>,
    Json(request): Json<Advance>,
) -> Result<Json<RunView>, ApiError> {
    let run = load_run(&pool, id).await?;
    if run.cursor == run.total_steps {
        return view(&pool, run).await;
    }
    let expected_cursor = request.expected_cursor.unwrap_or(run.cursor);
    let command = WorkerCommand {
        run_id: id,
        action: request.action,
        expected_cursor,
    };
    let current = current.as_ref().map(|Extension(build)| build);
    match tokio::time::timeout(WORKER_TIMEOUT, invoke_worker(&pool, &run, current, command)).await {
        Ok(Ok(WorkerResult::Committed { cursor })) => {
            let run = load_run(&pool, id).await?;
            if run.cursor < cursor {
                return Err(internal_error("Worker reported an uncommitted cursor"));
            }
            view(&pool, run).await
        }
        Ok(Ok(WorkerResult::Busy)) => Err(busy()),
        Ok(Ok(WorkerResult::Stale)) => Err(api_error(
            StatusCode::CONFLICT,
            "The replay has advanced. Reload its committed progress.",
        )),
        Ok(Ok(WorkerResult::Missing)) => Err(run_missing()),
        Ok(Ok(WorkerResult::Blocked { issue })) => {
            Err(api_error(StatusCode::CONFLICT, issue.message()))
        }
        Ok(Ok(WorkerResult::Failed)) => Err(api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Replay worker could not advance the run",
        )),
        Ok(Err(error)) => Err(internal_error(error)),
        Err(_) => Err(api_error(
            StatusCode::GATEWAY_TIMEOUT,
            "Replay worker timed out. Reload its committed progress.",
        )),
    }
}

async fn load_run(pool: &PgPool, id: i64) -> Result<Run, ApiError> {
    sqlx::query_as::<_, Run>(&format!("{SAVED_RUNS} WHERE run.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(database_error)?
        .ok_or_else(run_missing)
}

async fn view(pool: &PgPool, run: Run) -> Result<Json<RunView>, ApiError> {
    let mut connection = pool.acquire().await.map_err(database_error)?;
    let frames = committed_frames(&mut connection, &run)
        .await
        .map_err(internal_error)?;
    let issue = resume_issue(&mut connection, &run)
        .await
        .map_err(database_error)?;
    let initial_cash = u64::try_from(run.initial_cash_paise).map_err(internal_error)?;
    let (cash_paise, spendable_cash_paise, shares, equity_paise) =
        frames
            .last()
            .map_or((initial_cash, initial_cash, 0, initial_cash), |frame| {
                (
                    frame.cash_paise,
                    frame.spendable_cash_paise,
                    frame.shares,
                    frame.equity_paise,
                )
            });
    Ok(Json(RunView {
        summary: run.summary(issue),
        initial_cash_paise: run.initial_cash_paise,
        cash_paise,
        spendable_cash_paise,
        equity_paise,
        shares,
        charge_paise: run.charge_paise,
        slippage_paise: run.slippage_paise,
        frames,
    }))
}

async fn try_lock_writer(connection: &mut PgConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(WRITER_LOCK)
        .fetch_one(connection)
        .await
}

async fn committed_frames(
    connection: &mut PgConnection,
    run: &Run,
) -> anyhow::Result<Vec<ReplayFrame>> {
    let encoded = sqlx::query_as::<_, (i16, String)>(
        "SELECT step_number, frame::text FROM replay_steps
         WHERE run_id = $1 AND step_number <= $2 ORDER BY step_number",
    )
    .bind(run.id)
    .bind(run.cursor)
    .fetch_all(connection)
    .await?;
    ensure!(
        encoded.len() == usize::try_from(run.cursor)?,
        "Incomplete committed replay"
    );
    encoded
        .into_iter()
        .enumerate()
        .map(|(index, (step, frame))| {
            ensure!(
                usize::try_from(step)? == index + 1,
                "Noncontiguous committed replay"
            );
            serde_json::from_str(&frame).context("Could not deserialize committed replay frame")
        })
        .collect()
}

async fn invoke_worker(
    pool: &PgPool,
    run: &Run,
    current: Option<&CompiledBuild>,
    command: WorkerCommand,
) -> anyhow::Result<WorkerResult> {
    if let Some(issue) = run.metadata_issue() {
        return Ok(WorkerResult::Blocked { issue });
    }
    let build = run.compiled_build.as_deref();
    let mut retained = None;
    let path = if let Some(build) = build {
        let installed = if current == Some(build) {
            let mut connection = pool.acquire().await?;
            if let Some(issue) = build.issue(&mut connection, &run.strategy).await? {
                return Ok(WorkerResult::Blocked {
                    issue: ResumeIssue::Artifact(issue),
                });
            }
            build.installed_path().await?
        } else {
            None
        };
        if let Some(path) = installed {
            path
        } else {
            match build.executable(pool, &run.strategy).await? {
                Ok(executable) => {
                    let path = executable.path().to_path_buf();
                    retained = Some(executable);
                    path
                }
                Err(issue) => {
                    return Ok(WorkerResult::Blocked {
                        issue: ResumeIssue::Artifact(issue),
                    });
                }
            }
        }
    } else {
        std::env::current_exe()?
    };
    let mut process = Command::new(path);
    process
        .arg("--replay-worker")
        .env_clear()
        .env(
            "DATABASE_URL",
            std::env::var_os("DATABASE_URL").context("DATABASE_URL is required")?,
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    if let Some(build) = build {
        process.env(WORKER_CHECKSUM_ENV, &build.worker_checksum);
    }
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) if build.is_some() => {
            eprintln!("Could not start retained replay worker: {error:#}");
            return Ok(WorkerResult::Blocked {
                issue: ResumeIssue::Artifact(ArtifactIssue::Launch),
            });
        }
        Err(error) => return Err(error).context("Could not start replay worker"),
    };
    let mut request = serde_json::to_vec(&command)?;
    request.push(b'\n');
    let mut stdin = child.stdin.take().context("Worker stdin unavailable")?;
    stdin.write_all(&request).await?;
    drop(stdin);

    let stdout = child.stdout.take().context("Worker stdout unavailable")?;
    let mut lines = BufReader::new(stdout).lines();
    let response = lines.next_line().await?;
    if response.is_none() && build.is_some() {
        child.wait().await?;
        return Ok(WorkerResult::Blocked {
            issue: ResumeIssue::Artifact(ArtifactIssue::Launch),
        });
    }
    let response = response.context("Missing worker response")?;
    ensure!(
        lines.next_line().await?.is_none(),
        "Unexpected worker output"
    );
    ensure!(
        child.wait().await?.success(),
        "Replay worker exited unsuccessfully"
    );
    drop(retained);
    serde_json::from_str(&response).context("Invalid replay worker response")
}

pub async fn run_worker() -> anyhow::Result<()> {
    let mut line = String::new();
    ensure!(
        io::stdin().read_line(&mut line)? > 0,
        "Missing worker command"
    );
    let command = serde_json::from_str(&line).context("Invalid worker command")?;
    let launched_checksum = if std::env::var_os(WORKER_CHECKSUM_ENV).is_some() {
        Some(compiled_replay::running_checksum().await?)
    } else {
        None
    };
    let result = match execute_command(command, launched_checksum.as_deref()).await {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not advance replay: {error:#}");
            WorkerResult::Failed
        }
    };
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &result)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}

async fn execute_command(
    command: WorkerCommand,
    launched_checksum: Option<&str>,
) -> anyhow::Result<WorkerResult> {
    use sqlx::Connection;

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is required")?;
    let mut connection = PgConnection::connect(&database_url).await?;
    let mut transaction = connection.begin().await?;
    if !try_lock_writer(&mut transaction).await? {
        return Ok(WorkerResult::Busy);
    }
    let run = sqlx::query_as::<_, Run>(&format!("{SAVED_RUNS} WHERE run.id = $1"))
        .bind(command.run_id)
        .fetch_optional(&mut *transaction)
        .await?;
    let Some(run) = run else {
        return Ok(WorkerResult::Missing);
    };
    if run.cursor != command.expected_cursor {
        return Ok(WorkerResult::Stale);
    }
    if run.cursor == run.total_steps {
        return Ok(WorkerResult::Committed { cursor: run.cursor });
    }

    if let Some(build) = run.compiled_build.as_deref()
        && launched_checksum != Some(build.worker_checksum.as_str())
    {
        return Ok(WorkerResult::Blocked {
            issue: ResumeIssue::Artifact(ArtifactIssue::Incompatible),
        });
    }

    let cursor = match command.action {
        Action::Step => run.cursor + 1,
        Action::Finish => run.total_steps,
    };
    let candles = match verify_candles(&mut transaction, &run).await? {
        Ok(candles) => candles,
        Err(issue) => return Ok(WorkerResult::Blocked { issue }),
    };
    let frames = match compute_frames(&run, candles.data) {
        Ok(frames) => frames,
        Err(error) => {
            eprintln!("Could not compute saved replay {}: {error:#}", run.id);
            return Ok(WorkerResult::Blocked {
                issue: ResumeIssue::IncompatibleCandles,
            });
        }
    };
    let previous = committed_frames(&mut transaction, &run).await?;
    let previous_cursor = usize::try_from(run.cursor)?;
    let new_cursor = usize::try_from(cursor)?;
    if previous != frames[..previous_cursor] {
        return Ok(WorkerResult::Blocked {
            issue: ResumeIssue::ChangedPrefix,
        });
    }
    let new_frames = frames[previous_cursor..new_cursor]
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()?;
    sqlx::query(
        "INSERT INTO replay_steps (run_id, step_number, frame)
         SELECT $1, $2::smallint + position, frame::jsonb
         FROM unnest($3::text[]) WITH ORDINALITY AS rows (frame, position)",
    )
    .bind(run.id)
    .bind(run.cursor)
    .bind(new_frames)
    .execute(&mut *transaction)
    .await?;
    // An unfinished legacy run adopts the current inputs only after its committed prefix matches.
    // At cursor zero, the previous format has no committed inputs to compare.
    sqlx::query(
        "UPDATE replay_runs
         SET cursor = $1, engine_version = COALESCE(engine_version, $2),
             candle_fingerprint = COALESCE(candle_fingerprint, $3)
         WHERE id = $4",
    )
    .bind(cursor)
    .bind(ENGINE_VERSION)
    .bind(candles.fingerprint.as_slice())
    .bind(run.id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(WorkerResult::Committed { cursor })
}

async fn resume_issue(
    connection: &mut PgConnection,
    run: &Run,
) -> sqlx::Result<Option<ResumeIssue>> {
    if run.cursor == run.total_steps {
        return Ok(None);
    }
    if let Some(issue) = run.metadata_issue() {
        return Ok(Some(issue));
    }
    if let Some(build) = run.compiled_build.as_deref()
        && let Some(issue) = build.issue(connection, &run.strategy).await?
    {
        return Ok(Some(ResumeIssue::Artifact(issue)));
    }
    if run.candle_fingerprint.is_none() {
        return Ok(None);
    }
    Ok(verify_candles(connection, run).await?.err())
}

struct VerifiedCandles {
    data: ReplayData,
    fingerprint: [u8; 32],
}

enum ReplayData {
    Single(Vec<StoredCandle>),
    Pool(Vec<(InstrumentId, Vec<ReplayCandle>)>),
}

async fn verify_candles(
    connection: &mut PgConnection,
    run: &Run,
) -> sqlx::Result<Result<VerifiedCandles, ResumeIssue>> {
    if let Some(issue) = run.metadata_issue() {
        return Ok(Err(issue));
    }
    if let Some(pool) = &run.stock_pool {
        return verify_stock_pool(connection, run, &pool.0).await;
    }
    let (Some(symbol), Some(price_scale)) = (&run.symbol, run.price_scale) else {
        return Ok(Err(ResumeIssue::UnavailableCandles));
    };
    let rows = market_data::read_candles(
        connection,
        run.snapshot_revision_id,
        run.series_id,
        run.start_time,
        run.end_time,
    )
    .await?;
    if rows.is_empty() {
        return Ok(Err(ResumeIssue::UnavailableCandles));
    }
    let fingerprint = candle_fingerprint(
        &rows,
        symbol,
        price_scale,
        run.start_time,
        run.end_time,
        run.calendar_id.as_deref().zip(
            run.session_windows
                .as_ref()
                .map(|windows| windows.0.as_slice()),
        ),
    );
    if run
        .candle_fingerprint
        .as_deref()
        .is_some_and(|saved| saved != fingerprint)
        || run
            .observed_count
            .is_some_and(|count| count as usize != rows.len())
    {
        return Ok(Err(ResumeIssue::ChangedCandles));
    }
    Ok(Ok(VerifiedCandles {
        data: ReplayData::Single(rows),
        fingerprint,
    }))
}

async fn verify_stock_pool(
    connection: &mut PgConnection,
    run: &Run,
    stocks: &[PinnedStock],
) -> sqlx::Result<Result<VerifiedCandles, ResumeIssue>> {
    let invalid_data =
        |error| sqlx::Error::Protocol(format!("Could not verify stock pool: {error}"));
    let fingerprint = pool_fingerprint(stocks).map_err(invalid_data)?;
    if run.candle_fingerprint.as_deref() != Some(fingerprint.as_slice()) {
        return Ok(Err(ResumeIssue::ChangedCandles));
    }
    let session_date = run
        .start_time
        .with_timezone(&INDIA_OFFSET)
        .date_naive()
        .to_string();
    let end_session_date = run
        .end_time
        .with_timezone(&INDIA_OFFSET)
        .date_naive()
        .to_string();
    let mut data = Vec::with_capacity(stocks.len());
    for (index, stock) in stocks.iter().enumerate() {
        let input = match resolve_input(
            connection,
            Selection {
                symbol: stock.coverage.symbol.clone(),
                revision: stock.coverage.revision.clone(),
                session_date: session_date.clone(),
                end_session_date: Some(end_session_date.clone()),
            },
        )
        .await
        {
            Ok(input) => input,
            Err((status, _)) if status.is_server_error() => {
                return Err(sqlx::Error::Protocol(format!(
                    "Could not resolve pinned stock: {status}"
                )));
            }
            Err(_) => return Ok(Err(ResumeIssue::UnavailableCandles)),
        };
        if (index == 0 && Some(input.pool_calendar()) != run.calendar_id.as_deref())
            || input.start != run.start_time
            || input.end != run.end_time
            || run
                .session_windows
                .as_ref()
                .is_none_or(|windows| input.windows != windows.0)
        {
            return Ok(Err(ResumeIssue::ChangedCandles));
        }
        let rows = market_data::read_candles(
            connection,
            input.revision_id,
            input.series_id,
            input.start,
            input.end,
        )
        .await?;
        if rows.is_empty() {
            return Ok(Err(ResumeIssue::UnavailableCandles));
        }
        let pin =
            pin_stock(&input, stock.coverage.revision.clone(), &rows).map_err(invalid_data)?;
        if pin != *stock {
            return Ok(Err(ResumeIssue::ChangedCandles));
        }
        let (Ok(instrument), Ok(candles)) = (
            equity_id(&input.symbol),
            replay_candles(rows, input.price_scale),
        ) else {
            return Ok(Err(ResumeIssue::IncompatibleCandles));
        };
        data.push((instrument, candles));
    }
    Ok(Ok(VerifiedCandles {
        data: ReplayData::Pool(data),
        fingerprint,
    }))
}

fn candle_fingerprint(
    rows: &[StoredCandle],
    symbol: &str,
    price_scale: i16,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    schedule: Option<(&str, &[Range<i64>])>,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    if let Some((calendar, windows)) = schedule {
        hash.update(b"trend-buddy/replay-candles/v2\0");
        hash.update((calendar.len() as u64).to_be_bytes());
        hash.update(calendar.as_bytes());
        hash.update((windows.len() as u64).to_be_bytes());
        for window in windows {
            hash.update(window.start.to_be_bytes());
            hash.update(window.end.to_be_bytes());
        }
    } else {
        hash.update(b"trend-buddy/replay-candles/v1\0");
    }
    hash.update((symbol.len() as u64).to_be_bytes());
    hash.update(symbol.as_bytes());
    hash.update(price_scale.to_be_bytes());
    hash.update(start.timestamp_micros().to_be_bytes());
    hash.update(end.timestamp_micros().to_be_bytes());
    // The bounded reader orders rows by time. Hash fixed-width values before conversion to paise.
    for candle in rows {
        for value in [
            candle.starts_at.timestamp_micros(),
            candle.open_price,
            candle.high_price,
            candle.low_price,
            candle.close_price,
            candle.volume,
        ] {
            hash.update(value.to_be_bytes());
        }
    }
    hash.finalize().into()
}

fn compute_frames(run: &Run, data: ReplayData) -> anyhow::Result<Vec<ReplayFrame>> {
    let frames = match data {
        ReplayData::Pool(stocks) => {
            let windows = &run
                .session_windows
                .as_ref()
                .context("Missing stock pool schedule")?
                .0;
            let stocks: Vec<_> = stocks
                .iter()
                .map(|(instrument, candles)| (*instrument, candles.as_slice()))
                .collect();
            let opening_frame = match run.engine_version {
                Some(LEGACY_STOCK_POOL_ENGINE_VERSION) => OpeningFramePlacement::ByIntent,
                Some(STOCK_POOL_ENGINE_VERSION | COSTED_ENGINE_VERSION | BROKER_ENGINE_VERSION) => {
                    OpeningFramePlacement::BySession
                }
                _ => anyhow::bail!("Unknown stock pool engine version"),
            };
            if run.cost_profile.is_some() {
                run_stock_pool_with_costs(
                    &stocks,
                    windows,
                    run.config(),
                    opening_frame,
                    run.costs(),
                )?
            } else {
                run_stock_pool(&stocks, windows, run.config(), opening_frame)?
            }
        }
        ReplayData::Single(rows) => compute_single_frames(run, rows)?,
    };
    ensure!(
        frames.len() == usize::try_from(run.total_steps)?,
        "Replay frame count mismatch"
    );
    Ok(frames)
}

fn compute_single_frames(run: &Run, rows: Vec<StoredCandle>) -> anyhow::Result<Vec<ReplayFrame>> {
    let price_scale = run
        .price_scale
        .context("Saved candle price scale unavailable")?;
    let candles = replay_candles(rows, price_scale)?;
    let symbol = run
        .symbol
        .as_deref()
        .context("Saved candle symbol unavailable")?;
    let instrument = equity_id(symbol)?;
    if run.cost_profile.is_some() {
        let single = [run.start_time.timestamp()..run.end_time.timestamp()];
        let windows = run
            .session_windows
            .as_ref()
            .map_or(single.as_slice(), |windows| windows.0.as_slice());
        run_scheduled_replay_with_costs(instrument, &candles, windows, run.config(), run.costs())
    } else if let Some(windows) = &run.session_windows {
        run_scheduled_replay(instrument, &candles, &windows.0, run.config())
    } else {
        run_replay(
            instrument,
            &candles,
            run.start_time.timestamp(),
            run.end_time.timestamp(),
            run.config(),
        )
    }
}

fn equity_id(symbol: &str) -> anyhow::Result<InstrumentId> {
    Ok(InstrumentId::new(
        Symbol::new_checked(symbol)?,
        Venue::from("NSE"),
    ))
}

fn replay_candles(rows: Vec<StoredCandle>, scale: i16) -> anyhow::Result<Vec<ReplayCandle>> {
    rows.into_iter()
        .map(|row| replay_candle(row, scale))
        .collect()
}

fn replay_candle(row: StoredCandle, scale: i16) -> anyhow::Result<ReplayCandle> {
    Ok(ReplayCandle {
        time: row.starts_at.timestamp(),
        open_paise: to_paise(row.open_price, scale)?,
        high_paise: to_paise(row.high_price, scale)?,
        low_paise: to_paise(row.low_price, scale)?,
        close_paise: to_paise(row.close_price, scale)?,
        volume: u64::try_from(row.volume)?,
    })
}

fn to_paise(price: i64, scale: i16) -> anyhow::Result<u64> {
    let price = u64::try_from(price)?;
    let scale = u32::try_from(scale)?;
    ensure!(scale <= 18, "Invalid price scale");
    if scale <= 2 {
        return price
            .checked_mul(10_u64.pow(2 - scale))
            .context("Price exceeds paise range");
    }
    let divisor = 10_u64.pow(scale - 2);
    Ok(price / divisor + u64::from(price % divisor >= divisor / 2))
}

fn run_missing() -> ApiError {
    api_error(StatusCode::NOT_FOUND, "Replay run was not found")
}

fn selection_required() -> ApiError {
    api_error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "Choose a market data snapshot or a stock pool before starting a backtest",
    )
}

fn active_mismatch() -> ApiError {
    api_error(
        StatusCode::CONFLICT,
        "Finish the active replay before starting one with different data or lookbacks",
    )
}

fn busy() -> ApiError {
    api_error(
        StatusCode::CONFLICT,
        "A replay command is already in progress",
    )
}

fn internal_error(error: impl std::fmt::Display) -> ApiError {
    eprintln!("Replay error: {error}");
    api_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process the replay run",
    )
}

fn database_error(error: sqlx::Error) -> ApiError {
    match error {
        sqlx::Error::PoolClosed
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::WorkerCrashed => {
            eprintln!("Replay database unavailable: {error}");
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Replay database is unavailable",
            )
        }
        _ => internal_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::to_paise;

    #[test]
    fn converts_archive_price_to_paise_with_integer_half_up_rounding() -> anyhow::Result<()> {
        assert_eq!(to_paise(1_543_784_999, 6)?, 154_378);
        assert_eq!(to_paise(1_543_785_000, 6)?, 154_379);
        assert_eq!(to_paise(15_437, 1)?, 154_370);
        assert!(to_paise(i64::MAX, 0).is_err());
        Ok(())
    }
}
