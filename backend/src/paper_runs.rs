use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow, ensure};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};

use crate::paper_matcher::{Quote, Side, match_ioc};

const MAX_SHARES: i64 = 100;
const BUY_PRICE_CAP_PAISE: i64 = 152_000;
const PAUSE_INTERVAL: Duration = Duration::from_secs(2);
const RETAINED_LIST_LIMIT: usize = 25;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
enum Strategy {
    #[serde(rename = "recorded-infosys-entry-v1")]
    EntryOne,
    #[serde(rename = "recorded-infosys-entry-v2")]
    EntryTwo,
}

impl Strategy {
    fn name(self) -> &'static str {
        match self {
            Self::EntryOne => "recorded-infosys-entry-v1",
            Self::EntryTwo => "recorded-infosys-entry-v2",
        }
    }

    fn entry_threshold(self) -> i64 {
        match self {
            Self::EntryOne => 150_000,
            Self::EntryTwo => 150_050,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    strategy: Strategy,
    allocation_paise: i64,
    #[serde(default = "default_shares")]
    shares: i64,
}

fn default_shares() -> i64 {
    20
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    Pause,
    Reconcile,
    Resume,
    SoftClose,
    SquareOff,
    SetAllocation,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    action: Action,
    allocation_paise: Option<i64>,
    expected_position_shares: Option<i64>,
    expected_blocked_paise: Option<i64>,
    expected_event_count: Option<usize>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum RunStatus {
    Running,
    Paused,
    Closing,
    SoftClosed,
    SquaredOff,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum FeedStatus {
    Available,
    Interrupted,
    AwaitingReview,
    Exhausted,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum OrderSide {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum OrderStatus {
    Pending,
    Filled,
    Partial,
    Canceled,
    Rejected,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TopOfBook {
    bid_paise: i64,
    ask_paise: i64,
    bid_shares: i64,
    ask_shares: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Frame {
    time: DateTime<Utc>,
    quote: Option<TopOfBook>,
    #[serde(default)]
    entry_one: bool,
    #[serde(default)]
    entry_two: bool,
    #[serde(default)]
    close_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    revision: String,
    instrument: String,
    frames: Vec<Frame>,
    #[serde(skip)]
    hash: String,
}

fn recording() -> &'static Recording {
    static RECORDING: OnceLock<Recording> = OnceLock::new();
    RECORDING.get_or_init(|| {
        let bytes = include_bytes!("paper_recording.json");
        let mut recording: Recording =
            serde_json::from_slice(bytes).expect("bundled quote recording");
        recording.hash = format!("{:x}", Sha256::digest(bytes));
        assert!(!recording.frames.is_empty());
        for (index, frame) in recording.frames.iter().enumerate() {
            if index > 0 {
                assert!(recording.frames[index - 1].time < frame.time);
            }
            if let Some(quote) = frame.quote {
                assert!(quote.bid_paise > 0 && quote.ask_paise >= quote.bid_paise);
                assert!(quote.ask_paise <= BUY_PRICE_CAP_PAISE);
                assert!(quote.bid_shares >= 0 && quote.ask_shares >= 0);
            }
        }
        recording
    })
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fill {
    shares: i64,
    price_paise: i64,
    quote_time: DateTime<Utc>,
    #[serde(flatten)]
    book: TopOfBook,
    #[serde(default)]
    available_shares_before: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Order {
    id: i64,
    side: OrderSide,
    status: OrderStatus,
    requested_shares: i64,
    filled_shares: i64,
    canceled_shares: i64,
    reserved_paise: i64,
    fills: Vec<Fill>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    kind: String,
    message: String,
    quote_time: Option<DateTime<Utc>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: i64,
    strategy: Strategy,
    status: RunStatus,
    #[serde(skip_deserializing, default)]
    strategy_active: bool,
    feed_status: FeedStatus,
    feed_revision: String,
    instrument: String,
    allocation_paise: i64,
    #[serde(skip_deserializing, default)]
    available_paise: i64,
    #[serde(skip_deserializing, default)]
    net_cash_movement_paise: i64,
    requested_shares: i64,
    position_shares: i64,
    blocked_paise: i64,
    realized_pnl_paise: i64,
    unrealized_pnl_paise: i64,
    valuation_time: Option<DateTime<Utc>>,
    valuation_price_paise: Option<i64>,
    #[serde(default)]
    soft_close_snapshot: Option<SoftCloseSnapshot>,
    orders: Vec<Order>,
    events: Vec<Event>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SoftCloseSnapshot {
    recorded_at: DateTime<Utc>,
    valuation_time: Option<DateTime<Utc>>,
    valuation_price_paise: Option<i64>,
    position_shares: i64,
    realized_pnl_paise: i64,
    unrealized_pnl_paise: i64,
}

#[derive(Deserialize, Serialize)]
struct StoredRun {
    cursor: usize,
    gap_unresolved: bool,
    #[serde(default)]
    closing_retained: bool,
    cost_paise: i64,
    cash_delta_paise: i64,
    view: Run,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    initial_cash_paise: i64,
    cash_paise: i64,
    blocked_paise: i64,
    available_paise: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Playback {
    started: bool,
    #[serde(default)]
    revision: Option<String>,
    #[serde(default)]
    hash: Option<String>,
    interrupted: bool,
    cursor: usize,
    latest_quote_time: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackView {
    revision: String,
    cursor: usize,
    frame_count: usize,
    latest_quote_time: Option<DateTime<Utc>>,
    status: &'static str,
}

impl Playback {
    fn matches_current(&self) -> bool {
        let recording = recording();
        self.revision.as_deref() == Some(&recording.revision)
            && self.hash.as_deref() == Some(&recording.hash)
    }

    fn entry_exhausted(&self) -> bool {
        recording()
            .frames
            .get(self.cursor)
            .is_none_or(|frame| frame.close_only)
    }

    fn view(&self) -> PlaybackView {
        PlaybackView {
            revision: self
                .revision
                .clone()
                .unwrap_or_else(|| recording().revision.clone()),
            cursor: self.cursor,
            frame_count: recording().frames.len(),
            latest_quote_time: self.latest_quote_time,
            status: if !self.started {
                "ready"
            } else if self.interrupted || !self.matches_current() {
                "interrupted"
            } else if self.entry_exhausted() {
                "exhausted"
            } else {
                "available"
            },
        }
    }
}

#[derive(Serialize)]
struct RunsResponse {
    account: Account,
    playback: PlaybackView,
    runs: Vec<Run>,
}

#[derive(Serialize)]
struct RunResponse {
    account: Account,
    playback: PlaybackView,
    run: Run,
}

struct AccountState {
    initial_cash: i64,
    playback: Playback,
    runs: Vec<StoredRun>,
}

impl AccountState {
    fn balance(&self) -> Account {
        let cash_paise = self.initial_cash
            + self
                .runs
                .iter()
                .map(|run| run.cash_delta_paise)
                .sum::<i64>();
        let blocked_paise = self.runs.iter().map(|run| run.view.blocked_paise).sum();
        Account {
            initial_cash_paise: self.initial_cash,
            cash_paise,
            blocked_paise,
            available_paise: cash_paise - blocked_paise,
        }
    }

    fn strategy_exposure(&self, strategy: Strategy) -> i64 {
        self.runs
            .iter()
            .filter(|run| run.view.strategy == strategy)
            .map(|run| run.cost_paise + run.view.blocked_paise - run.view.realized_pnl_paise)
            .sum()
    }

    fn spendable(&self, run: &StoredRun, available_cash: i64) -> i64 {
        (run.view.allocation_paise - self.strategy_exposure(run.view.strategy))
            .min(available_cash)
            .max(0)
    }

    fn update_view_balances(&mut self, index: usize, available_cash: i64) {
        let spendable = self.spendable(&self.runs[index], available_cash);
        let run = &mut self.runs[index];
        run.view.strategy_active = run.strategy_active();
        run.view.available_paise = spendable;
        run.view.net_cash_movement_paise = run.cash_delta_paise;
    }

    fn list(mut self) -> RunsResponse {
        let account = self.balance();
        let first = self.runs.len().saturating_sub(RETAINED_LIST_LIMIT);
        let visible: Vec<_> = (0..self.runs.len())
            .rev()
            .filter(|&index| {
                let run = &self.runs[index];
                index >= first || run.active() || run.view.position_shares > 0
            })
            .collect();
        for index in visible {
            self.update_view_balances(index, account.available_paise);
        }
        let runs = self
            .runs
            .into_iter()
            .enumerate()
            .rev()
            .filter(|(index, run)| *index >= first || run.active() || run.view.position_shares > 0)
            .map(|(_, run)| run.view)
            .collect();
        RunsResponse {
            account,
            playback: self.playback.view(),
            runs,
        }
    }

    fn one(mut self, id: i64) -> Result<RunResponse, ApiError> {
        let account = self.balance();
        let index = self
            .runs
            .iter()
            .position(|run| run.view.id == id)
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Paper run was not found"))?;
        self.update_view_balances(index, account.available_paise);
        let run = self.runs.swap_remove(index).view;
        Ok(RunResponse {
            account,
            playback: self.playback.view(),
            run,
        })
    }
}

impl StoredRun {
    fn new(input: Start) -> Self {
        let mut run = Self {
            cursor: 0,
            gap_unresolved: false,
            closing_retained: false,
            cost_paise: 0,
            cash_delta_paise: 0,
            view: Run {
                id: 0,
                strategy: input.strategy,
                status: RunStatus::Running,
                strategy_active: true,
                feed_status: FeedStatus::Available,
                feed_revision: recording().revision.clone(),
                instrument: recording().instrument.clone(),
                allocation_paise: input.allocation_paise,
                available_paise: 0,
                net_cash_movement_paise: 0,
                requested_shares: input.shares,
                position_shares: 0,
                blocked_paise: 0,
                realized_pnl_paise: 0,
                unrealized_pnl_paise: 0,
                valuation_time: None,
                valuation_price_paise: None,
                soft_close_snapshot: None,
                orders: Vec::new(),
                events: Vec::new(),
            },
        };
        run.event(
            "runStarted",
            "Joined the shared synthetic quote playback at its current cursor. P&L excludes fees.",
            None,
        );
        run
    }

    fn active(&self) -> bool {
        matches!(
            self.view.status,
            RunStatus::Running | RunStatus::Paused | RunStatus::Closing
        )
    }

    fn strategy_active(&self) -> bool {
        self.active() && !self.closing_retained
    }

    fn event(&mut self, kind: &str, message: impl Into<String>, quote_time: Option<DateTime<Utc>>) {
        self.view.events.push(Event {
            kind: kind.into(),
            message: message.into(),
            quote_time,
        });
    }

    fn pending(&self) -> bool {
        self.view
            .orders
            .last()
            .is_some_and(|order| order.status == OrderStatus::Pending)
    }

    fn place(&mut self, side: OrderSide, shares: i64, reserved: i64, time: Option<DateTime<Utc>>) {
        let id = self.view.orders.len() as i64 + 1;
        self.view.blocked_paise += reserved;
        self.view.orders.push(Order {
            id,
            side,
            status: OrderStatus::Pending,
            requested_shares: shares,
            filled_shares: 0,
            canceled_shares: 0,
            reserved_paise: reserved,
            fills: Vec::new(),
        });
        if side == OrderSide::Buy {
            self.event(
                "orderReserved",
                format!("Reserved {reserved} paise for order {id} before IOC submission."),
                time,
            );
        }
    }

    fn cancel_pending(&mut self, message: &str) {
        if !self.pending() {
            return;
        }
        let order = self.view.orders.last_mut().expect("pending order exists");
        order.status = OrderStatus::Canceled;
        order.canceled_shares = order.requested_shares;
        self.view.blocked_paise -= order.reserved_paise;
        order.reserved_paise = 0;
        self.event("orderCanceled", message, None);
    }

    fn mark(&mut self, price: i64, time: DateTime<Utc>) {
        self.view.valuation_time = Some(time);
        self.view.valuation_price_paise = Some(price);
        self.view.unrealized_pnl_paise = self.view.position_shares * price - self.cost_paise;
    }

    fn execute(
        &mut self,
        quote: TopOfBook,
        remaining: &mut TopOfBook,
        time: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let order = self.view.orders.last_mut().context("No pending IOC")?;
        ensure!(order.status == OrderStatus::Pending, "IOC already settled");
        let side = match order.side {
            OrderSide::Buy => Side::Buy,
            OrderSide::Sell => Side::Sell,
        };
        let available_shares_before = match order.side {
            OrderSide::Buy => remaining.ask_shares,
            OrderSide::Sell => remaining.bid_shares,
        };
        let matched = match_ioc(
            side,
            order.requested_shares as u64,
            Quote {
                bid_paise: quote.bid_paise as u64,
                ask_paise: quote.ask_paise as u64,
                bid_shares: remaining.bid_shares as u64,
                ask_shares: remaining.ask_shares as u64,
            },
        )?;
        for fill in matched.fills {
            let shares = i64::try_from(fill.shares)?;
            let price_paise = i64::try_from(fill.price_paise)?;
            ensure!(shares > 0 && shares <= order.requested_shares - order.filled_shares);
            let value = shares * price_paise;
            match order.side {
                OrderSide::Buy => {
                    ensure!(price_paise <= BUY_PRICE_CAP_PAISE);
                    remaining.ask_shares -= shares;
                    self.view.position_shares += shares;
                    self.cash_delta_paise -= value;
                    self.cost_paise += value;
                }
                OrderSide::Sell => {
                    ensure!(
                        shares <= self.view.position_shares,
                        "Sale exceeds run-owned shares"
                    );
                    let basis = self.cost_paise * shares / self.view.position_shares;
                    remaining.bid_shares -= shares;
                    self.view.position_shares -= shares;
                    self.cash_delta_paise += value;
                    self.cost_paise -= basis;
                    self.view.realized_pnl_paise += value - basis;
                }
            }
            order.filled_shares += shares;
            order.fills.push(Fill {
                shares,
                price_paise,
                quote_time: time,
                book: quote,
                available_shares_before,
            });
        }
        order.canceled_shares = i64::try_from(matched.canceled_shares)?;
        ensure!(order.filled_shares + order.canceled_shares == order.requested_shares);
        order.status = match order.filled_shares {
            0 => OrderStatus::Canceled,
            shares if shares == order.requested_shares => OrderStatus::Filled,
            _ => OrderStatus::Partial,
        };
        self.view.blocked_paise -= order.reserved_paise;
        order.reserved_paise = 0;
        let message = format!(
            "Order {} filled {} shares and canceled {} shares after IOC.",
            order.id, order.filled_shares, order.canceled_shares
        );
        self.event("orderSettled", message, Some(time));
        Ok(())
    }

    fn can_consume(&self) -> bool {
        self.active()
            && self.view.feed_status == FeedStatus::Available
            && (self.view.status != RunStatus::Paused || self.pending())
    }

    fn apply_frame(
        &mut self,
        frame: &Frame,
        index: usize,
        quote: TopOfBook,
        remaining: &mut TopOfBook,
        spendable: i64,
    ) -> anyhow::Result<()> {
        self.cursor = index + 1;
        if self.pending() {
            self.execute(quote, remaining, frame.time)?;
        } else if self.view.status == RunStatus::Closing && self.view.position_shares > 0 {
            self.place(
                OrderSide::Sell,
                self.view.position_shares,
                0,
                Some(frame.time),
            );
            self.execute(quote, remaining, frame.time)?;
        } else if self.view.status == RunStatus::Running
            && match self.view.strategy {
                Strategy::EntryOne => frame.entry_one,
                Strategy::EntryTwo => frame.entry_two,
            }
            && quote.ask_paise <= self.view.strategy.entry_threshold()
        {
            let shares = self
                .view
                .requested_shares
                .min(spendable / BUY_PRICE_CAP_PAISE);
            if shares > 0 {
                self.place(
                    OrderSide::Buy,
                    shares,
                    shares * BUY_PRICE_CAP_PAISE,
                    Some(frame.time),
                );
            } else {
                let id = self.view.orders.len() as i64 + 1;
                self.view.orders.push(Order {
                    id,
                    side: OrderSide::Buy,
                    status: OrderStatus::Rejected,
                    requested_shares: self.view.requested_shares,
                    filled_shares: 0,
                    canceled_shares: 0,
                    reserved_paise: 0,
                    fills: Vec::new(),
                });
                self.event(
                    "orderRejected",
                    "Available paper buying power could not fund one share.",
                    Some(frame.time),
                );
            }
        }
        self.mark(quote.bid_paise, frame.time);
        if self.view.status == RunStatus::Closing && self.view.position_shares == 0 {
            self.view.status = RunStatus::SquaredOff;
            self.event(
                "squaredOff",
                "The run owns no remaining shares.",
                Some(frame.time),
            );
        }
        Ok(())
    }

    fn interrupt(&mut self, reason: &str, time: Option<DateTime<Utc>>) {
        if self.view.status == RunStatus::Running {
            self.view.status = RunStatus::Paused;
        }
        self.view.feed_status = FeedStatus::Interrupted;
        self.event("feedInterrupted", reason, time);
    }
}

struct ApiError(StatusCode, &'static str);

impl ApiError {
    fn new(status: StatusCode, message: &'static str) -> Self {
        Self(status, message)
    }

    fn conflict(message: &'static str) -> Self {
        Self(StatusCode::CONFLICT, message)
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        eprintln!("paper-run transaction: {error:#}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Paper run could not be saved",
        )
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        anyhow!(error).into()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

pub(crate) fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/paper-runs", get(list).post(start))
        .route("/paper-runs/pause-all", post(pause_all))
        .route("/paper-runs/playback", post(reset_playback))
        .route("/paper-runs/{id}", get(detail))
        .route("/paper-runs/{id}/actions", post(change))
        .with_state(pool)
}

async fn load(pool: &PgPool) -> anyhow::Result<(Transaction<'_, Postgres>, AccountState)> {
    let mut tx = pool.begin().await?;
    let (initial_cash, playback): (i64, String) = sqlx::query_as(
        "SELECT initial_cash_paise, playback::text FROM paper_account WHERE id FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await?;
    let playback: Playback = serde_json::from_str(&playback)?;
    let states: Vec<String> = sqlx::query_scalar("SELECT state::text FROM paper_runs ORDER BY id")
        .fetch_all(&mut *tx)
        .await?;
    let runs = states
        .iter()
        .map(|state| serde_json::from_str(state))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((
        tx,
        AccountState {
            initial_cash,
            playback,
            runs,
        },
    ))
}

async fn save(tx: &mut PgConnection, run: &StoredRun) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE paper_runs
         SET strategy_active = $2, state = $3::jsonb, updated_at = clock_timestamp()
         WHERE id = $1",
    )
    .bind(run.view.id)
    .bind(run.strategy_active())
    .bind(serde_json::to_string(run)?)
    .execute(tx)
    .await?;
    Ok(())
}

async fn save_playback(tx: &mut PgConnection, playback: &Playback) -> anyhow::Result<()> {
    sqlx::query("UPDATE paper_account SET playback = $1::jsonb WHERE id")
        .bind(serde_json::to_string(playback)?)
        .execute(tx)
        .await?;
    Ok(())
}

async fn reset_playback(State(pool): State<PgPool>) -> Result<Json<RunsResponse>, ApiError> {
    let (mut tx, mut state) = load(&pool).await?;
    if state.runs.iter().any(StoredRun::active) {
        return Err(ApiError::conflict(
            "Close the active runs before starting another recorded playback",
        ));
    }
    state.playback = Playback {
        started: true,
        revision: Some(recording().revision.clone()),
        hash: Some(recording().hash.clone()),
        ..Playback::default()
    };
    for run in &mut state.runs {
        if run.view.status == RunStatus::SoftClosed {
            run.view.feed_status = FeedStatus::Available;
            run.gap_unresolved = false;
            run.cursor = 0;
            save(&mut tx, run).await?;
        }
    }
    save_playback(&mut tx, &state.playback).await?;
    tx.commit().await?;
    Ok(Json(state.list()))
}

async fn list(State(pool): State<PgPool>) -> Result<Json<RunsResponse>, ApiError> {
    let (tx, state) = load(&pool).await?;
    tx.commit().await?;
    Ok(Json(state.list()))
}

async fn detail(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
) -> Result<Json<RunResponse>, ApiError> {
    let (tx, state) = load(&pool).await?;
    tx.commit().await?;
    Ok(Json(state.one(id)?))
}

fn validate_allocation(amount: i64, initial_cash: i64) -> Result<(), ApiError> {
    if !(0..=initial_cash).contains(&amount) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Allocation must be between zero and the paper account's initial cash",
        ));
    }
    Ok(())
}

async fn start(
    State(pool): State<PgPool>,
    Json(input): Json<Start>,
) -> Result<(StatusCode, Json<RunResponse>), ApiError> {
    let (mut tx, mut state) = load(&pool).await?;
    validate_allocation(input.allocation_paise, state.initial_cash)?;
    if !(1..=MAX_SHARES).contains(&input.shares) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Shares must be between 1 and 100",
        ));
    }
    if !state.playback.started
        || !state.playback.matches_current()
        || state.playback.interrupted
        || state.playback.entry_exhausted()
    {
        return Err(ApiError::conflict(
            "Start or resume a recorded playback before joining",
        ));
    }
    if state
        .runs
        .iter()
        .any(|run| run.view.strategy == input.strategy && run.strategy_active())
    {
        return Err(ApiError::conflict(
            "This strategy already has an active paper run",
        ));
    }
    let mut run = StoredRun::new(input);
    run.cursor = state.playback.cursor;
    run.view.id = sqlx::query_scalar(
        "INSERT INTO paper_runs (strategy, strategy_active, state)
         VALUES ($1, true, '{}'::jsonb) RETURNING id",
    )
    .bind(run.view.strategy.name())
    .fetch_one(&mut *tx)
    .await?;
    let id = run.view.id;
    save(&mut tx, &run).await?;
    tx.commit().await?;
    state.runs.push(run);
    Ok((StatusCode::CREATED, Json(state.one(id)?)))
}

async fn pause_all(State(pool): State<PgPool>) -> Result<Json<RunsResponse>, ApiError> {
    let (mut tx, mut state) = load(&pool).await?;
    for run in &mut state.runs {
        if run.view.status == RunStatus::Running {
            run.view.status = RunStatus::Paused;
            run.event(
                "runPaused",
                "Paper strategy paused. A scheduled IOC may still settle.",
                None,
            );
            save(&mut tx, run).await?;
        }
    }
    tx.commit().await?;
    Ok(Json(state.list()))
}

async fn change(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
    Json(change): Json<Change>,
) -> Result<Json<RunResponse>, ApiError> {
    let (mut tx, mut state) = load(&pool).await?;
    let index = state
        .runs
        .iter()
        .position(|run| run.view.id == id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Paper run was not found"))?;
    let run = &state.runs[index];
    let exposure_before_order = state.strategy_exposure(run.view.strategy) - run.view.blocked_paise;
    if let Some(amount) = change.allocation_paise {
        validate_allocation(amount, state.initial_cash)?;
    }
    let action = change.action;
    if matches!(action, Action::Resume | Action::SquareOff) && !state.playback.matches_current() {
        return Err(ApiError::conflict(
            "The pinned quote recording is unavailable. Soft close the run to retain its holdings",
        ));
    }
    let run = &mut state.runs[index];
    if matches!(action, Action::Reconcile | Action::Resume) && run.cursor < state.playback.cursor {
        run.gap_unresolved = true;
    }
    apply_change(run, change, exposure_before_order)?;
    if matches!(action, Action::Resume) {
        if run.gap_unresolved {
            run.cancel_pending(
                "Canceled the undispatched IOC after its scheduled quote passed during the pause.",
            );
            run.gap_unresolved = false;
        }
        run.cursor = state.playback.cursor;
        state.playback.interrupted = false;
        save_playback(&mut tx, &state.playback).await?;
    }
    if matches!(action, Action::SquareOff) && run.view.status == RunStatus::Closing {
        if state.playback.interrupted {
            run.view.feed_status = FeedStatus::Interrupted;
        } else if run.view.status == RunStatus::Closing
            && state.playback.cursor >= recording().frames.len()
        {
            run.view.feed_status = FeedStatus::Exhausted;
        } else if run.view.feed_status == FeedStatus::Exhausted {
            run.view.feed_status = FeedStatus::Available;
        }
    }
    save(&mut tx, &state.runs[index]).await?;
    tx.commit().await?;
    Ok(Json(state.one(id)?))
}

fn apply_change(
    run: &mut StoredRun,
    change: Change,
    exposure_before_order: i64,
) -> Result<(), ApiError> {
    if matches!(change.action, Action::SoftClose | Action::SquareOff)
        && (change.expected_position_shares.is_none()
            || change.expected_blocked_paise.is_none()
            || change.expected_event_count.is_none())
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Closing requires the current holdings, reservation, and event count",
        ));
    }
    if matches!(change.action, Action::SoftClose | Action::SquareOff)
        && (change
            .expected_position_shares
            .is_some_and(|shares| shares != run.view.position_shares)
            || change
                .expected_blocked_paise
                .is_some_and(|blocked| blocked != run.view.blocked_paise)
            || change
                .expected_event_count
                .is_some_and(|events| events != run.view.events.len()))
    {
        return Err(ApiError::conflict(
            "The paper run changed. Review its current holdings and reservations before closing.",
        ));
    }
    if matches!(change.action, Action::Resume)
        && run.view.status == RunStatus::Paused
        && run.view.allocation_paise - exposure_before_order < BUY_PRICE_CAP_PAISE
    {
        return Err(ApiError::conflict(
            "Increase the strategy allocation before resuming",
        ));
    }
    match change.action {
        Action::Pause if run.view.status == RunStatus::Running => {
            run.view.status = RunStatus::Paused;
            run.event(
                "runPaused",
                "Paper strategy paused. A scheduled IOC may still settle.",
                None,
            );
        }
        Action::Reconcile if run.view.feed_status == FeedStatus::Interrupted && run.active() => {
            if run.gap_unresolved {
                run.cancel_pending("Canceled the undispatched IOC. The missing quote had no recovered execution evidence.");
            }
            run.gap_unresolved = false;
            run.view.feed_status = FeedStatus::AwaitingReview;
            run.event(
                "feedReconciled",
                "Committed orders and reservations reviewed. Choose Resume to continue.",
                None,
            );
        }
        Action::Resume
            if matches!(run.view.status, RunStatus::Paused | RunStatus::Closing)
                && matches!(
                    run.view.feed_status,
                    FeedStatus::Available | FeedStatus::AwaitingReview
                ) =>
        {
            if run.view.status == RunStatus::Paused {
                run.view.status = RunStatus::Running;
            }
            run.view.feed_status = FeedStatus::Available;
            run.event("runResumed", "Recorded quote processing resumed.", None);
        }
        Action::SoftClose if run.active() => {
            run.cancel_pending("Canceled the undispatched IOC and released its reservation.");
            run.view.status = RunStatus::SoftClosed;
            if run.view.soft_close_snapshot.is_none() {
                run.view.soft_close_snapshot = Some(SoftCloseSnapshot {
                    recorded_at: SystemTime::now().into(),
                    valuation_time: run.view.valuation_time,
                    valuation_price_paise: run.view.valuation_price_paise,
                    position_shares: run.view.position_shares,
                    realized_pnl_paise: run.view.realized_pnl_paise,
                    unrealized_pnl_paise: run.view.unrealized_pnl_paise,
                });
            }
            run.event(
                "softClosed",
                "The run is closed and retains any shares it owns.",
                None,
            );
        }
        Action::SquareOff if run.active() || run.view.status == RunStatus::SoftClosed => {
            run.cancel_pending("Canceled the undispatched buy and released its reservation.");
            if run.view.position_shares == 0 {
                run.view.status = RunStatus::SquaredOff;
                run.event("squaredOff", "The run owns no remaining shares.", None);
            } else {
                if run.view.status == RunStatus::SoftClosed {
                    run.closing_retained = true;
                }
                run.view.status = RunStatus::Closing;
                if run.view.feed_status == FeedStatus::Exhausted
                    && run.cursor < recording().frames.len()
                {
                    run.view.feed_status = FeedStatus::Available;
                }
                run.event(
                    "squareOffStarted",
                    "Square-off will use upcoming recorded bids for this run's shares.",
                    None,
                );
            }
        }
        Action::SetAllocation
            if matches!(run.view.status, RunStatus::Running | RunStatus::Paused) =>
        {
            let allocation = change.allocation_paise.ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "Set allocation requires allocationPaise",
                )
            })?;
            run.view.allocation_paise = allocation;
            let remaining = (allocation - exposure_before_order).max(0);
            if run.pending() && run.view.blocked_paise > remaining {
                let new_shares = remaining / BUY_PRICE_CAP_PAISE;
                if new_shares == 0 {
                    run.cancel_pending("Allocation reduction canceled the undispatched buy.");
                } else {
                    let order = run.view.orders.last_mut().expect("pending order exists");
                    order.requested_shares = new_shares;
                    order.reserved_paise = new_shares * BUY_PRICE_CAP_PAISE;
                    run.view.blocked_paise = order.reserved_paise;
                    run.event("orderAmended", format!("Allocation reduction resized the undispatched buy to {new_shares} shares."), None);
                }
            }
            if remaining < BUY_PRICE_CAP_PAISE {
                run.view.status = RunStatus::Paused;
            }
            run.event(
                "allocationChanged",
                format!("Set strategy allocation to {allocation} paise."),
                None,
            );
        }
        _ => {
            return Err(ApiError::conflict(
                "This action is unavailable in the current paper run state",
            ));
        }
    }
    Ok(())
}

pub(crate) async fn start_worker(pool: PgPool) -> anyhow::Result<()> {
    let (mut tx, mut state) = load(&pool).await?;
    for run in &mut state.runs {
        if run.active() && !state.playback.matches_current() {
            run.interrupt("The pinned quote recording is unavailable. Soft close to keep the existing evidence and positions.", None);
            save(&mut tx, run).await?;
        } else if run.active() && run.view.feed_status == FeedStatus::Available {
            run.interrupt("Paper worker restarted. Review the committed cursor, orders, and reservations before resuming.", None);
            save(&mut tx, run).await?;
        }
    }
    if state
        .runs
        .iter()
        .any(|run| run.active() && run.view.feed_status == FeedStatus::Interrupted)
    {
        state.playback.interrupted = true;
        save_playback(&mut tx, &state.playback).await?;
    }
    tx.commit().await?;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(PAUSE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Err(error) = tick(&pool).await {
                eprintln!("paper quote worker: {error:#}");
            }
        }
    });
    Ok(())
}

async fn tick(pool: &PgPool) -> anyhow::Result<()> {
    let (mut tx, mut state) = load(pool).await?;
    let changed = state.advance()?;
    if !changed.is_empty() {
        for index in changed {
            save(&mut tx, &state.runs[index]).await?;
        }
        save_playback(&mut tx, &state.playback).await?;
    }
    tx.commit().await?;
    Ok(())
}

impl AccountState {
    fn advance(&mut self) -> anyhow::Result<Vec<usize>> {
        let mut changed = Vec::new();
        if !self.playback.started
            || !self.playback.matches_current()
            || self.playback.interrupted
            || !self.runs.iter().any(StoredRun::can_consume)
        {
            return Ok(changed);
        }
        let index = self.playback.cursor;
        let frame = recording().frames.get(index);
        if frame.is_none_or(|frame| {
            frame.close_only
                && !self
                    .runs
                    .iter()
                    .any(|run| run.view.status == RunStatus::Closing && run.can_consume())
        }) {
            for (run_index, run) in self.runs.iter_mut().enumerate() {
                if run.can_consume() {
                    run.view.feed_status = FeedStatus::Exhausted;
                    run.event(
                        "recordingEnded",
                        "Entry playback reached the end of the recording.",
                        None,
                    );
                    changed.push(run_index);
                }
            }
            return Ok(changed);
        }
        let frame = frame.expect("remaining frame");
        self.playback.cursor += 1;
        let Some(quote) = frame.quote else {
            self.playback.interrupted = true;
            for (run_index, run) in self.runs.iter_mut().enumerate() {
                if run.active() && run.view.feed_status == FeedStatus::Available {
                    run.cursor = self.playback.cursor;
                    run.gap_unresolved = true;
                    let message = if run.pending() {
                        "Recorded quote unavailable. The undispatched IOC remains reserved until review."
                    } else {
                        "Recorded quote unavailable. Strategy awaits feed review."
                    };
                    run.interrupt(message, Some(frame.time));
                    changed.push(run_index);
                }
            }
            return Ok(changed);
        };
        self.playback.latest_quote_time = Some(frame.time);
        let mut remaining = quote;
        for run_index in 0..self.runs.len() {
            let run = &self.runs[run_index];
            if run.can_consume() {
                let spendable = self.spendable(run, self.balance().available_paise);
                self.runs[run_index].apply_frame(frame, index, quote, &mut remaining, spendable)?;
            } else if run.view.position_shares > 0 {
                self.runs[run_index].mark(quote.bid_paise, frame.time);
            } else {
                continue;
            }
            changed.push(run_index);
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_run(strategy: Strategy) -> StoredRun {
        StoredRun::new(Start {
            strategy,
            allocation_paise: 5_000_000,
            shares: 20,
        })
    }

    fn account(runs: Vec<StoredRun>) -> AccountState {
        AccountState {
            initial_cash: 10_000_000,
            playback: Playback {
                started: true,
                revision: Some(recording().revision.clone()),
                hash: Some(recording().hash.clone()),
                ..Playback::default()
            },
            runs,
        }
    }

    fn action(run: &mut StoredRun, action: Action) -> bool {
        apply_change(
            run,
            Change {
                action,
                allocation_paise: None,
                expected_position_shares: Some(run.view.position_shares),
                expected_blocked_paise: Some(run.view.blocked_paise),
                expected_event_count: Some(run.view.events.len()),
            },
            run.cost_paise,
        )
        .is_ok()
    }

    #[test]
    fn scheduled_ioc_survives_manual_pause_and_gap_requires_review() {
        let mut state = account(vec![test_run(Strategy::EntryOne)]);
        state.advance().unwrap();
        let reserved = state.balance();
        assert_eq!(reserved.cash_paise, 10_000_000);
        assert_eq!(reserved.blocked_paise, 3_040_000);
        assert_eq!(reserved.available_paise, 6_960_000);
        let run = &mut state.runs[0];
        assert_eq!(run.view.blocked_paise, 3_040_000);
        assert!(action(run, Action::Pause));
        state.advance().unwrap();
        // The recorded quote fills 8 shares at 150,050 paise and cancels the remaining 12.
        let settled = state.balance();
        assert_eq!(settled.cash_paise, 8_799_600);
        assert_eq!(settled.blocked_paise, 0);
        assert_eq!(settled.available_paise, 8_799_600);
        let run = &mut state.runs[0];
        assert_eq!(run.view.position_shares, 8);
        assert_eq!(run.view.blocked_paise, 0);
        assert_eq!(run.view.orders[0].canceled_shares, 12);
        assert!(run.view.orders[0].status == OrderStatus::Partial);
        assert!(state.advance().unwrap().is_empty());
        assert!(action(&mut state.runs[0], Action::Resume));
        state.advance().unwrap();
        state.advance().unwrap();
        let run = &mut state.runs[0];
        assert!(run.view.feed_status == FeedStatus::Interrupted);
        assert_eq!(run.view.blocked_paise, 3_040_000);
        let encoded = serde_json::to_string(&run).unwrap();
        let mut run: StoredRun = serde_json::from_str(&encoded).unwrap();
        assert!(!action(&mut run, Action::Resume));
        assert!(action(&mut run, Action::Reconcile));
        assert!(run.view.feed_status == FeedStatus::AwaitingReview);
        assert!(run.view.orders[1].status == OrderStatus::Canceled);
        assert!(run.view.orders[1].fills.is_empty());
        assert_eq!(run.view.position_shares, 8);
        assert_eq!(run.view.blocked_paise, 0);
    }

    #[test]
    fn late_entry_cannot_revisit_previous_quotes() {
        let mut state = account(vec![test_run(Strategy::EntryOne)]);
        state.advance().unwrap();
        state.runs.push(test_run(Strategy::EntryTwo));
        state.advance().unwrap();
        assert_eq!(state.runs[0].view.position_shares, 8);
        assert_eq!(state.runs[1].view.position_shares, 0);
        state.advance().unwrap();
        assert_eq!(state.runs[1].view.position_shares, 5);
        assert_eq!(
            state.runs[1].view.orders[0].fills[0].quote_time,
            recording().frames[2].time
        );
    }

    #[test]
    fn closing_runs_share_displayed_bid_size_and_sell_only_their_own_shares() {
        let mut state = account(vec![
            test_run(Strategy::EntryOne),
            test_run(Strategy::EntryTwo),
        ]);
        for _ in 0..4 {
            state.advance().unwrap();
        }
        assert_eq!(state.runs[0].view.position_shares, 8);
        assert_eq!(state.runs[1].view.position_shares, 5);
        for run in &mut state.runs {
            assert!(action(run, Action::Reconcile));
            assert!(action(run, Action::Resume));
            assert!(action(run, Action::SquareOff));
        }
        state.playback.interrupted = false;
        state.advance().unwrap();
        assert_eq!(state.runs[0].view.position_shares, 5);
        assert_eq!(state.runs[1].view.position_shares, 5);
        assert!(state.runs[1].view.orders.last().unwrap().fills.is_empty());
        state.advance().unwrap();
        for run in &state.runs {
            assert!(run.view.status == RunStatus::SquaredOff);
            assert_eq!(run.view.position_shares, 0);
        }
        assert_eq!(state.runs[0].view.realized_pnl_paise, 1_450);
        assert_eq!(state.runs[1].view.realized_pnl_paise, 3_750);
    }
}
