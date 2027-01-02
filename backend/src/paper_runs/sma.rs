//! One native trader per feed, isolated from Tokio thread migration.
//! Paper risk and execution consume only the current callback's decision.
use std::{
    collections::{BTreeMap, HashSet},
    sync::mpsc,
};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use nautilus_backtest::{config::BacktestEngineConfig, engine::BacktestEngine};
use nautilus_common::{
    actor::{DataActor, registry::try_get_actor_unchecked},
    msgbus::{self, switchboard::get_bars_topic},
};
use nautilus_model::{
    data::{Bar, BarSpecification, BarType},
    enums::{AggregationSource, BarAggregation, PriceType},
    identifiers::StrategyId,
    types::{Price, Quantity},
};
use nautilus_trading::{
    nautilus_strategy,
    strategy::{StrategyConfig, StrategyCore},
};
use sma_crossover::backtest::Crossover;
use trend_buddy_strategy_core::scheduled_close::{CloseDecision, CloseRun};

pub(super) type Close = (DateTime<Utc>, u64);

#[derive(Default)]
pub(super) struct Runtime {
    pub matcher: crate::paper_matcher::Matcher,
    signals: Option<mpsc::Sender<Command>>,
}

enum Command {
    Evaluate(Request),
    Retain(BTreeMap<i64, BarType>),
}

struct Request {
    id: i64,
    bar: Bar,
    config: CloseRun,
    history: Vec<Close>,
    shares: u64,
    response: mpsc::Sender<Result<CloseDecision>>,
}

impl Runtime {
    pub fn retain<'a>(
        &mut self,
        runs: impl IntoIterator<Item = &'a super::StoredRun>,
    ) -> Result<()> {
        let active: BTreeMap<_, _> = runs
            .into_iter()
            .filter(|run| {
                run.view.status == super::RunStatus::Running
                    && run.view.strategy.compiled().is_some()
                    && run.has_build()
                    && !matches!(
                        run.view.feed_status,
                        super::FeedStatus::Interrupted
                            | super::FeedStatus::AwaitingReview
                            | super::FeedStatus::Exhausted
                    )
            })
            .filter_map(|run| Some((run.view.id, kind(run).ok()?)))
            .collect();
        if !active.is_empty() || self.signals.is_some() {
            self.worker()?
                .send(Command::Retain(active))
                .map_err(|_| anyhow::anyhow!("Paper SMA worker stopped"))?;
        }
        Ok(())
    }

    fn worker(&mut self) -> Result<&mpsc::Sender<Command>> {
        if self.signals.is_none() {
            let (tx, rx) = mpsc::channel::<Command>();
            std::thread::Builder::new()
                .name("paper-sma".into())
                .spawn(move || {
                    if let Err(error) = serve(rx) {
                        eprintln!("Paper SMA worker: {error:#}");
                    }
                })?;
            self.signals = Some(tx);
        }
        Ok(self.signals.as_ref().unwrap())
    }

    pub fn evaluate(
        &mut self,
        run: &super::StoredRun,
        config: CloseRun,
        close: Close,
        published: DateTime<Utc>,
    ) -> Result<CloseDecision> {
        let (response, rx) = mpsc::channel();
        let bar_type = kind(run)?;
        self.worker()?
            .send(Command::Evaluate(Request {
                id: run.view.id,
                bar: bar(bar_type, close, published)?,
                config,
                history: run.closes.clone(),
                shares: run.view.position_shares.try_into()?,
                response,
            }))
            .map_err(|_| anyhow::anyhow!("Paper SMA worker stopped"))?;
        rx.recv()?
    }
}

fn serve(commands: mpsc::Receiver<Command>) -> Result<()> {
    use nautilus_common::runner::{
        SyncDataCommandSender, drain_data_cmd_queue, replace_data_cmd_sender,
    };
    replace_data_cmd_sender(std::sync::Arc::new(SyncDataCommandSender));
    let mut engine = BacktestEngine::new(BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    })?;
    let mut instances = BTreeMap::<i64, StrategyId>::new();
    let mut published = HashSet::new();
    for command in commands {
        match command {
            Command::Evaluate(request) => {
                let result = process(&instances, &mut published, &request);
                let _ = request.response.send(result);
            }
            Command::Retain(active) => {
                let trader = engine.kernel_mut().trader();
                published.clear();
                for (run, id) in &instances {
                    if !active.contains_key(run) {
                        trader.borrow_mut().remove_strategy(id)?;
                    }
                }
                instances.retain(|run, _| active.contains_key(run));
                for (run, kind) in active {
                    if let std::collections::btree_map::Entry::Vacant(entry) = instances.entry(run)
                    {
                        let id = StrategyId::new_checked(format!("SMA-{run}"))?;
                        trader.borrow_mut().add_strategy(PaperSma {
                            core: StrategyCore::new(StrategyConfig {
                                strategy_id: Some(id),
                                ..Default::default()
                            }),
                            kind,
                            signal: None,
                            last: None,
                            pending: None,
                        })?;
                        trader.borrow().start_strategy(&id)?;
                        entry.insert(id);
                    }
                }
                drain_data_cmd_queue();
            }
        }
    }
    Ok(())
}

fn bar(kind: BarType, (time, paise): Close, published: DateTime<Utc>) -> Result<Bar> {
    let price = Price::from_mantissa_exponent_checked(paise.try_into()?, -2, 2)?;
    let nanos = |t: DateTime<Utc>| -> Result<u64> {
        Ok(t.timestamp_nanos_opt()
            .context("Invalid paper bar time")?
            .try_into()?)
    };
    // The provider supplies a close only. No range or volume is used for matching.
    Ok(Bar::new_checked(
        kind,
        price,
        price,
        price,
        price,
        Quantity::from(0_u64),
        nanos(time)?.into(),
        nanos(published)?.into(),
    )?)
}

fn kind(run: &super::StoredRun) -> Result<BarType> {
    Ok(BarType::new(
        run.view.instrument.parse()?,
        BarSpecification::new(1, BarAggregation::Minute, PriceType::Last),
        AggregationSource::External,
    ))
}

struct PaperSma {
    core: StrategyCore,
    kind: BarType,
    pending: Option<Bar>,
    last: Option<Close>,
    signal: Option<Crossover>,
}

impl std::fmt::Debug for PaperSma {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaperSma")
            .field("kind", &self.kind)
            .finish()
    }
}

nautilus_strategy!(PaperSma, {});
impl DataActor for PaperSma {
    fn on_start(&mut self) -> Result<()> {
        self.subscribe_bars(self.kind, None, None);
        Ok(())
    }

    fn on_stop(&mut self) -> Result<()> {
        self.unsubscribe_bars(self.kind, None, None);
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> Result<()> {
        // Freshness and settlement are checked independently for each deployment.
        self.pending = Some(*bar);
        Ok(())
    }
}

impl PaperSma {
    fn settle(&mut self, request: &Request) -> Result<CloseDecision> {
        let bar = self.pending.context("Missing paper SMA callback")?;
        anyhow::ensure!(bar == request.bar, "Conflicting paper SMA close");
        self.pending = None;
        if request.history.is_empty() || self.last != request.history.last().copied() {
            let mut signal = Crossover::new(request.config);
            for &(_, close) in &request.history {
                // Recovery is private to this deployment, never a new market publication.
                signal.evaluate(close, 0);
            }
            self.signal = Some(signal);
        }
        let time = DateTime::from_timestamp_nanos(bar.ts_event.as_u64().try_into()?);
        let paise = u64::try_from(
            bar.close.raw()
                / nautilus_model::types::price::PriceRaw::pow(
                    10,
                    (nautilus_model::types::fixed::FIXED_PRECISION - 2) as u32,
                ),
        )?;
        self.last = Some((time, paise));
        Ok(self
            .signal
            .as_mut()
            .context("Missing paper SMA state")?
            .evaluate(paise, request.shares))
    }
}

fn process(
    instances: &BTreeMap<i64, StrategyId>,
    published: &mut HashSet<BarType>,
    request: &Request,
) -> Result<CloseDecision> {
    let id = instances
        .get(&request.id)
        .context("Inactive paper SMA strategy")?;
    let kind = request.bar.bar_type;
    if published.insert(kind) {
        msgbus::publish_bar(get_bars_topic(kind), &request.bar);
    }
    // Access only after synchronous callbacks finish on the trader thread.
    try_get_actor_unchecked::<PaperSma>(&id.inner())
        .context("Missing paper SMA strategy")?
        .settle(request)
}

#[test]
fn shared_close_rejects_conflicting_prices_and_uses_settled_positions() -> Result<()> {
    use super::{Start, StoredRun, Strategy};
    use trend_buddy_strategy_core::scheduled_close::Side;
    let mut runs = [1, 2].map(|id| {
        let mut run = StoredRun::new(Start {
            tariff: super::Tariff::None,
            strategy: Strategy::Compiled("infosys-sma-cross-v1@1".into()),
            allocation_paise: 1000,
            shares: 1,
        });
        run.view.id = id;
        run
    });
    let mut runtime = Runtime::default();
    let config = sma_crossover::backtest::configure(1, 2);
    let start = DateTime::parse_from_rfc3339("2026-01-06T03:46:00Z")?.to_utc();
    for (minute, price) in [(0, 100), (1, 90), (2, 110)] {
        let time = start + chrono::TimeDelta::minutes(minute);
        runtime.retain(&runs)?;
        let first = runtime.evaluate(&runs[0], config, (time, price), time)?;
        if minute == 2 {
            assert!(matches!(
                first,
                CloseDecision::Order {
                    side: Side::Buy,
                    ..
                }
            ));
            assert!(
                runtime
                    .evaluate(&runs[1], config, (time, 80), time)
                    .is_err()
            );
            runs[1].view.position_shares = 1;
        }
        let second = runtime.evaluate(&runs[1], config, (time, price), time)?;
        if minute == 2 {
            assert!(matches!(
                second,
                CloseDecision::Hold {
                    reason: "No crossover that changes this strategy's position",
                    ..
                }
            ));
        }
        for run in &mut runs {
            run.closes.push((time, price));
        }
    }
    runs[1].view.status = super::RunStatus::Paused;
    runtime.retain(&runs)?;
    let time = start + chrono::TimeDelta::minutes(3);
    assert!(
        runtime
            .evaluate(&runs[1], config, (time, 80), time)
            .is_err()
    );
    runtime.evaluate(&runs[0], config, (time, 80), time)?;
    runs[1].view.status = super::RunStatus::Running;
    runs[1].closes.clear();
    runtime.retain(&runs)?;
    let time = start + chrono::TimeDelta::minutes(4);
    runtime.evaluate(&runs[0], config, (time, 120), time)?;
    assert!(matches!(
        runtime.evaluate(&runs[1], config, (time, 120), time)?,
        CloseDecision::WarmingUp { consecutive: 1 }
    ));
    Ok(())
}
