use crate::broker::Zerodha;
use std::sync::Arc;
mod fees;
mod live;
mod sma;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow, ensure};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sma::Runtime;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use trend_buddy_strategy_core::scheduled_close::{
    CloseBacktest, CloseDecision, Side as SignalSide,
};

use crate::paper_matcher::{Quote, Side};
use crate::strategies::{self, recorded_entry};

const MAX_SHARES: i64 = 100;
const BUY_PRICE_CAP_PAISE: i64 = 152_000;
const PAUSE_INTERVAL: Duration = Duration::from_secs(2);
const RETAINED_LIST_LIMIT: usize = 25;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
enum Strategy {
    #[serde(rename = "recorded-infosys-entry-v1")]
    EntryOne,
    #[serde(rename = "recorded-infosys-entry-v2")]
    EntryTwo,
    #[serde(untagged)]
    Compiled(String),
}

impl Strategy {
    fn name(&self) -> &str {
        match self {
            Self::EntryOne => "recorded-infosys-entry-v1",
            Self::EntryTwo => "recorded-infosys-entry-v2",
            Self::Compiled(key) => key,
        }
    }

    fn fixture(&self) -> Option<(u32, i64)> {
        match self {
            Self::EntryOne => Some((1, 150_000)),
            Self::EntryTwo => Some((2, 150_050)),
            Self::Compiled(_) => None,
        }
    }

    fn compiled(&self) -> Option<(&'static str, &'static CloseBacktest)> {
        let Self::Compiled(key) = self else {
            return None;
        };
        let (id, version) = key.rsplit_once('@')?;
        let version = version.parse::<u32>().ok()?;
        strategies::CLOSE_BUILDS
            .iter()
            .copied()
            .find(|(_, strategy)| {
                strategy.definition.id == id && strategy.definition.version == version
            })
    }

    fn build(&self) -> Option<&'static str> {
        if self.fixture().is_some() {
            Some(recorded_entry::build())
        } else {
            self.compiled().map(|(build, _)| build)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Tariff {
    // Only persisted pre-tariff runs default to charge-free execution.
    #[default]
    None,
    ZerodhaNseCashV1,
    GrowwNseCashV1,
}

impl Tariff {
    fn buy_hold(self, shares: i64, price: i64) -> anyhow::Result<i64> {
        let fees = fees::estimate(self, shares, price)?;
        shares
            .checked_mul(price)
            .and_then(|value| value.checked_add(fees))
            .context("Paper buy hold overflow")
    }

    fn funded_buy(self, requested: i64, price: i64, budget: i64) -> anyhow::Result<(i64, i64)> {
        let mut high = requested.min(budget / price);
        let mut best = (0, 0);
        while best.0 < high {
            let shares = best.0 + (high - best.0 + 1) / 2;
            let hold = self.buy_hold(shares, price)?;
            if hold <= budget {
                best = (shares, hold);
            } else {
                high = shares - 1;
            }
        }
        Ok(best)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    tariff: Tariff,
    strategy: Strategy,
    allocation_paise: i64,
    #[serde(default = "default_shares")]
    shares: i64,
}

fn default_shares() -> i64 {
    20
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Execution {
    Market {},
    Limit {
        limit_paise: i64,
    },
    StopLimit {
        trigger_paise: i64,
        limit_paise: i64,
    },
    StopMarket {
        trigger_paise: i64,
    },
}

impl Default for Execution {
    fn default() -> Self {
        Self::Market {}
    }
}

impl Execution {
    fn validate_buy(self, fixture: bool) -> Result<(), ApiError> {
        let price = |paise: i64| {
            if fixture {
                (5..=BUY_PRICE_CAP_PAISE).contains(&paise) && paise % 5 == 0
            } else {
                (1..=i32::MAX as i64).contains(&paise)
            }
        };
        let valid = match self {
            Self::Market {} => true,
            Self::Limit { limit_paise } => price(limit_paise),
            Self::StopMarket { trigger_paise } => price(trigger_paise),
            Self::StopLimit {
                trigger_paise,
                limit_paise,
            } => price(trigger_paise) && price(limit_paise) && trigger_paise <= limit_paise,
        };
        if !valid {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Use a positive price in the recording’s supported range; a buy limit must not be below its trigger",
            ));
        }
        Ok(())
    }

    fn activated(self, ask: i64) -> bool {
        match self {
            Self::StopLimit { trigger_paise, .. } | Self::StopMarket { trigger_paise } => {
                ask >= trigger_paise
            }
            _ => true,
        }
    }

    fn crosses(self, ask: i64) -> bool {
        match self {
            Self::Limit { limit_paise } | Self::StopLimit { limit_paise, .. } => ask <= limit_paise,
            _ => true,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    strategy: String,
    version: u32,
    symbols: Vec<String>,
    parameters: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PaperPlan {
    build: String,
    feed_hash: String,
    parameters: serde_json::Map<String, serde_json::Value>,
    execution: Execution,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Confirm {
    tariff: Tariff,
    selection: Selection,
    build: String,
    feed_hash: String,
    allocation_paise: i64,
    shares: i64,
    execution: Execution,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    Pause,
    CancelOrder,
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
    expected_order_id: Option<i64>,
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
    WaitingForMarket,
    WaitingForData,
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
    close_paise: Option<u64>,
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

struct RecordingSet {
    revision: String,
    hash: String,
    sources: BTreeMap<String, Recording>,
    frames: Vec<PlaybackFrame>,
    entry_end: usize,
}

struct PlaybackFrame {
    time: DateTime<Utc>,
    frames: BTreeMap<String, usize>,
    close_only: bool,
}

impl RecordingSet {
    fn new(recordings: Vec<Recording>) -> anyhow::Result<Self> {
        let mut sources = BTreeMap::new();
        for source in recordings {
            let instrument = source.instrument.clone();
            ensure!(
                sources.insert(instrument.clone(), source).is_none(),
                "Multiple paper recordings are configured for {instrument}"
            );
        }
        let first = sources
            .values()
            .next()
            .context("No paper recordings found")?;
        let (revision, hash) = if sources.len() == 1 {
            (first.revision.clone(), first.hash.clone())
        } else {
            let mut hash = Sha256::new();
            for source in sources.values() {
                hash.update(&source.hash);
            }
            (
                "Workspace recordings".into(),
                format!("{:x}", hash.finalize()),
            )
        };
        let mut timeline = BTreeMap::new();
        for (instrument, source) in &sources {
            for (index, frame) in source.frames.iter().enumerate() {
                let entry = timeline.entry(frame.time).or_insert_with(|| PlaybackFrame {
                    time: frame.time,
                    frames: BTreeMap::new(),
                    close_only: true,
                });
                entry.frames.insert(instrument.clone(), index);
                entry.close_only &= frame.close_only;
            }
        }
        let frames: Vec<_> = timeline.into_values().collect();
        let entry_end = frames
            .iter()
            .rposition(|frame| !frame.close_only)
            .map_or(0, |i| i + 1);
        Ok(Self {
            revision,
            hash,
            sources,
            frames,
            entry_end,
        })
    }

    fn at(&self, tick: &PlaybackFrame, instrument: &str) -> Option<&Frame> {
        let index = *tick.frames.get(instrument)?;
        self.sources.get(instrument)?.frames.get(index)
    }
}

static CONFIGURED_RECORDING: OnceLock<RecordingSet> = OnceLock::new();

pub(crate) fn configure_recording() -> anyhow::Result<()> {
    if let Some(path) = std::env::var_os("PAPER_RECORDING_PATH") {
        let path = std::path::PathBuf::from(path);
        let paths = if path.is_dir() {
            let mut paths = Vec::new();
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "json")
                {
                    paths.push(entry.path());
                }
            }
            paths
        } else {
            vec![path]
        };
        let tapes = paths
            .iter()
            .map(|path| {
                let bytes = std::fs::read(path)
                    .with_context(|| format!("Reading paper recording {path:?}"))?;
                parse_recording(&bytes).with_context(|| format!("Invalid paper recording {path:?}"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        ensure!(
            CONFIGURED_RECORDING.set(RecordingSet::new(tapes)?).is_ok(),
            "Paper recordings already configured"
        );
    }
    Ok(())
}

fn recording() -> &'static RecordingSet {
    static RECORDING: OnceLock<RecordingSet> = OnceLock::new();
    CONFIGURED_RECORDING.get().unwrap_or_else(|| {
        RECORDING.get_or_init(|| {
            let tape = parse_recording(include_bytes!("paper_recording.json"))
                .expect("bundled quote recording");
            RecordingSet::new(vec![tape]).expect("bundled recording set")
        })
    })
}

fn parse_recording(bytes: &[u8]) -> anyhow::Result<Recording> {
    let mut tape: Recording = serde_json::from_slice(bytes).context("Invalid paper recording")?;
    tape.hash = format!("{:x}", Sha256::digest(bytes));
    ensure!(
        !tape.revision.trim().is_empty()
            && tape.instrument.ends_with(".NSE")
            && !tape.frames.is_empty(),
        "Recording requires a revision, NSE instrument and frames"
    );
    ensure!(
        tape.frames
            .windows(2)
            .all(|pair| pair[0].time < pair[1].time),
        "Recording times must increase"
    );
    for frame in &tape.frames {
        if let Some(quote) = frame.quote {
            ensure!(
                quote.bid_paise > 0
                    && quote.bid_paise <= quote.ask_paise
                    && quote.ask_paise <= i32::MAX as i64
                    && quote.bid_shares >= 0
                    && quote.ask_shares >= 0,
                "Invalid recorded quote"
            );
        }
        if let Some(close) = frame.close_paise {
            ensure!(
                (1..=i32::MAX as u64).contains(&close) && frame.time.timestamp() % 60 == 0,
                "Recorded close must be positive, fit in 32 bits and be aligned to a minute boundary"
            );
        }
    }
    Ok(tape)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fill {
    #[serde(default)]
    charges_paise: i64,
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
    #[serde(default)]
    execution: Execution,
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
    tariff: Option<Tariff>,
    #[serde(default)]
    charges_paise: i64,
    id: i64,
    #[serde(skip_deserializing, default)]
    incoming: bool,
    strategy: Strategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pool_run_id: Option<i64>,
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pool_members: Vec<PoolMember>,
    status: RunStatus,
    #[serde(skip_deserializing, default)]
    strategy_active: bool,
    #[serde(skip_deserializing, default)]
    build_available: bool,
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
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    prior_charge_adjustment_paise: Option<i64>,
    orders: Vec<Order>,
    events: Vec<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deployment: Option<PaperPlan>,
}

#[derive(Serialize)]
struct PoolMember {
    id: i64,
    instrument: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SoftCloseSnapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    charges_paise: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    order_count: Option<usize>,
    recorded_at: DateTime<Utc>,
    valuation_time: Option<DateTime<Utc>>,
    valuation_price_paise: Option<i64>,
    position_shares: i64,
    realized_pnl_paise: i64,
    unrealized_pnl_paise: i64,
}

#[derive(Deserialize, Serialize)]
struct StoredRun {
    #[serde(default)]
    tariff_pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live_key: Option<String>,
    cursor: usize,
    gap_unresolved: bool,
    #[serde(default)]
    closing_retained: bool,
    #[serde(default)]
    closes: Vec<sma::Close>,
    // Half-open playback cursor ranges, excluding joined-late and paused frames.
    #[serde(default)]
    evaluated_ranges: Vec<std::ops::Range<usize>>,
    #[serde(default)]
    reservation_ask: Option<i64>,
    cost_paise: i64,
    cash_delta_paise: i64,
    view: Run,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    tariff: Option<Tariff>,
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
        self.matches(recording())
    }

    fn matches(&self, recording: &RecordingSet) -> bool {
        self.revision.as_deref() == Some(&recording.revision)
            && self.hash.as_deref() == Some(&recording.hash)
    }

    fn entry_exhausted(&self) -> bool {
        self.cursor >= recording().entry_end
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
#[serde(rename_all = "camelCase")]
struct RunsResponse {
    account: Account,
    playback: PlaybackView,
    runs: Vec<Run>,
    older_before: Option<i64>,
}

#[derive(Deserialize)]
struct RunsQuery {
    before: Option<i64>,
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
    fn process_frame(
        &mut self,
        index: usize,
        frame: &Frame,
        cursor: usize,
        quote: TopOfBook,
        remaining: &mut TopOfBook,
        runtime: &mut Runtime,
    ) -> anyhow::Result<Vec<usize>> {
        let run = &self.runs[index];
        let available = self.balance().available_paise;
        let spendable = self.spendable(run, available);
        let prior_position = run.view.position_shares;
        let sell_cash = fees::sale_funded(&self.runs, run, frame.time, *remaining, available)?
            .then_some(available);
        self.runs[index].apply_frame(
            frame,
            cursor,
            quote,
            remaining,
            (spendable, sell_cash),
            runtime,
        )?;
        if self.runs[index].view.position_shares != prior_position {
            return self.reconcile_charges();
        }
        Ok(Vec::new())
    }

    // Reclassification and rounding can change an earlier run, even after it closed.
    fn reconcile_charges(&mut self) -> anyhow::Result<Vec<usize>> {
        let snapshot = |run: &StoredRun| {
            (
                run.view.charges_paise,
                run.view
                    .orders
                    .iter()
                    .flat_map(|order| order.fills.iter().map(|fill| fill.charges_paise))
                    .collect::<Vec<_>>(),
            )
        };
        let before: Vec<_> = self.runs.iter().map(snapshot).collect();
        fees::reconcile(&mut self.runs)?;
        let mut changed = Vec::new();
        for (index, (run, old)) in self.runs.iter_mut().zip(before).enumerate() {
            if snapshot(run) != old {
                let delta = run
                    .view
                    .charges_paise
                    .checked_sub(old.0)
                    .context("Charge adjustment overflow")?;
                run.cash_delta_paise = run
                    .cash_delta_paise
                    .checked_sub(delta)
                    .context("Paper cash overflow")?;
                run.view.realized_pnl_paise = run
                    .view
                    .realized_pnl_paise
                    .checked_sub(delta)
                    .context("Paper P&L overflow")?;
                changed.push(index);
            }
        }
        Ok(changed)
    }

    // Restart already pauses workers. Recheck the ledger before allowing any new
    // exposure, leaving history and cancellation accessible if verification fails.
    fn verify_account(&mut self) -> Result<(), ApiError> {
        let mut tariffs = self.runs.iter().filter_map(StoredRun::account_tariff);
        let pinned = tariffs.next();
        if !tariffs.all(|tariff| Some(tariff) == pinned)
            || !self.runs.iter().all(StoredRun::verified_orders)
            || self.balance().available_paise < 0
            || !self
                .reconcile_charges()
                .is_ok_and(|changed| changed.is_empty())
        {
            return Err(ApiError::conflict(
                "Cannot reconcile paper cash, reservations and owned shares with committed orders.",
            ));
        }
        Ok(())
    }

    fn balance(&self) -> Account {
        let cash_paise = self.initial_cash
            + self
                .runs
                .iter()
                .map(|run| run.cash_delta_paise)
                .sum::<i64>();
        let blocked_paise = self.runs.iter().map(|run| run.view.blocked_paise).sum();
        Account {
            tariff: self.runs.iter().find_map(StoredRun::account_tariff),
            initial_cash_paise: self.initial_cash,
            cash_paise,
            blocked_paise,
            available_paise: cash_paise - blocked_paise,
        }
    }

    fn strategy_exposure(&self, strategy: &Strategy, instrument: &str) -> i64 {
        self.runs
            .iter()
            .filter(|run| &run.view.strategy == strategy && run.view.instrument == instrument)
            .map(|run| run.cost_paise + run.view.blocked_paise - run.view.realized_pnl_paise)
            .sum()
    }

    fn spendable(&self, run: &StoredRun, available_cash: i64) -> i64 {
        (run.view.allocation_paise
            - self.strategy_exposure(&run.view.strategy, &run.view.instrument))
        .min(available_cash)
    }

    fn update_view_balances(&mut self, index: usize, available_cash: i64) {
        let spendable = self.spendable(&self.runs[index], available_cash);
        let members = self.runs[index]
            .view
            .pool_run_id
            .map(|id| {
                self.runs
                    .iter()
                    .filter(|run| run.view.pool_run_id == Some(id))
                    .map(|run| PoolMember {
                        id: run.view.id,
                        instrument: run.view.instrument.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let run = &mut self.runs[index];
        run.view.tariff = run.tariff().ok();
        if let Some(snapshot) = &run.view.soft_close_snapshot
            && let (Some(count), Some(charges)) = (snapshot.order_count, snapshot.charges_paise)
        {
            let revised: i64 = run
                .view
                .orders
                .iter()
                .take(count)
                .flat_map(|order| &order.fills)
                .map(|fill| fill.charges_paise)
                .sum();
            run.view.prior_charge_adjustment_paise = Some(revised - charges);
        }
        run.view.pool_members = members;
        run.view.strategy_active = run.strategy_active();
        run.view.build_available = run.has_build();
        run.view.incoming = run.live_key.is_some();
        run.view.available_paise = spendable.max(0);
        run.view.net_cash_movement_paise = run.cash_delta_paise;
    }

    fn list(self) -> RunsResponse {
        self.page(None)
    }

    fn page(mut self, before: Option<i64>) -> RunsResponse {
        let account = self.balance();
        let end = before.map_or(self.runs.len(), |id| {
            self.runs.partition_point(|run| run.view.id < id)
        });
        let first = end.saturating_sub(RETAINED_LIST_LIMIT);
        let older_before = (first > 0).then(|| self.runs[first].view.id);
        let visible = |index: usize, run: &StoredRun| {
            index >= first || (before.is_none() && (run.active() || run.view.position_shares > 0))
        };
        for index in 0..end {
            if visible(index, &self.runs[index]) {
                self.update_view_balances(index, account.available_paise);
            }
        }
        let runs = self
            .runs
            .into_iter()
            .take(end)
            .enumerate()
            .rev()
            .filter(|(index, run)| visible(*index, run))
            .map(|(_, run)| run.view)
            .collect();
        RunsResponse {
            account,
            playback: self.playback.view(),
            runs,
            older_before,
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
            tariff_pinned: true,
            live_key: None,
            cursor: 0,
            gap_unresolved: false,
            closing_retained: false,
            closes: Vec::new(),
            evaluated_ranges: std::iter::once(0..0).collect(),
            reservation_ask: None,
            cost_paise: 0,
            cash_delta_paise: 0,
            view: Run {
                tariff: Some(input.tariff),
                charges_paise: 0,
                id: 0,
                incoming: false,
                strategy: input.strategy,
                pool_run_id: None,
                pool_members: Vec::new(),
                status: RunStatus::Running,
                strategy_active: true,
                build_available: true,
                feed_status: FeedStatus::Available,
                feed_revision: recording().revision.clone(),
                instrument: recording()
                    .sources
                    .keys()
                    .next()
                    .expect("recorded instrument")
                    .clone(),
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
                prior_charge_adjustment_paise: None,
                orders: Vec::new(),
                events: Vec::new(),
                deployment: None,
            },
        };
        run.event(
            "runStarted",
            "Joined the shared synthetic quote playback at its current cursor.",
            None,
        );
        run
    }

    fn has_recording(&self) -> bool {
        self.has_source(recording())
    }

    fn has_source(&self, set: &RecordingSet) -> bool {
        set.sources
            .get(&self.view.instrument)
            .is_some_and(|source| {
                source.revision == self.view.feed_revision
                    && self.view.deployment.as_ref().map_or_else(
                        || is_fixture_recording(set),
                        |plan| plan.feed_hash == source.hash,
                    )
            })
    }

    fn has_build(&self) -> bool {
        self.view
            .deployment
            .as_ref()
            .is_none_or(|plan| self.view.strategy.build() == Some(plan.build.as_str()))
    }

    fn verified_orders(&self) -> bool {
        let Ok(tariff) = self.tariff() else {
            return false;
        };
        let mut position = 0_i128;
        let mut cash = 0_i128;
        let mut charges = 0_i128;
        let mut blocked = 0;
        for (index, order) in self.view.orders.iter().enumerate() {
            if order.id != index as i64 + 1 || order.requested_shares <= 0 {
                return false;
            }
            let mut filled = 0_i128;
            let sign = if order.side == OrderSide::Buy { 1 } else { -1 };
            for fill in &order.fills {
                if fill.shares <= 0 || fill.price_paise <= 0 {
                    return false;
                }
                if tariff == Tariff::None && fill.charges_paise != 0 {
                    return false;
                }
                charges += i128::from(fill.charges_paise);
                filled += i128::from(fill.shares);
                cash -= sign * i128::from(fill.shares) * i128::from(fill.price_paise);
            }
            position += sign * filled;
            if position < 0 || filled != i128::from(order.filled_shares) {
                return false;
            }
            if order.status == OrderStatus::Pending {
                if index + 1 != self.view.orders.len()
                    || filled != 0
                    || order.canceled_shares != 0
                    || match order.side {
                        OrderSide::Buy => {
                            order.execution
                                != self
                                    .view
                                    .deployment
                                    .as_ref()
                                    .map_or(Execution::default(), |plan| plan.execution)
                                || self
                                    .reservation_price(order.execution, self.reservation_ask)
                                    .filter(|price| *price > 0)
                                    .and_then(|price| {
                                        tariff.buy_hold(order.requested_shares, price).ok()
                                    })
                                    != Some(order.reserved_paise)
                        }
                        OrderSide::Sell => {
                            order.reserved_paise != 0
                                || i128::from(order.requested_shares) > position
                        }
                    }
                {
                    return false;
                }
                blocked = order.reserved_paise;
                continue;
            }
            let canceled = i128::from(order.canceled_shares);
            let requested = i128::from(order.requested_shares);
            let consistent = match order.status {
                OrderStatus::Rejected => filled == 0 && canceled == 0,
                OrderStatus::Canceled => filled == 0 && canceled == requested,
                OrderStatus::Filled => filled == requested && canceled == 0,
                OrderStatus::Partial => {
                    filled > 0 && canceled > 0 && filled + canceled == requested
                }
                OrderStatus::Pending => unreachable!(),
            };
            if !consistent || order.reserved_paise != 0 {
                return false;
            }
        }
        cash -= charges;
        charges == i128::from(self.view.charges_paise)
            && position == i128::from(self.view.position_shares)
            && cash == i128::from(self.cash_delta_paise)
            && cash + i128::from(self.cost_paise) == i128::from(self.view.realized_pnl_paise)
            && blocked == self.view.blocked_paise
    }

    fn verified_history(&self, set: &RecordingSet) -> bool {
        if self.view.strategy.fixture().is_some() {
            return true;
        }
        let Some((_, strategy)) = self.view.strategy.compiled() else {
            return false;
        };
        let Some(plan) = &self.view.deployment else {
            return false;
        };
        if !self.has_build()
            || (self.live_key.is_none()
                && (!self.has_source(set) || self.cursor > set.frames.len()))
            || strategy
                .definition
                .resolve(plan.parameters.clone())
                .as_ref()
                != Ok(&plan.parameters)
        {
            return false;
        }
        // Incoming feeds start a fresh lookback after explicit reconciliation;
        // only a pinned recording can establish pre-interruption continuity.
        if self.live_key.is_some() {
            return true;
        }
        let mut decisions = self
            .view
            .events
            .iter()
            .filter(|e| e.kind == "strategyDecision");
        let mut expected = std::collections::VecDeque::<sma::Close>::new();
        let lookback = (strategy.configure)(&plan.parameters).lookback;
        let mut prior_end = 0;
        for range in &self.evaluated_ranges {
            if range.start < prior_end || range.start > range.end || range.end > self.cursor {
                return false;
            }
            prior_end = range.end;
            for tick in &set.frames[range.clone()] {
                let Some(frame) = set.at(tick, &self.view.instrument) else {
                    continue;
                };
                let Some(price) = frame.close_paise.filter(|_| !frame.close_only) else {
                    continue;
                };
                if frame.quote.is_none()
                    || decisions.next().and_then(|e| e.quote_time) != Some(frame.time)
                {
                    return false;
                }
                if expected
                    .back()
                    .is_some_and(|(time, _)| frame.time - *time != chrono::TimeDelta::minutes(1))
                {
                    expected.clear();
                }
                if expected.len() == lookback {
                    expected.pop_front();
                }
                expected.push_back((frame.time, price));
            }
        }
        !self.evaluated_ranges.is_empty() && decisions.next().is_none() && expected == self.closes
    }

    fn legacy(&self) -> bool {
        !self.tariff_pinned
    }

    fn tariff(&self) -> anyhow::Result<Tariff> {
        if self.legacy() {
            ensure!(
                self.view.tariff.unwrap_or_default() == Tariff::None,
                "Unpinned broker tariff"
            );
            return Ok(Tariff::None);
        }
        self.view.tariff.context("Missing pinned paper tariff")
    }

    fn account_tariff(&self) -> Option<Tariff> {
        // A closed pre-tariff run with no exposure is history, not a tariff selection.
        (self.tariff_pinned
            || self.active()
            || self.view.position_shares != 0
            || self.view.blocked_paise != 0
            || self.pending())
        .then(|| self.tariff().ok())
        .flatten()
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
            execution: if side == OrderSide::Buy {
                self.view
                    .deployment
                    .as_ref()
                    .map_or(Execution::Market {}, |plan| plan.execution)
            } else {
                Execution::Market {}
            },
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
        available: Option<i64>,
        runtime: &mut Runtime,
    ) -> anyhow::Result<()> {
        let tariff = self.tariff()?;
        let cap = self
            .view
            .orders
            .last()
            .and_then(|order| self.reservation_price(order.execution, self.reservation_ask));
        let order = self.view.orders.last_mut().context("No pending IOC")?;
        ensure!(order.status == OrderStatus::Pending, "IOC already settled");
        if !order.execution.activated(quote.ask_paise) {
            return Ok(());
        }
        if !order.execution.crosses(quote.ask_paise) {
            self.cancel_pending("The eligible quote exceeded the buy limit; no shares filled.");
            return Ok(());
        }
        if order.side == OrderSide::Buy
            && quote.ask_paise > cap.context("Missing reserved price")?
        {
            self.cancel_pending(
                "The eligible quote exceeded the reserved price; no shares filled.",
            );
            return Ok(());
        }
        let Some(available) = available else {
            order.status = OrderStatus::Rejected;
            self.event(
                "orderRejected",
                "Sale proceeds and free cash do not cover account charges.",
                Some(time),
            );
            return Ok(());
        };
        let side = match order.side {
            OrderSide::Buy => Side::Buy,
            OrderSide::Sell => Side::Sell,
        };
        let available_shares_before = match order.side {
            OrderSide::Buy => remaining.ask_shares,
            OrderSide::Sell => remaining.bid_shares,
        };
        // Native risk checks gross notional. Keep the fee estimate unavailable
        // even after releasing this order's hold for the dispatch check.
        let fee = match order.side {
            OrderSide::Buy => fees::estimate(tariff, order.requested_shares, quote.ask_paise)?,
            OrderSide::Sell => 0,
        };
        let matched = match runtime.matcher.match_ioc(
            &self.view.instrument,
            side,
            order.requested_shares as u64,
            Quote {
                bid_paise: quote.bid_paise as u64,
                ask_paise: quote.ask_paise as u64,
                bid_shares: remaining.bid_shares as u64,
                ask_shares: remaining.ask_shares as u64,
            },
            // Only this order's hold becomes spendable at dispatch.
            (available + order.reserved_paise)
                .saturating_sub(fee)
                .max(0),
        ) {
            Ok(matched) => matched,
            Err(error) => {
                let Some(denied) = error.downcast_ref::<nautilus_model::events::OrderDenied>()
                else {
                    return Err(error);
                };
                order.status = OrderStatus::Rejected;
                self.view.blocked_paise -= order.reserved_paise;
                order.reserved_paise = 0;
                self.event("orderRejected", denied.reason.to_string(), Some(time));
                return Ok(());
            }
        };
        ensure!(
            matched.canceled_shares
                == (order.requested_shares - available_shares_before).max(0) as u64,
            "native IOC result differs from remaining displayed liquidity"
        );
        for fill in matched.fills {
            let shares = i64::try_from(fill.shares)?;
            let price_paise = i64::try_from(fill.price_paise)?;
            ensure!(shares > 0 && shares <= order.requested_shares - order.filled_shares);
            let value = shares * price_paise;
            match order.side {
                OrderSide::Buy => {
                    ensure!(value <= order.reserved_paise);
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
                charges_paise: 0,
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

    fn can_consume(&self, set: &RecordingSet) -> bool {
        self.active()
            && self.has_source(set)
            && self.view.feed_status == FeedStatus::Available
            && (self.view.status != RunStatus::Paused || self.pending())
    }

    fn apply_frame(
        &mut self,
        frame: &Frame,
        index: usize,
        quote: TopOfBook,
        remaining: &mut TopOfBook,
        (spendable, sell_cash): (i64, Option<i64>),
        runtime: &mut Runtime,
    ) -> anyhow::Result<()> {
        self.tariff()?;
        if self.live_key.is_none()
            && self.view.status == RunStatus::Running
            && self.view.strategy.fixture().is_none()
        {
            match self.evaluated_ranges.last_mut() {
                Some(range) if range.end == self.cursor => range.end = index + 1,
                _ => self.evaluated_ranges.push(self.cursor..index + 1),
            }
        }
        self.cursor = index + 1;
        let had_pending = self.pending();
        if had_pending
            && self.view.strategy.fixture().is_none()
            && self
                .view
                .valuation_time
                .is_some_and(|prior| frame.time - prior > chrono::TimeDelta::minutes(1))
        {
            self.cancel_pending("The scheduled paper order expired across a gap in the recording.");
        }
        if self.pending() {
            let funds = if self.view.blocked_paise > 0 {
                Some(spendable)
            } else {
                sell_cash
            };
            self.execute(quote, remaining, frame.time, funds, runtime)?;
        } else if self.view.status == RunStatus::Closing && self.view.position_shares > 0 {
            self.place(
                OrderSide::Sell,
                self.view.position_shares,
                0,
                Some(frame.time),
            );
            self.execute(quote, remaining, frame.time, sell_cash, runtime)?;
        }
        if !frame.close_only && self.view.status == RunStatus::Running && self.has_build() {
            let decision = match self.decision(frame, quote, runtime) {
                Ok(decision) => decision,
                Err(error) => {
                    self.gap_unresolved |= self.pending();
                    self.interrupt(&format!("Paper strategy paused: {error}"), Some(frame.time));
                    None
                }
            };
            if !self.pending() && (!had_pending || self.view.strategy.fixture().is_none()) {
                match decision {
                    Some(OrderSide::Buy) => {
                        self.reserve_buy(frame.time, quote.ask_paise, spendable)?
                    }
                    Some(OrderSide::Sell) if self.view.position_shares > 0 => {
                        self.place(
                            OrderSide::Sell,
                            self.view.position_shares,
                            0,
                            Some(frame.time),
                        );
                    }
                    _ => {}
                }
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

    fn decision(
        &mut self,
        frame: &Frame,
        quote: TopOfBook,
        runtime: &mut Runtime,
    ) -> anyhow::Result<Option<OrderSide>> {
        if let Some((version, threshold)) = self.view.strategy.fixture() {
            let ceiling = self
                .view
                .deployment
                .as_ref()
                .and_then(|plan| plan.parameters.get("entryCeilingPaise"))
                .and_then(serde_json::Value::as_f64)
                .map_or(threshold, |price| price as i64);
            return Ok(recorded_entry::entry(
                version,
                frame.entry_one,
                frame.entry_two,
                quote.ask_paise,
                ceiling,
            )
            .then_some(OrderSide::Buy));
        }
        let Some(close) = frame.close_paise else {
            return Ok(None);
        };
        let Some((_, strategy)) = self.view.strategy.compiled() else {
            return Ok(None);
        };
        let plan = self
            .view
            .deployment
            .as_ref()
            .context("Missing deployment plan")?;
        let configured = (strategy.configure)(&plan.parameters);
        let close_time = if self.live_key.is_some() {
            DateTime::from_timestamp(frame.time.timestamp().div_euclid(60) * 60, 0)
                .context("Invalid close timestamp")?
        } else {
            frame.time
        };
        if self
            .closes
            .last()
            .is_some_and(|(prior, _)| close_time - *prior != chrono::TimeDelta::minutes(1))
        {
            self.closes.clear();
        }
        let decision = runtime.evaluate(self, configured, (close_time, close), frame.time)?;
        if self.closes.len() == configured.lookback {
            self.closes.remove(0);
        }
        self.closes.push((close_time, close));
        let (side, message) = match decision {
            CloseDecision::WarmingUp { consecutive } => (
                None,
                format!("Warming up: {consecutive}/{} closes", configured.lookback),
            ),
            CloseDecision::Hold { reason, metrics } => (
                None,
                format!("{reason}. {}", serde_json::to_string(&metrics)?),
            ),
            CloseDecision::Order { side, metrics } => {
                let order_side = match side {
                    SignalSide::Buy => OrderSide::Buy,
                    SignalSide::Sell => OrderSide::Sell,
                };
                (
                    Some(order_side),
                    format!("{side:?}. {}", serde_json::to_string(&metrics)?),
                )
            }
        };
        self.event("strategyDecision", message, Some(frame.time));
        Ok(side)
    }

    fn minimum_buy_price(&self) -> anyhow::Result<i64> {
        self.tariff()?.buy_hold(
            1,
            if self.view.strategy.fixture().is_some() {
                BUY_PRICE_CAP_PAISE
            } else {
                1
            },
        )
    }

    fn reservation_price(&self, execution: Execution, ask: Option<i64>) -> Option<i64> {
        if self.view.strategy.fixture().is_some() {
            return Some(BUY_PRICE_CAP_PAISE);
        }
        match execution {
            Execution::Limit { limit_paise } | Execution::StopLimit { limit_paise, .. } => {
                Some(limit_paise)
            }
            Execution::StopMarket { trigger_paise } => Some(ask?.max(trigger_paise)),
            Execution::Market {} => ask,
        }
    }

    fn reserve_buy(&mut self, time: DateTime<Utc>, ask: i64, spendable: i64) -> anyhow::Result<()> {
        let execution = self
            .view
            .deployment
            .as_ref()
            .map_or(Execution::default(), |plan| plan.execution);
        let price = self
            .reservation_price(execution, Some(ask))
            .expect("current ask supplied");
        let (shares, hold) =
            self.tariff()?
                .funded_buy(self.view.requested_shares, price, spendable)?;
        if shares > 0 {
            self.reservation_ask = Some(ask);
            self.place(OrderSide::Buy, shares, hold, Some(time));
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
                execution: self
                    .view
                    .deployment
                    .as_ref()
                    .map_or(Execution::Market {}, |plan| plan.execution),
            });
            self.event(
                "orderRejected",
                "Available paper buying power could not fund one share.",
                Some(time),
            );
        }
        Ok(())
    }

    fn interrupt(&mut self, reason: &str, time: Option<DateTime<Utc>>) {
        if self.live_key.is_some() {
            self.closes.clear();
        }
        if self.view.status == RunStatus::Running {
            self.view.status = RunStatus::Paused;
        }
        self.view.feed_status = FeedStatus::Interrupted;
        self.event("feedInterrupted", reason, time);
    }
}

struct ApiError(StatusCode, String);

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self(status, message.into())
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self(StatusCode::CONFLICT, message.into())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        eprintln!("paper-run transaction: {error:#}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Paper run could not be saved".into(),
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
        .route("/paper-runs/review", post(review))
        .route("/paper-runs/confirm", post(confirm))
        .route("/paper-runs/pause-all", post(pause_all))
        .route("/paper-runs/playback", post(reset_playback))
        .route("/paper-runs/{id}", get(detail))
        .route("/paper-runs/{id}/actions", post(change))
        .with_state(pool)
}

async fn load(pool: &PgPool) -> anyhow::Result<(Transaction<'_, Postgres>, AccountState)> {
    let mut tx = pool.begin().await?;
    let (initial_cash, playback) = lock_account(&mut tx).await?;
    let state = load_runs(&mut tx, initial_cash, playback).await?;
    Ok((tx, state))
}

async fn lock_account(tx: &mut PgConnection) -> anyhow::Result<(i64, Playback)> {
    let (initial_cash, playback): (i64, String) = sqlx::query_as(
        "SELECT initial_cash_paise, playback::text FROM paper_account WHERE id FOR UPDATE",
    )
    .fetch_one(tx)
    .await?;
    Ok((initial_cash, serde_json::from_str(&playback)?))
}

async fn load_runs(
    tx: &mut PgConnection,
    initial_cash: i64,
    playback: Playback,
) -> anyhow::Result<AccountState> {
    let states: Vec<String> = sqlx::query_scalar("SELECT state::text FROM paper_runs ORDER BY id")
        .fetch_all(tx)
        .await?;
    let runs = states
        .iter()
        .map(|state| serde_json::from_str(state))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AccountState {
        initial_cash,
        playback,
        runs,
    })
}

async fn read_account(pool: &PgPool) -> anyhow::Result<AccountState> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (initial_cash, playback): (i64, String) =
        sqlx::query_as("SELECT initial_cash_paise, playback::text FROM paper_account WHERE id")
            .fetch_one(&mut *tx)
            .await?;
    let state = load_runs(&mut tx, initial_cash, serde_json::from_str(&playback)?).await?;
    tx.commit().await?;
    Ok(state)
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
    if state
        .runs
        .iter()
        .any(|run| run.live_key.is_none() && run.active())
    {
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
        if run.live_key.is_none() && run.view.status == RunStatus::SoftClosed {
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

async fn list(
    State(pool): State<PgPool>,
    Query(query): Query<RunsQuery>,
) -> Result<Json<RunsResponse>, ApiError> {
    Ok(Json(read_account(&pool).await?.page(query.before)))
}

async fn detail(
    State(pool): State<PgPool>,
    Path(id): Path<i64>,
) -> Result<Json<RunResponse>, ApiError> {
    Ok(Json(read_account(&pool).await?.one(id)?))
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
    if input.strategy.fixture().is_none() || !is_fixture_recording(recording()) {
        return Err(ApiError::conflict(
            "Start this strategy from Strategies so the build and inputs can be reviewed",
        ));
    }
    let sources = recording().sources.values().collect::<Vec<_>>();
    create(&pool, input, None, &sources, None).await
}

struct ValidatedSelection {
    definition: &'static trend_buddy_strategy_core::settings::Definition,
    parameters: serde_json::Map<String, serde_json::Value>,
    symbols: Vec<String>,
}

impl ValidatedSelection {
    fn check_fixed_symbol(&self) -> Result<(), ApiError> {
        if let Some(symbol) = self.definition.fixed_symbol
            && (self.symbols.len() != 1 || self.symbols[0] != symbol)
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("Choose {symbol} as the only stock"),
            ));
        }
        Ok(())
    }
}

struct Resolved<'a> {
    strategy: Strategy,
    parameters: serde_json::Map<String, serde_json::Value>,
    sources: Vec<&'a Recording>,
}

impl Selection {
    fn validate(self) -> Result<ValidatedSelection, ApiError> {
        let definition = strategies::definition(&self.strategy, self.version).ok_or_else(|| {
            ApiError::new(StatusCode::NOT_FOUND, "Strategy version is unavailable")
        })?;
        let parameters = definition
            .resolve(self.parameters)
            .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))?;
        let symbols = self.symbols;
        if !(1..=100).contains(&symbols.len())
            || symbols
                .iter()
                .any(|symbol| !crate::providers::symbol_valid(symbol))
            || symbols.iter().collect::<BTreeSet<_>>().len() != symbols.len()
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Choose 1 to 100 distinct NSE equity symbols",
            ));
        }
        Ok(ValidatedSelection {
            definition,
            parameters,
            symbols,
        })
    }

    fn resolve<'a>(self, set: &'a RecordingSet) -> Result<Resolved<'a>, ApiError> {
        let selection = self.validate()?;
        let definition = selection.definition;
        if strategies::HISTORICAL.iter().any(|item| {
            item.definition.id == definition.id && item.definition.version == definition.version
        }) {
            return Err(ApiError::conflict(format!(
                "{}: no current source is connected for {}",
                selection.symbols.join(", "),
                definition.requires
            )));
        }
        let strategy = if definition.id == recorded_entry::DEFINITIONS[0].id {
            match definition.version {
                1 => Strategy::EntryOne,
                2 => Strategy::EntryTwo,
                _ => {
                    return Err(ApiError::conflict(
                        "The recorded fixture version is unavailable",
                    ));
                }
            }
        } else {
            Strategy::Compiled(format!("{}@{}", definition.id, definition.version))
        };
        let instruments: BTreeSet<_> = selection
            .symbols
            .iter()
            .map(|symbol| format!("{symbol}.NSE"))
            .collect();
        let mut sources = Vec::new();
        let mut missing = Vec::new();
        for instrument in &instruments {
            match set.sources.get(instrument) {
                Some(source) => sources.push(source),
                None => missing.push(instrument.trim_end_matches(".NSE")),
            }
        }
        if !missing.is_empty() {
            return Err(ApiError::conflict(format!(
                "{}: no paper quote source is connected. Connect a source in workspace configuration; deployment picks it automatically.",
                missing.join(", ")
            )));
        }
        selection.check_fixed_symbol()?;
        let parameters = selection.parameters;
        if let Some((_, compiled)) = strategy.compiled() {
            let required = (compiled.configure)(&parameters).lookback;
            for tape in &sources {
                let mut consecutive = 0;
                let mut prior = None;
                let mut longest = 0;
                for frame in tape.frames.iter().take_while(|frame| !frame.close_only) {
                    if frame.quote.is_none() {
                        prior = None;
                        consecutive = 0;
                    } else if frame.close_paise.is_some() {
                        consecutive = if prior
                            .is_some_and(|time| frame.time - time == chrono::TimeDelta::minutes(1))
                        {
                            consecutive + 1
                        } else {
                            1
                        };
                        prior = Some(frame.time);
                        longest = longest.max(consecutive);
                    }
                }
                if longest < required {
                    return Err(ApiError::conflict(format!(
                        "{}: this recording has {longest} consecutive one-minute closes; {} needs {required} to warm up.",
                        tape.instrument, definition.label
                    )));
                }
            }
        } else if strategy.fixture().is_none() {
            return Err(ApiError::conflict(format!(
                "{} has no compiled backtest evaluator",
                definition.label
            )));
        } else if !is_fixture_recording(set) {
            return Err(ApiError::conflict(
                "The bundled synthetic fixture is not the configured paper recording",
            ));
        }
        Ok(Resolved {
            strategy,
            parameters,
            sources,
        })
    }
}

fn is_fixture_recording(tape: &RecordingSet) -> bool {
    static HASH: OnceLock<String> = OnceLock::new();
    tape.hash
        == *HASH.get_or_init(|| {
            format!(
                "{:x}",
                Sha256::digest(include_bytes!("paper_recording.json"))
            )
        })
}

#[derive(Deserialize)]
struct Mode {
    #[serde(default)]
    replay: bool,
}

async fn review(
    State(pool): State<PgPool>,
    Query(mode): Query<Mode>,
    broker: Option<axum::Extension<Arc<Zerodha>>>,
    Json(selection): Json<Selection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let label =
        strategies::definition(&selection.strategy, selection.version).map(|item| item.label);
    if !mode.replay {
        let review = live::review(&pool, broker.map(|extension| extension.0), selection).await?;
        return Ok(Json(serde_json::json!({
            "strategy": review.strategy.name(), "label": label, "fixture": false,
            "parameters": review.parameters, "feedRevision": review.revision, "feedHash": review.hash,
            "instrument": review.keys.keys().cloned().collect::<Vec<_>>().join(", "),
            "sources": review.keys.keys().map(|instrument| serde_json::json!({
                "instrument": instrument, "revision": review.revision
            })).collect::<Vec<_>>(),
            "build": review.strategy.build(), "incoming": true, "marketOpen": review.open,
        })));
    }
    let tape = recording();
    let Resolved {
        strategy,
        parameters,
        sources,
    } = selection.resolve(tape)?;
    Ok(Json(serde_json::json!({
        "strategy": strategy.name(),
        "label": label,
        "fixture": strategy.fixture().is_some(),
        "parameters": parameters,
        "instrument": sources.iter().map(|source| source.instrument.as_str()).collect::<Vec<_>>().join(", "),
        "sources": sources.iter().map(|source| serde_json::json!({ "instrument": source.instrument, "revision": source.revision })).collect::<Vec<_>>(),
        "feedRevision": tape.revision,
        "feedHash": tape.hash,
        "build": strategy.build(),
    })))
}

async fn confirm(
    State(pool): State<PgPool>,
    Query(mode): Query<Mode>,
    broker: Option<axum::Extension<Arc<Zerodha>>>,
    Json(input): Json<Confirm>,
) -> Result<(StatusCode, Json<RunResponse>), ApiError> {
    if !mode.replay {
        let review =
            live::review(&pool, broker.map(|extension| extension.0), input.selection).await?;
        if review.strategy.build() != Some(input.build.as_str()) || review.hash != input.feed_hash {
            return Err(ApiError::conflict(
                "The strategy build or live source changed. Reload deployment review.",
            ));
        }
        input.execution.validate_buy(false)?;
        let plan = PaperPlan {
            build: input.build,
            feed_hash: input.feed_hash,
            parameters: review.parameters,
            execution: input.execution,
        };
        return create(
            &pool,
            Start {
                tariff: input.tariff,
                strategy: review.strategy,
                allocation_paise: input.allocation_paise,
                shares: input.shares,
            },
            Some(plan),
            &review.sources.iter().collect::<Vec<_>>(),
            Some((&review.keys, review.open)),
        )
        .await;
    }
    let tape = recording();
    let Resolved {
        strategy,
        parameters,
        sources,
    } = input.selection.resolve(tape)?;
    if strategy.build() != Some(input.build.as_str()) || input.feed_hash != tape.hash {
        return Err(ApiError::conflict(
            "The build or recording changed. Reload deployment review.",
        ));
    }
    let fixture = strategy.fixture().is_some();
    input.execution.validate_buy(fixture)?;
    if fixture && input.allocation_paise < input.tariff.buy_hold(1, BUY_PRICE_CAP_PAISE)? {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Allocate enough for one share at the ₹1,520 synthetic price cap plus estimated charges",
        ));
    }
    let plan = PaperPlan {
        build: input.build,
        feed_hash: input.feed_hash,
        parameters,
        execution: input.execution,
    };
    create(
        &pool,
        Start {
            tariff: input.tariff,
            strategy,
            allocation_paise: input.allocation_paise,
            shares: input.shares,
        },
        Some(plan),
        &sources,
        None,
    )
    .await
}

async fn create(
    pool: &PgPool,
    input: Start,
    deployment: Option<PaperPlan>,
    sources: &[&Recording],
    incoming: Option<(&BTreeMap<String, String>, bool)>,
) -> Result<(StatusCode, Json<RunResponse>), ApiError> {
    let (mut tx, mut state) = load(pool).await?;
    state.verify_account()?;
    if state
        .runs
        .iter()
        .find_map(StoredRun::account_tariff)
        .is_some_and(|tariff| tariff != input.tariff)
    {
        return Err(ApiError::conflict(
            "This paper account is pinned to a different tariff.",
        ));
    }
    validate_allocation(input.allocation_paise, state.initial_cash)?;
    let maximum = if input.strategy.fixture().is_some() {
        MAX_SHARES
    } else {
        i64::from(i32::MAX)
    };
    if !(1..=maximum).contains(&input.shares) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("Shares must be between 1 and {maximum}"),
        ));
    }
    if incoming.is_none()
        && (!state.playback.started
            || !state.playback.matches_current()
            || state.playback.interrupted
            || state.playback.entry_exhausted())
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
    if incoming.is_none() {
        let next_time = recording().frames[state.playback.cursor].time;
        for source in sources {
            if !source
                .frames
                .iter()
                .any(|frame| frame.time >= next_time && !frame.close_only && frame.quote.is_some())
            {
                return Err(ApiError::conflict(format!(
                    "{}: no entry quotes remain in this playback. Restart the recording.",
                    source.instrument
                )));
            }
        }
    }
    let count = sources.len() as i64;
    if input.allocation_paise < count {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Allocate at least one paise per stock",
        ));
    }
    let mut first = None;
    for (index, source) in sources.iter().enumerate() {
        let allocation_paise = input.allocation_paise / count
            + i64::from((index as i64) < input.allocation_paise % count);
        let mut run = StoredRun::new(Start {
            tariff: input.tariff,
            strategy: input.strategy.clone(),
            allocation_paise,
            shares: input.shares,
        });
        if let Some((keys, open)) = incoming {
            run.live_key = keys.get(&source.instrument).cloned();
            run.view.feed_status = if open {
                FeedStatus::WaitingForData
            } else {
                FeedStatus::WaitingForMarket
            };
            run.view.events.clear();
            run.event(
                "runStarted",
                format!(
                    "Paper deployment pinned to {}. Waiting for fresh market inputs.",
                    source.revision
                ),
                None,
            );
        } else {
            run.cursor = state.playback.cursor;
            run.evaluated_ranges[0] = run.cursor..run.cursor;
        }
        run.view.instrument.clone_from(&source.instrument);
        run.view.feed_revision.clone_from(&source.revision);
        run.view.deployment = deployment.clone().map(|mut plan| {
            plan.feed_hash.clone_from(&source.hash);
            plan
        });
        let key = if input.strategy.fixture().is_some() {
            input.strategy.name().to_owned()
        } else {
            format!("{}/{}", input.strategy.name(), source.instrument)
        };
        run.view.id = sqlx::query_scalar(
            "INSERT INTO paper_runs (strategy, strategy_active, state)
             VALUES ($1, true, '{}'::jsonb) RETURNING id",
        )
        .bind(key)
        .fetch_one(&mut *tx)
        .await?;
        let leader = *first.get_or_insert(run.view.id);
        run.view.pool_run_id = (count > 1).then_some(leader);
        save(&mut tx, &run).await?;
        state.runs.push(run);
    }
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(state.one(first.expect("review resolved sources"))?),
    ))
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
    if matches!(
        change.action,
        Action::Resume | Action::Reconcile | Action::SquareOff | Action::SetAllocation
    ) {
        state.verify_account()?;
    }
    let run = &state.runs[index];
    let exposure_before_order =
        state.strategy_exposure(&run.view.strategy, &run.view.instrument) - run.view.blocked_paise;
    if let Some(amount) = change.allocation_paise {
        validate_allocation(amount, state.initial_cash)?;
    }
    let action = change.action;
    if matches!(action, Action::Resume) && run.view.status == RunStatus::Paused && !run.has_build()
    {
        return Err(ApiError::conflict(
            "The pinned strategy build is unavailable. You can still close the run.",
        ));
    }
    let incoming = run.live_key.is_some();
    if matches!(action, Action::Resume)
        && run.view.status == RunStatus::Paused
        && !run.verified_history(recording())
    {
        return Err(ApiError::conflict(
            "Cannot verify paper closes and execution history. The strategy must stay paused.",
        ));
    }
    if !incoming
        && matches!(action, Action::Resume | Action::SquareOff)
        && (!state.playback.matches_current() || !run.has_recording())
    {
        return Err(ApiError::conflict(
            "The pinned quote recording is unavailable. Soft close the run to retain its holdings",
        ));
    }
    let run = &mut state.runs[index];
    if !incoming
        && matches!(action, Action::Reconcile | Action::Resume)
        && run.cursor < state.playback.cursor
    {
        run.gap_unresolved = true;
    }
    apply_change(run, change, exposure_before_order)?;
    if incoming && matches!(action, Action::Resume) {
        run.closes.clear();
        run.view.feed_status = FeedStatus::WaitingForData;
    } else if matches!(action, Action::Resume) {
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
    if !incoming && matches!(action, Action::SquareOff) && run.view.status == RunStatus::Closing {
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
        && run.view.allocation_paise - exposure_before_order < run.minimum_buy_price()?
    {
        return Err(ApiError::conflict(
            "Increase the strategy allocation before resuming",
        ));
    }
    match change.action {
        Action::CancelOrder
            if run.pending()
                && run.view.orders.last().map(|order| order.id) == change.expected_order_id =>
        {
            run.cancel_pending("The trader canceled the pending paper order.");
        }
        Action::CancelOrder => {
            return Err(ApiError::conflict(
                "That paper order is no longer open. Refresh before trying again.",
            ));
        }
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
                    FeedStatus::Available
                        | FeedStatus::AwaitingReview
                        | FeedStatus::WaitingForMarket
                        | FeedStatus::WaitingForData
                ) =>
        {
            if run.view.status == RunStatus::Paused {
                run.view.status = RunStatus::Running;
            }
            run.view.feed_status = FeedStatus::Available;
            run.event("runResumed", "Paper quote processing resumed.", None);
        }
        Action::SoftClose if run.active() => {
            run.cancel_pending("Canceled the undispatched IOC and released its reservation.");
            run.view.status = RunStatus::SoftClosed;
            if run.view.soft_close_snapshot.is_none() {
                run.view.soft_close_snapshot = Some(SoftCloseSnapshot {
                    charges_paise: Some(run.view.charges_paise),
                    order_count: Some(run.view.orders.len()),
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
                    "Square-off will use upcoming eligible bids for this run's shares.",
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
                let order = run.view.orders.last().expect("pending order exists");
                let price = run
                    .reservation_price(order.execution, run.reservation_ask)
                    .context("Missing reserved price")?;
                let (new_shares, hold) =
                    run.tariff()?
                        .funded_buy(order.requested_shares, price, remaining)?;
                if new_shares == 0 {
                    run.cancel_pending("Allocation reduction canceled the undispatched buy.");
                } else {
                    let order = run.view.orders.last_mut().expect("pending order exists");
                    order.requested_shares = new_shares;
                    order.reserved_paise = hold;
                    run.view.blocked_paise = order.reserved_paise;
                    run.event("orderAmended", format!("Allocation reduction resized the undispatched buy to {new_shares} shares."), None);
                }
            }
            if remaining < run.minimum_buy_price()? {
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

async fn recover_runs(pool: &PgPool) -> anyhow::Result<()> {
    let (mut tx, mut state) = load(pool).await?;
    for run in &mut state.runs {
        let mut changed = false;
        if run.view.status == RunStatus::Running && !run.has_build() {
            run.view.status = RunStatus::Paused;
            run.event(
                "buildUnavailable",
                "The pinned strategy build is unavailable. This run can still be closed.",
                None,
            );
            changed = true;
        }
        if run.live_key.is_none()
            && run.active()
            && (!state.playback.matches_current() || !run.has_recording())
        {
            run.interrupt("The pinned quote recording is unavailable. Soft close to keep the existing evidence and positions.", None);
            changed = true;
        } else if run.active()
            && matches!(
                run.view.feed_status,
                FeedStatus::Available | FeedStatus::WaitingForMarket | FeedStatus::WaitingForData
            )
        {
            run.gap_unresolved |= run.pending();
            run.interrupt("Paper worker restarted. Review the committed cursor, orders, and reservations before resuming.", None);
            changed = true;
        }
        if changed {
            save(&mut tx, run).await?;
        }
    }
    if state.runs.iter().any(|run| {
        run.live_key.is_none() && run.active() && run.view.feed_status == FeedStatus::Interrupted
    }) {
        state.playback.interrupted = true;
        save_playback(&mut tx, &state.playback).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn start_worker(pool: PgPool, broker: Option<Arc<Zerodha>>) -> anyhow::Result<()> {
    recover_runs(&pool).await?;
    tokio::spawn(live::worker(pool.clone(), broker));
    tokio::spawn(async move {
        let mut runtime = Runtime::default();
        let mut interval = tokio::time::interval(PAUSE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Err(error) = tick(&pool, &mut runtime).await {
                eprintln!("paper quote worker: {error:#}");
            }
        }
    });
    Ok(())
}

async fn tick(pool: &PgPool, runtime: &mut Runtime) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let (initial_cash, playback) = lock_account(&mut tx).await?;
    if !playback.started || playback.interrupted || !playback.matches_current() {
        tx.commit().await?;
        return Ok(());
    }
    // A conservative check under the account lock; advance still validates each recording pin.
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM paper_runs
             WHERE state #>> '{view,feedStatus}' = 'available'
               AND (state #>> '{view,status}' IN ('running', 'closing')
                    OR (state #>> '{view,status}' = 'paused'
                        AND state #>> '{view,orders,-1,status}' = 'pending'))
         )",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !eligible {
        tx.commit().await?;
        return Ok(());
    }
    let mut state = load_runs(&mut tx, initial_cash, playback).await?;
    let cursor = state.playback.cursor;
    // Do not reuse native state after a failed save, commit or canceled future.
    let mut pending = std::mem::take(runtime);
    let changed = state.advance_recordings(recording(), &mut pending)?;
    let dirty = cursor != state.playback.cursor || !changed.is_empty();
    for index in changed {
        save(&mut tx, &state.runs[index]).await?;
    }
    if dirty {
        save_playback(&mut tx, &state.playback).await?;
    }
    tx.commit().await?;
    *runtime = pending;
    Ok(())
}

impl AccountState {
    #[cfg(test)]
    fn advance(&mut self) -> anyhow::Result<Vec<usize>> {
        self.advance_recordings(recording(), &mut Runtime::default())
    }

    fn advance_recordings(
        &mut self,
        set: &RecordingSet,
        runtime: &mut Runtime,
    ) -> anyhow::Result<Vec<usize>> {
        let mut changed = Vec::new();
        if !self.playback.started
            || !self.playback.matches(set)
            || self.playback.interrupted
            || !self.runs.iter().any(|run| run.can_consume(set))
        {
            return Ok(changed);
        }
        let index = self.playback.cursor;
        let frame = set.frames.get(index);
        if frame.is_none()
            || (index >= set.entry_end
                && !self
                    .runs
                    .iter()
                    .any(|run| run.view.status == RunStatus::Closing && run.can_consume(set)))
        {
            for (run_index, run) in self.runs.iter_mut().enumerate() {
                if run.can_consume(set) {
                    run.view.feed_status = FeedStatus::Exhausted;
                    run.cancel_pending(
                        "Canceled the pending paper order because the recording ended.",
                    );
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
        if self.runs.iter().any(|run| {
            run.can_consume(set)
                && set
                    .at(frame, &run.view.instrument)
                    .is_some_and(|frame| frame.quote.is_none())
        }) {
            self.playback.interrupted = true;
            for (run_index, run) in self.runs.iter_mut().enumerate() {
                if run.live_key.is_none()
                    && run.active()
                    && run.view.feed_status == FeedStatus::Available
                {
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
        }
        runtime.retain(
            self.runs
                .iter()
                .filter(|run| run.live_key.is_none() && run.can_consume(set)),
        )?;
        runtime.matcher.next_frame();
        let mut books = BTreeMap::new();
        for run_index in 0..self.runs.len() {
            let run = &self.runs[run_index];
            let Some(observation) = set.at(frame, &run.view.instrument) else {
                continue;
            };
            let Some(quote) = observation.quote else {
                continue;
            };
            if run.can_consume(set) {
                if observation.close_only && run.view.status != RunStatus::Closing {
                    continue;
                }
                self.playback.latest_quote_time = Some(frame.time);
                let remaining = books.entry(run.view.instrument.clone()).or_insert(quote);
                changed.extend(self.process_frame(
                    run_index,
                    observation,
                    index,
                    quote,
                    remaining,
                    runtime,
                )?);
            } else if run.has_source(set) && run.view.position_shares > 0 {
                self.runs[run_index].mark(quote.bid_paise, frame.time);
            } else {
                continue;
            }
            changed.push(run_index);
        }
        changed.sort_unstable();
        changed.dedup();
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_run(strategy: Strategy) -> StoredRun {
        StoredRun::new(Start {
            tariff: Tariff::None,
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

    #[test]
    fn paper_history_pages_keep_old_open_runs_in_the_overview() {
        let state = || {
            account(
                (1..=60)
                    .map(|id| {
                        let mut run = test_run(Strategy::EntryOne);
                        run.view.id = id;
                        if id != 2 {
                            run.view.status = RunStatus::SquaredOff;
                        }
                        run
                    })
                    .collect(),
            )
        };
        let ids = |page: &RunsResponse| page.runs.iter().map(|run| run.id).collect::<Vec<_>>();
        let recent = state().list();
        assert_eq!(ids(&recent), (36..=60).rev().chain([2]).collect::<Vec<_>>());
        assert_eq!(recent.older_before, Some(36));
        let older = state().page(recent.older_before);
        assert_eq!(ids(&older), (11..=35).rev().collect::<Vec<_>>());
        assert_eq!(older.older_before, Some(11));
        let oldest = state().page(older.older_before);
        assert_eq!(ids(&oldest), (1..=10).rev().collect::<Vec<_>>());
        assert_eq!(oldest.older_before, None);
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
                expected_order_id: None,
            },
            run.cost_paise,
        )
        .is_ok()
    }

    #[test]
    fn paper_execution_types_use_only_eligible_recorded_quotes() {
        let cases = [
            (Execution::Market {}, OrderStatus::Partial, 8),
            (
                Execution::Limit {
                    limit_paise: 150_000,
                },
                OrderStatus::Canceled,
                0,
            ),
            (
                Execution::Limit {
                    limit_paise: 150_050,
                },
                OrderStatus::Partial,
                8,
            ),
            (
                Execution::StopLimit {
                    trigger_paise: 150_000,
                    limit_paise: 150_000,
                },
                OrderStatus::Canceled,
                0,
            ),
            (
                Execution::StopMarket {
                    trigger_paise: 150_050,
                },
                OrderStatus::Partial,
                8,
            ),
            (
                Execution::StopMarket {
                    trigger_paise: 150_100,
                },
                OrderStatus::Pending,
                0,
            ),
        ];
        for (execution, expected, shares) in cases {
            assert!(execution.validate_buy(true).is_ok());
            let mut run = test_run(Strategy::EntryOne);
            run.view.deployment = Some(PaperPlan {
                build: recorded_entry::build().into(),
                feed_hash: recording().hash.clone(),
                parameters: serde_json::Map::new(),
                execution,
            });
            let mut state = account(vec![run]);
            state.advance().unwrap();
            let checkpoint = serde_json::to_string(&state.runs[0]).unwrap();
            state.runs[0] = serde_json::from_str(&checkpoint).unwrap();
            state.advance().unwrap();
            let run = &state.runs[0];
            assert_eq!(run.view.position_shares, shares, "{execution:?}");
            assert!(run.view.orders[0].status == expected, "{execution:?}");
            assert_eq!(run.view.blocked_paise > 0, expected == OrderStatus::Pending);
        }
        assert!(
            Execution::Limit {
                limit_paise: 150_001
            }
            .validate_buy(true)
            .is_err()
        );
        assert!(
            Execution::StopLimit {
                trigger_paise: 150_050,
                limit_paise: 150_000
            }
            .validate_buy(true)
            .is_err()
        );
        assert!(
            serde_json::from_str::<Execution>(r#"{"type":"market","limitPaise":150000}"#).is_err()
        );
    }

    #[test]
    fn incoming_sma_waits_for_consecutive_published_closes_after_a_gap() -> anyhow::Result<()> {
        let start = DateTime::parse_from_rfc3339("2026-01-06T03:46:02Z")?.to_utc();
        let mut runtime = Runtime::default();
        let mut run = test_run(Strategy::Compiled("infosys-sma-cross-v1@1".into()));
        run.live_key = Some("NSE_EQ|TEST".into());
        run.view.deployment = Some(PaperPlan {
            build: run.view.strategy.build().unwrap().into(),
            parameters: serde_json::from_value(serde_json::json!({"fastPeriod":1,"slowPeriod":2}))?,
            feed_hash: "incoming".into(),
            execution: Execution::Market {},
        });
        let quote = TopOfBook {
            bid_paise: 100,
            ask_paise: 100,
            bid_shares: 1,
            ask_shares: 1,
        };
        for (minute, price) in [(0, 100), (1, 90), (3, 110), (4, 90), (5, 110)] {
            if minute == 3 {
                runtime.retain([])?;
                run.view.id = 3;
            }
            let frame = Frame {
                time: start + chrono::TimeDelta::minutes(minute),
                quote: Some(quote),
                entry_one: false,
                entry_two: false,
                close_only: false,
                close_paise: Some(price),
            };
            runtime.retain([&run])?;
            run.apply_frame(
                &frame,
                minute as usize,
                quote,
                &mut quote.clone(),
                (1000, Some(1000)),
                &mut runtime,
            )?;
            assert_eq!(run.pending(), minute == 5);
            if minute == 3 {
                assert_eq!(
                    run.view.events.last().unwrap().message,
                    "Warming up: 1/2 closes"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn discovered_sma_trades_bel_from_closes_and_fills_on_later_quotes() -> anyhow::Result<()> {
        use serde_json::json;
        let start = DateTime::parse_from_rfc3339("2026-01-06T03:46:00Z")?.to_utc();
        let frames = [100, 100, 100, 100, 90, 120, 120, 80, 80]
            .into_iter()
            .enumerate()
            .map(|(i, price)| json!({
                "time": start + chrono::TimeDelta::minutes(i as i64),
                "closePaise": price * 100,
                "quote": {"bidPaise": 10000, "askPaise": 10000, "bidShares": 11, "askShares": 11}
            }))
            .collect::<Vec<_>>();
        let tape = parse_recording(&serde_json::to_vec(&json!({
            "revision": "bel-test", "instrument": "BEL.NSE", "frames": frames
        }))?)?;
        let selection = || {
            serde_json::from_value::<Selection>(json!({
                "strategy": "infosys-sma-cross-v1", "version": 1, "symbols": ["BEL"],
                "parameters": {"fastPeriod": 2, "slowPeriod": 5}
            }))
            .unwrap()
        };
        let error = selection().resolve(recording()).err().unwrap();
        assert_eq!(error.0, StatusCode::CONFLICT);
        assert!(error.1.contains("BEL: no paper quote source"));
        let set = RecordingSet::new(vec![tape])?;
        let Resolved {
            strategy,
            parameters,
            sources,
        } = selection()
            .resolve(&set)
            .map_err(|error| anyhow!(error.1))?;
        let tape = sources[0];
        let build = strategy.build().unwrap().to_owned();
        let mut run = test_run(strategy);
        run.view.instrument.clone_from(&tape.instrument);
        run.view.feed_revision.clone_from(&tape.revision);
        run.view.deployment = Some(PaperPlan {
            build,
            feed_hash: tape.hash.clone(),
            parameters,
            execution: Execution::Market {},
        });
        let mut short: StoredRun = serde_json::from_value(serde_json::to_value(&run)?)?;
        short.view.id = 2;
        short
            .view
            .deployment
            .as_mut()
            .unwrap()
            .parameters
            .insert("slowPeriod".into(), json!(3));
        short.view.requested_shares = 1;
        let mut runtime = Runtime::default();
        for (i, frame) in tape.frames.iter().enumerate() {
            runtime.matcher.next_frame();
            let quote = frame.quote.unwrap();
            let mut remaining = quote;
            if i == 3 {
                // A neighboring deployment has lost its pinned plan.
                let mut broken: StoredRun = serde_json::from_value(serde_json::to_value(&run)?)?;
                broken.view.id = 3;
                broken.view.deployment = None;
                broken.apply_frame(
                    frame,
                    i,
                    quote,
                    &mut remaining,
                    (100_000, Some(100_000)),
                    &mut runtime,
                )?;
                assert!(broken.view.status == RunStatus::Paused);
                assert!(broken.view.feed_status == FeedStatus::Interrupted);
                assert!(
                    broken
                        .view
                        .events
                        .last()
                        .unwrap()
                        .message
                        .contains("Missing deployment plan")
                );
            }
            runtime.retain([&short, &run])?;
            short.apply_frame(
                frame,
                i,
                quote,
                &mut remaining,
                (100_000, Some(100_000)),
                &mut runtime,
            )?;
            run.apply_frame(
                frame,
                i,
                quote,
                &mut remaining,
                (100_000, Some(100_000)),
                &mut runtime,
            )?;
            match i {
                0..=4 => assert!(run.view.orders.is_empty()),
                5 | 7 => assert!(run.pending()),
                6 => assert_eq!(run.view.position_shares, 10),
                8 => assert_eq!(run.view.position_shares, 0),
                _ => unreachable!(),
            }
            let saved = serde_json::to_value(&run)?;
            assert!(saved.get("close_state").is_none());
            run = serde_json::from_value(saved)?;
            assert!(run.verified_history(&set));
            if i == 5 {
                assert!(run.verified_orders());
                let mut missing: StoredRun = serde_json::from_value(serde_json::to_value(&run)?)?;
                missing.reservation_ask = None;
                assert!(!missing.verified_orders());
            }
            if i == 4 {
                let mut legacy = serde_json::to_value(&run)?;
                legacy.as_object_mut().unwrap().remove("closes");
                legacy["close_state"] = json!([frame.time, {"fast":2,"slow":5,"closes":[10000,10000,10000,10000,9000],"previous":-1}]);
                let old: StoredRun = serde_json::from_value(legacy)?;
                assert_eq!(
                    old.view.events.last().unwrap().message,
                    run.view.events.last().unwrap().message
                );
                assert!(!old.verified_history(&set));
                let mut missing: StoredRun = serde_json::from_value(serde_json::to_value(&run)?)?;
                missing.view.events.pop();
                assert!(!missing.verified_history(&set));
                missing.closes.pop();
                assert!(!missing.verified_history(&set));
                missing
                    .view
                    .events
                    .retain(|event| event.kind != "strategyDecision");
                missing.closes.clear();
                assert!(!missing.verified_history(&set));
                let mut revised: StoredRun = serde_json::from_value(serde_json::to_value(&run)?)?;
                revised.view.deployment.as_mut().unwrap().feed_hash = "changed".into();
                assert!(!revised.verified_history(&set));
                assert!(run.verified_history(&set));
                run.interrupt("Restart", None);
                assert!(action(&mut run, Action::Reconcile));
                assert!(action(&mut run, Action::Resume));
                assert!(run.view.orders.is_empty());
                runtime = Runtime::default();
            }
        }
        use trend_buddy_strategy_core::replay::{NativeCandle, NativeEvent};
        let candles: Vec<_> = tape
            .frames
            .iter()
            .map(|f| {
                let close = f.close_paise.unwrap();
                NativeCandle {
                    time: f.time.timestamp() - 60,
                    open_paise: 10_000,
                    high_paise: close.max(10_000),
                    low_paise: close.min(10_000),
                    close_paise: close,
                    volume: 11,
                }
            })
            .collect();
        for (paper, slow_period) in [(&run, 5), (&short, 3)] {
            let historical = crate::backtests::run_backtest(
                tape.instrument.parse()?,
                &candles,
                candles[0].time,
                candles.last().unwrap().time + 60,
                crate::backtests::NativeConfig {
                    fast_period: 2,
                    slow_period,
                },
            )?;
            let decisions = historical
                .iter()
                .flat_map(|frame| {
                    frame.events.iter().filter_map(move |e| {
                        let message = match e {
                            NativeEvent::Skipped {
                                consecutive_candles,
                                required_candles,
                                ..
                            } => format!(
                                "Warming up: {consecutive_candles}/{required_candles} closes"
                            ),
                            NativeEvent::Hold { reason, metrics } => {
                                format!("{reason}. {}", json!(metrics))
                            }
                            NativeEvent::Signal { side, metrics } => {
                                format!("{side:?}. {}", json!(metrics))
                            }
                            _ => return None,
                        };
                        Some((frame.time, message))
                    })
                })
                .collect::<Vec<_>>();
            let actual = paper
                .view
                .events
                .iter()
                .filter(|e| e.kind == "strategyDecision")
                .map(|e| (e.quote_time.unwrap().timestamp(), e.message.clone()))
                .collect::<Vec<_>>();
            assert_eq!(actual, decisions, "slow period {slow_period}");
            if slow_period == 3 {
                let fills = historical
                    .iter()
                    .flat_map(|f| &f.events)
                    .filter_map(|e| match e {
                        NativeEvent::Fill {
                            price_paise,
                            shares,
                            side,
                            ..
                        } => Some((format!("{side:?}"), *price_paise, *shares)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let paper_fills = paper
                    .view
                    .orders
                    .iter()
                    .flat_map(|order| {
                        order.fills.iter().map(move |f| {
                            (
                                if order.side == OrderSide::Buy {
                                    "Buy"
                                } else {
                                    "Sell"
                                }
                                .to_owned(),
                                f.price_paise as u64,
                                f.shares as u64,
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                assert_eq!(paper_fills, fills);
            }
        }
        assert_eq!(run.view.orders[0].fills[0].quote_time, tape.frames[6].time);
        assert_eq!(run.view.orders[1].fills[0].quote_time, tape.frames[8].time);
        assert_eq!(
            run.view
                .events
                .iter()
                .filter(|event| event.kind == "strategyDecision")
                .count(),
            9
        );
        Ok(())
    }

    #[test]
    fn pool_resolves_and_matches_each_stock_against_its_own_quotes() -> anyhow::Result<()> {
        use serde_json::json;
        let start = DateTime::parse_from_rfc3339("2026-01-06T03:46:00Z")?.to_utc();
        let tape = |instrument: &str, price: i64, size: i64, offset: i64| {
            let frames: Vec<_> = [100, 100, 100, 100, 90, 120, 120]
                .into_iter().enumerate().flat_map(|(i, close)| {
                    // Extra quote-only ticks on the second source do not interrupt the first.
                    let time = start + chrono::TimeDelta::seconds(i as i64 * 60);
                    let quote = json!({"bidPaise": price, "askPaise": price, "bidShares": size, "askShares": size});
                    let mut frames = vec![json!({"time": time, "closePaise": close * 100, "quote": quote})];
                    if offset > 0 {
                        frames.push(json!({"time": time + chrono::TimeDelta::seconds(offset), "quote": quote}));
                    }
                    frames
                }).collect();
            parse_recording(&serde_json::to_vec(&json!({
                "revision": format!("{instrument}-test"), "instrument": instrument, "frames": frames
            }))?)
        };
        let set = RecordingSet::new(vec![
            tape("ADANIPORTS.NSE", 10000, 3, 0)?,
            tape("TITAN.NSE", 25000, 7, 5)?,
        ])?;
        let selection: Selection = serde_json::from_value(json!({
            "strategy": "infosys-sma-cross-v1", "version": 1, "symbols": ["TITAN", "ADANIPORTS"],
            "parameters": {"fastPeriod": 2, "slowPeriod": 5}
        }))?;
        let Resolved {
            strategy,
            parameters,
            sources,
        } = selection.resolve(&set).map_err(|err| anyhow!(err.1))?;
        let build = strategy.build().unwrap().to_owned();
        let runs = sources
            .into_iter()
            .enumerate()
            .map(|(id, source)| {
                let mut run = test_run(strategy.clone());
                run.view.id = id as i64;
                run.view.instrument.clone_from(&source.instrument);
                run.view.feed_revision.clone_from(&source.revision);
                run.view.deployment = Some(PaperPlan {
                    build: build.clone(),
                    parameters: parameters.clone(),
                    feed_hash: source.hash.clone(),
                    execution: Execution::Market {},
                });
                run
            })
            .collect();
        let mut state = account(runs);
        state.playback.revision = Some(set.revision.clone());
        state.playback.hash = Some(set.hash.clone());
        let mut runtime = Runtime::default();
        for _ in &set.frames {
            state.advance_recordings(&set, &mut runtime)?;
        }
        assert!(!state.playback.interrupted);
        for (run, price, size) in [(&state.runs[0], 10000, 3), (&state.runs[1], 25000, 7)] {
            let fill = &run.view.orders[0].fills[0];
            assert_eq!((fill.price_paise, fill.shares), (price, size));
            assert_eq!(run.view.position_shares, size);
        }
        assert_eq!(
            state.balance().cash_paise,
            10_000_000 - 3 * 10000 - 7 * 25000
        );
        Ok(())
    }

    #[tokio::test]
    async fn deployment_review_and_confirmation_check_the_compiled_selection() -> anyhow::Result<()>
    {
        use axum::body::{Body, to_bytes};
        use axum::http::Request;
        use serde_json::{Value, json};
        use tower::ServiceExt;

        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://localhost/trend_buddy")?;
        let api = crate::app(pool, crate::auth::Auth::Local);
        let post = |path: &str, value: Value| {
            Request::post(path)
                .header("Host", "127.0.0.1:8080")
                .header("Content-Type", "application/json")
                .body(Body::from(value.to_string()))
        };
        let mut selection = json!({
            "strategy": "recorded-infosys-entry", "version": 2, "symbols": ["INFY"], "parameters": {}
        });
        let response = api
            .clone()
            .oneshot(post(
                "/api/paper-runs/review?replay=true",
                selection.clone(),
            )?)
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let review: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
        assert_eq!(
            review["parameters"]["entryCeilingPaise"].as_f64(),
            Some(150_050.)
        );
        assert_eq!(review["instrument"], "INFY.NSE");

        let stale = json!({
            "selection": selection, "build": "old-build", "feedHash": review["feedHash"],
            "tariff": "none", "allocationPaise": 5_000_000, "shares": 20, "execution": {"type": "market"}
        });
        for tariff in [None, Some(json!("unsupported"))] {
            let mut invalid = stale.clone();
            invalid.as_object_mut().unwrap().remove("tariff");
            if let Some(value) = tariff {
                invalid["tariff"] = value;
            }
            let response = api
                .clone()
                .oneshot(post("/api/paper-runs/confirm?replay=true", invalid)?)
                .await?;
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        }
        let response = api
            .clone()
            .oneshot(post("/api/paper-runs/confirm?replay=true", stale)?)
            .await?;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let mut duplicate = selection.clone();
        duplicate["symbols"] = json!(["INFY", "INFY"]);
        let response = api
            .clone()
            .oneshot(post("/api/paper-runs/review?replay=true", duplicate)?)
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        selection["symbols"] = json!(["RELIANCE"]);
        let response = api
            .oneshot(post("/api/paper-runs/review?replay=true", selection)?)
            .await?;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        Ok(())
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn confirmed_run_persists_pin_fills_and_explicit_cancellation(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        use axum::body::{Body, to_bytes};
        use axum::http::Request;
        use serde_json::{Value, json};
        use tower::ServiceExt;

        let api = crate::app(pool.clone(), crate::auth::Auth::Local);
        let request = |method, path: &str, value: Value| {
            let api = api.clone();
            let path = path.to_owned();
            async move {
                let response = api
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(path)
                            .header("Host", "127.0.0.1:8080")
                            .header("Content-Type", "application/json")
                            .body(Body::from(value.to_string()))?,
                    )
                    .await?;
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 64 * 1024).await?;
                anyhow::Ok((status, serde_json::from_slice::<Value>(&bytes)?))
            }
        };
        let (status, _) = request("POST", "/api/paper-runs/playback", Value::Null).await?;
        assert_eq!(status, StatusCode::OK);
        let selection = json!({
            "strategy": "recorded-infosys-entry", "version": 1, "symbols": ["INFY"],
            "parameters": {"entryCeilingPaise": 150_025},
        });
        let (status, reviewed) = request(
            "POST",
            "/api/paper-runs/review?replay=true",
            selection.clone(),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        let confirmation = json!({
            "selection": selection, "build": reviewed["build"], "feedHash": reviewed["feedHash"],
            "tariff": "none", "allocationPaise": 6_000_000, "shares": 20,
            "execution": {"type": "stopMarket", "triggerPaise": 150_050}
        });
        let (status, started) = request(
            "POST",
            "/api/paper-runs/confirm?replay=true",
            confirmation.clone(),
        )
        .await?;
        assert_eq!(status, StatusCode::CREATED, "{started}");
        assert_eq!(started["account"]["tariff"], "none");
        assert_eq!(started["run"]["tariff"], "none");
        let (status, _) =
            request("POST", "/api/paper-runs/confirm?replay=true", confirmation).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, error) = request(
            "POST",
            "/api/paper-runs",
            json!({
                "strategy": "recorded-infosys-entry-v2", "allocationPaise": 5_000_000,
                "tariff": "growwNseCashV1"
            }),
        )
        .await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(error["error"].as_str().unwrap().contains("tariff"));
        let id = started["run"]["id"].as_i64().unwrap();

        // Each tick loads persisted state and commits without any browser request.
        let mut runtime = Runtime::default();
        tick(&pool, &mut runtime).await?;
        sqlx::raw_sql(
            "
            CREATE FUNCTION fail_fill() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN RAISE EXCEPTION 'injected commit failure'; END $$;
            CREATE CONSTRAINT TRIGGER reject_fill AFTER UPDATE ON paper_runs
            DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION fail_fill();
        ",
        )
        .execute(&pool)
        .await?;
        let failure = tick(&pool, &mut runtime).await.unwrap_err();
        assert!(format!("{failure:#}").contains("injected commit failure"));
        let rolled_back = read_account(&pool).await?;
        assert_eq!(rolled_back.playback.cursor, 1);
        assert!(rolled_back.runs[0].view.orders[0].fills.is_empty());
        sqlx::query("DROP TRIGGER reject_fill ON paper_runs")
            .execute(&pool)
            .await?;
        tick(&pool, &mut runtime).await?;
        tick(&pool, &mut runtime).await?;
        let detail = format!("/api/paper-runs/{id}");
        let (status, fetched) = request("GET", detail.as_str(), Value::Null).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fetched["run"]["deployment"]["build"], reviewed["build"]);
        assert_eq!(
            fetched["run"]["deployment"]["feedHash"],
            reviewed["feedHash"]
        );
        assert_eq!(
            fetched["run"]["deployment"]["parameters"]["entryCeilingPaise"],
            150_025
        );
        assert_eq!(
            fetched["run"]["orders"][0]["fills"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(fetched["run"]["orders"][0]["filledShares"], 8);
        assert_eq!(fetched["run"]["orders"][0]["canceledShares"], 12);
        assert_eq!(fetched["run"]["orders"][1]["status"], "pending");
        let actions = format!("{detail}/actions");
        // Simulate a run last seen waiting for data rather than actively polling.
        sqlx::query("UPDATE paper_runs SET state = jsonb_set(state, '{view,feedStatus}', '\"waitingForData\"')")
            .execute(&pool).await?;
        // Restart after a committed partial fill. Neither a second restart nor
        // manual review may place it again or validate a changed ownership record.
        recover_runs(&pool).await?;
        recover_runs(&pool).await?;
        tick(&pool, &mut Runtime::default()).await?;
        let (_, stopped) = request("GET", &detail, Value::Null).await?;
        assert_eq!(stopped["run"]["blockedPaise"], 3_040_000);
        assert_eq!(stopped["run"]["positionShares"], 8);
        assert_eq!(stopped["run"]["feedStatus"], "interrupted");
        assert_eq!(stopped["run"]["orders"], fetched["run"]["orders"]);
        for amount in [20_i64, 0] {
            sqlx::query("UPDATE paper_runs SET state = jsonb_set(jsonb_set(state, '{view,blockedPaise}', to_jsonb($1::bigint)), '{view,orders,1,reservedPaise}', to_jsonb($1::bigint))")
                .bind(amount).execute(&pool).await?;
            for change in [
                json!({"action":"reconcile"}),
                json!({"action":"setAllocation","allocationPaise":5_000_000}),
            ] {
                let (status, _) = request("POST", &actions, change).await?;
                assert_eq!(status, StatusCode::CONFLICT);
            }
        }
        sqlx::query("UPDATE paper_runs SET state = jsonb_set(jsonb_set(state, '{view,blockedPaise}', '3040000'), '{view,orders,1,reservedPaise}', '3040000')")
            .execute(&pool).await?;
        let (status, _) = request("POST", &actions, json!({"action":"resume"})).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = request(
            "POST",
            actions.as_str(),
            json!({
                "action": "cancelOrder", "expectedOrderId": 1
            }),
        )
        .await?;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, canceled) = request(
            "POST",
            actions.as_str(),
            json!({
                "action": "cancelOrder", "expectedOrderId": 2
            }),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(canceled["run"]["positionShares"], 8);
        assert_eq!(canceled["run"]["blockedPaise"], 0);
        assert_eq!(canceled["run"]["orders"][1]["status"], "canceled");

        let (status, _) = request("POST", &actions, json!({"action":"reconcile"})).await?;
        assert_eq!(status, StatusCode::OK);
        sqlx::query("UPDATE paper_runs SET state = jsonb_set(state, '{view,positionShares}', '9')")
            .execute(&pool)
            .await?;
        let (status, _) = request("POST", &actions, json!({"action":"resume"})).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        sqlx::query("UPDATE paper_runs SET state = jsonb_set(state, '{view,positionShares}', '8')")
            .execute(&pool)
            .await?;
        let (_, reviewed) = request("GET", &detail, Value::Null).await?;
        let (status, closed) = request(
            "POST",
            &actions,
            json!({
                "action":"softClose", "expectedPositionShares":8, "expectedBlockedPaise":0,
                "expectedEventCount":reviewed["run"]["events"].as_array().unwrap().len()
            }),
        )
        .await?;
        assert_eq!(status, StatusCode::OK, "{closed}");
        recover_runs(&pool).await?;
        let (_, retained) = request("GET", &detail, Value::Null).await?;
        assert_eq!(retained["run"]["status"], "softClosed");
        assert_eq!(retained["run"]["positionShares"], 8);
        assert_eq!(retained["run"]["orders"], canceled["run"]["orders"]);
        Ok(())
    }

    #[test]
    fn paper_account_protects_allocations_and_settles_simultaneous_holds_once() -> anyhow::Result<()>
    {
        use serde_json::json;
        let start = DateTime::parse_from_rfc3339("2026-01-06T03:46:00Z")?.to_utc();
        let replay = |ask, first, second, count| -> anyhow::Result<RunsResponse> {
            let frames = [100, 100, 100, 100, 90, 120, 120, 80, 80]
                .into_iter()
                .enumerate()
                .map(|(i, close)| {
                    json!({
                        "time":start + chrono::TimeDelta::minutes(i as i64), "entryOne":i==5,
                        "closePaise":close * 100, "quote":{
                            "bidPaise":140_000, "askPaise":ask, "bidShares":2, "askShares":2
                        }
                    })
                })
                .collect::<Vec<_>>();
            let tape = parse_recording(&serde_json::to_vec(&json!({
                "revision":"risk", "instrument":"INFY.NSE", "frames":frames
            }))?)?;
            let run = |strategy: Strategy, allocation_paise, parameters| {
                let build = strategy.build().unwrap().to_owned();
                let mut run = StoredRun::new(Start {
                    tariff: Tariff::None,
                    strategy,
                    allocation_paise,
                    shares: 1,
                });
                run.view.feed_revision.clone_from(&tape.revision);
                run.view.deployment = Some(PaperPlan {
                    build,
                    feed_hash: tape.hash.clone(),
                    parameters,
                    execution: Execution::Market {},
                });
                run
            };
            let mut state = account(vec![
                run(Strategy::EntryOne, first, Default::default()),
                run(
                    Strategy::Compiled("infosys-sma-cross-v1@1".into()),
                    second,
                    serde_json::from_value(json!({"fastPeriod":2,"slowPeriod":5}))?,
                ),
            ]);
            state.initial_cash = first + second;
            let set = RecordingSet::new(vec![tape])?;
            state.playback.revision = Some(set.revision.clone());
            state.playback.hash = Some(set.hash.clone());
            let mut runtime = Runtime::default();
            for _ in 0..count {
                state.advance_recordings(&set, &mut runtime)?;
            }
            Ok(state.list())
        };
        let denied = replay(2_500_000, 3_000_000, 2_000_000, 6)?;
        assert_eq!(denied.account.available_paise, 5_000_000);
        let sma = &denied.runs[0];
        assert_eq!(sma.available_paise, 2_000_000);
        assert!(sma.orders[0].status == OrderStatus::Rejected);
        assert_eq!(
            sma.events.last().unwrap().message,
            "Available paper buying power could not fund one share."
        );

        let held = replay(150_000, 152_000, 150_000, 6)?;
        assert_eq!(held.account.blocked_paise, 302_000);
        assert_eq!(held.account.available_paise, 0);
        let filled = replay(150_000, 152_000, 150_000, 7)?;
        assert_eq!(filled.account.blocked_paise, 0);
        assert_eq!(filled.account.available_paise, 2_000);
        assert!(filled.runs.iter().all(|run| run.position_shares == 1));
        let sold = replay(150_000, 152_000, 150_000, 9)?;
        assert_eq!(sold.runs[1].position_shares, 1);
        assert_eq!(sold.runs[0].position_shares, 0);
        assert_eq!(sold.runs[0].realized_pnl_paise, -10_000);
        assert_eq!(sold.runs[0].available_paise, 140_000);
        assert_eq!(sold.account.available_paise, 142_000);
        Ok(())
    }

    #[test]
    fn native_denial_releases_only_the_rejected_hold_and_does_not_retry() -> anyhow::Result<()> {
        let mut state = account(vec![test_run(Strategy::EntryOne)]);
        state.advance()?;
        // A recovered reservation no longer covered by the account snapshot.
        state.initial_cash = 3_000_999;
        state.advance()?;
        assert!(action(&mut state.runs[0], Action::Pause));
        state.advance()?;
        let view = state.list();
        assert_eq!(view.account.blocked_paise, 0);
        assert_eq!(view.account.available_paise, 3_000_999);
        let run = &view.runs[0];
        assert_eq!(run.orders.len(), 1);
        assert!(run.orders[0].status == OrderStatus::Rejected);
        assert!(run.orders[0].fills.is_empty());
        assert!(run.events.iter().any(|event| event.kind == "orderRejected"
            && event.message.contains("NOTIONAL_EXCEEDS_FREE_BALANCE")));
        Ok(())
    }

    #[test]
    fn pinned_run_requires_explicit_tariff_after_reload() -> anyhow::Result<()> {
        let mut stored = serde_json::to_value(test_run(Strategy::EntryOne))?;
        stored["view"].as_object_mut().unwrap().remove("tariff");
        let mut state = account(vec![serde_json::from_value(stored)?]);
        assert!(state.verify_account().is_err());
        assert!(state.advance().is_err());
        Ok(())
    }

    #[test]
    fn only_open_legacy_exposure_pins_the_account_to_none() -> anyhow::Result<()> {
        let mut stored = serde_json::to_value(test_run(Strategy::EntryOne))?;
        stored.as_object_mut().unwrap().remove("tariff_pinned");
        stored["view"].as_object_mut().unwrap().remove("tariff");
        let mut state = account(vec![serde_json::from_value(stored)?]);
        assert_eq!(state.balance().tariff, Some(Tariff::None));
        assert!(action(&mut state.runs[0], Action::SoftClose));
        let result = state.list();
        assert_eq!(result.account.tariff, None);
        assert_eq!(result.runs[0].tariff, Some(Tariff::None));
        Ok(())
    }

    #[test]
    fn soft_close_freezes_fees_before_same_day_sale_reprices_the_buy() -> anyhow::Result<()> {
        let mut run = test_run(Strategy::EntryOne);
        run.view.tariff = Some(Tariff::ZerodhaNseCashV1);
        let mut state = account(vec![run]);
        state.advance()?;
        state.advance()?;
        let run = &mut state.runs[0];
        let original = run.view.charges_paise;
        assert!(action(run, Action::SoftClose));
        assert!(action(run, Action::SquareOff));
        state.advance()?;
        let result = state.list();
        // The three-share sale immediately credits net proceeds, including
        // repricing of the earlier buy, with no second settlement credit.
        assert_eq!(
            result.account.available_paise,
            10_000_000 - 8 * 150_050 + 3 * 149_450 - result.runs[0].charges_paise
        );
        let view = serde_json::to_value(&result.runs[0])?;
        let frozen = &view["softCloseSnapshot"];
        assert_eq!(frozen["chargesPaise"], original);
        assert_eq!(frozen["orderCount"], 1);
        let revised = view["orders"][0]["fills"][0]["chargesPaise"]
            .as_i64()
            .unwrap();
        assert_ne!(original, revised);
        assert_eq!(view["priorChargeAdjustmentPaise"], revised - original);
        Ok(())
    }

    #[test]
    fn insufficient_delivery_sale_proceeds_leave_holdings_and_cash_intact() -> anyhow::Result<()> {
        let mut run = test_run(Strategy::EntryOne);
        run.view.tariff = Some(Tariff::ZerodhaNseCashV1);
        run.view.requested_shares = 1;
        let mut state = account(vec![run]);
        state.advance()?;
        state.advance()?;
        state.initial_cash = -state.runs[0].cash_delta_paise;
        assert!(action(&mut state.runs[0], Action::SquareOff));
        let mut tape = parse_recording(include_bytes!("paper_recording.json"))?;
        tape.frames.truncate(3);
        tape.frames[2].time += chrono::TimeDelta::days(1);
        tape.frames[2].quote.as_mut().unwrap().bid_paise = 1000;
        let set = RecordingSet::new(vec![tape])?;
        state.advance_recordings(&set, &mut Runtime::default())?;
        assert_eq!(state.balance().available_paise, 0);
        assert_eq!(state.runs[0].view.position_shares, 1);
        assert!(state.runs[0].view.orders[1].status == OrderStatus::Rejected);
        assert!(state.verify_account().is_ok());
        // The exact shortfall is enough to cover the debit on the next quote.
        state.initial_cash += 534;
        let mut quote = set.sources["INFY.NSE"].frames[2].quote.unwrap();
        let next = Frame {
            time: set.frames[2].time + chrono::TimeDelta::seconds(1),
            quote: Some(quote),
            entry_one: false,
            entry_two: false,
            close_only: true,
            close_paise: None,
        };
        state.process_frame(0, &next, 3, quote, &mut quote, &mut Runtime::default())?;
        assert_eq!(state.balance().available_paise, 0);
        assert_eq!(state.runs[0].view.position_shares, 0);
        assert!(state.verify_account().is_ok());
        Ok(())
    }

    #[test]
    fn due_buy_needs_funding_for_fees_before_consuming_the_quote() -> anyhow::Result<()> {
        let mut run = test_run(Strategy::EntryOne);
        run.view.tariff = Some(Tariff::GrowwNseCashV1);
        let mut state = account(vec![run]);
        state.advance()?;
        // Only gross turnover remains available at dispatch.
        state.initial_cash = 3_001_000;
        state.advance()?;
        let result = state.list();
        assert_eq!(result.account.blocked_paise, 0);
        assert_eq!(result.account.cash_paise, 3_001_000);
        assert!(result.runs[0].orders[0].status == OrderStatus::Rejected);
        Ok(())
    }

    #[test]
    fn costed_partial_ioc_releases_the_hold_and_debits_only_the_fill() -> anyhow::Result<()> {
        let mut run = test_run(Strategy::EntryOne);
        run.view.tariff = Some(Tariff::ZerodhaNseCashV1);
        run.view.allocation_paise = 3_040_000;
        let mut state = account(vec![run]);
        state.advance()?;
        let held = state.balance().blocked_paise;
        assert!((19 * BUY_PRICE_CAP_PAISE + 1..=3_040_000).contains(&held));
        assert_eq!(state.runs[0].view.orders[0].requested_shares, 19);
        state.advance()?;
        let result = state.list();
        let run = &result.runs[0];
        let fee = run.orders[0].fills[0].charges_paise;
        assert!(fee > 0);
        assert_eq!(run.charges_paise, fee);
        assert_eq!(run.realized_pnl_paise, -fee);
        assert_eq!(run.available_paise, 1_839_600 - fee);
        assert_eq!(result.account.blocked_paise, 0);
        assert_eq!(result.account.cash_paise, 8_799_600 - fee);
        Ok(())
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
    fn staggered_retained_exits_share_a_bid_across_incoming_polls() -> anyhow::Result<()> {
        let mut state = account(vec![
            test_run(Strategy::EntryOne),
            test_run(Strategy::EntryTwo),
        ]);
        for _ in 0..3 {
            state.advance()?;
        }
        let key = "NSE:INFY:408065";
        for run in &mut state.runs {
            run.live_key = Some(key.into());
            assert!(action(run, Action::SoftClose));
        }
        let frame = recording()
            .at(&recording().frames[4], &state.runs[0].view.instrument)
            .unwrap();
        let mut book = frame.quote.unwrap();
        book.bid_shares = 10;
        let frame = Frame {
            quote: Some(book),
            ..*frame
        };
        let depth = |state: &AccountState, key: &str, time| {
            state.remaining_books([(key, time, book)])[key].1
        };
        for index in 0..2 {
            let mut remaining = depth(&state, key, frame.time);
            let run = &mut state.runs[index];
            assert!(action(run, Action::SquareOff));
            run.apply_frame(
                &frame,
                4,
                book,
                &mut remaining,
                (0, Some(10_000_000)),
                &mut Runtime::default(),
            )?;
            *run = serde_json::from_str(&serde_json::to_string(run)?)?;
        }
        assert_eq!(state.runs[0].view.position_shares, 0);
        assert_eq!(state.runs[1].view.position_shares, 3);
        assert_eq!(depth(&state, key, frame.time).bid_shares, 0);
        assert_eq!(depth(&state, "NSE_EQ|other", frame.time).bid_shares, 10);
        assert_eq!(
            depth(&state, key, frame.time + chrono::TimeDelta::seconds(1)).bid_shares,
            10
        );
        Ok(())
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
