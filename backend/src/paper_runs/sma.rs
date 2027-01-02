//! One native trader per feed, isolated from Tokio thread migration.
//! Paper risk and execution consume only the current callback's decision.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::mpsc,
};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use nautilus_backtest::{config::BacktestEngineConfig, engine::BacktestEngine};
use nautilus_common::{
    actor::DataActor,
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
    Retain(BTreeSet<i64>),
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
    pub fn retain(&self, runs: &[super::StoredRun]) -> Result<()> {
        if let Some(tx) = &self.signals {
            let active = runs
                .iter()
                .filter(|run| run.strategy_active())
                .map(|run| run.view.id)
                .collect();
            tx.send(Command::Retain(active))
                .map_err(|_| anyhow::anyhow!("Paper SMA worker stopped"))?;
        }
        Ok(())
    }

    pub fn evaluate(
        &mut self,
        run: &super::StoredRun,
        config: CloseRun,
        close: Close,
        published: DateTime<Utc>,
    ) -> Result<CloseDecision> {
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
        let (response, rx) = mpsc::channel();
        let bar_type = BarType::new(
            run.view.instrument.parse()?,
            BarSpecification::new(1, BarAggregation::Minute, PriceType::Last),
            AggregationSource::External,
        );
        self.signals
            .as_ref()
            .unwrap()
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
    let mut instances = BTreeMap::new();
    for command in commands {
        match command {
            Command::Evaluate(request) => {
                let result = process(&mut engine, &mut instances, &request);
                let _ = request.response.send(result);
            }
            Command::Retain(active) => {
                let trader = engine.kernel_mut().trader();
                for id in instances.keys().filter(|id| !active.contains(*id)) {
                    let strategy = StrategyId::new_checked(format!("SMA-{id}"))?;
                    trader.borrow_mut().remove_strategy(&strategy)?;
                }
                instances.retain(|id, _| active.contains(id));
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

#[derive(Default)]
struct Evaluation {
    last: Option<Close>,
    shares: Option<u64>,
    decision: Option<CloseDecision>,
}

struct PaperSma {
    core: StrategyCore,
    kind: BarType,
    signal: Crossover,
    config: CloseRun,
    evaluation: Rc<RefCell<Evaluation>>,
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
        let mut state = self.evaluation.borrow_mut();
        // Runs sharing a symbol settle their own IOC before evaluating that close.
        let Some(shares) = state.shares.take() else {
            return Ok(());
        };
        if state.last.is_none() {
            self.signal = Crossover::new(self.config);
        }
        let time = DateTime::from_timestamp_nanos(bar.ts_event.as_u64().try_into()?);
        let paise = u64::try_from(
            bar.close.raw()
                / nautilus_model::types::price::PriceRaw::pow(
                    10,
                    (nautilus_model::types::fixed::FIXED_PRECISION - 2) as u32,
                ),
        )?;
        state.last = Some((time, paise));
        state.decision = Some(self.signal.evaluate(paise, shares));
        Ok(())
    }
}

fn process(
    engine: &mut BacktestEngine,
    instances: &mut BTreeMap<i64, Rc<RefCell<Evaluation>>>,
    request: &Request,
) -> Result<CloseDecision> {
    let kind = request.bar.bar_type;
    if let std::collections::btree_map::Entry::Vacant(entry) = instances.entry(request.id) {
        let id = StrategyId::new_checked(format!("SMA-{}", request.id))?;
        let evaluation = Rc::new(RefCell::new(Evaluation::default()));
        let trader = engine.kernel_mut().trader();
        trader.borrow_mut().add_strategy(PaperSma {
            core: StrategyCore::new(StrategyConfig {
                strategy_id: Some(id),
                ..Default::default()
            }),
            kind,
            signal: Crossover::new(request.config),
            config: request.config,
            evaluation: evaluation.clone(),
        })?;
        trader.borrow().start_strategy(&id)?;
        nautilus_common::runner::drain_data_cmd_queue();
        entry.insert(evaluation);
    }
    let instance = &instances[&request.id];
    let publish = |bar: &Bar, shares| {
        instance.borrow_mut().shares = Some(shares);
        msgbus::publish_bar(get_bars_topic(kind), bar);
        instance
            .borrow_mut()
            .decision
            .take()
            .context("Missing paper SMA callback")
    };
    if request.history.is_empty() || instance.borrow().last != request.history.last().copied() {
        instance.borrow_mut().last = None;
        for &close in &request.history {
            // Holdings affect only the action, not indicator state. Discard all warmup actions.
            publish(&bar(kind, close, close.0)?, 0)?;
        }
    }
    publish(&request.bar, request.shares)
}
