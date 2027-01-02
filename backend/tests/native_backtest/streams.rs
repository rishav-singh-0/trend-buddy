//! Compare native composite callbacks with the validated external-minute route.
use super::*;
use nautilus_common::actor::Actor;
use trend_buddy_strategy_core::{replay::NativeCandle, settings::Timeframe};

#[path = "../../src/backtests/signal_bars.rs"]
mod signal_bars;

const LATE_NS: u64 = 2_000_000_000;

fn observed() -> impl Iterator<Item = u64> {
    (0..20).filter(|i| *i != 17).chain(22..29)
}

fn candle(i: u64) -> Candle {
    Candle::new(i, 100 + i, 102 + i, 99 + i, 101 + i)
}

fn validated_closes() -> BTreeSet<u64> {
    let seconds = |i| (minute_start(i) / 1_000_000_000) as i64;
    let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
    let windows = [seconds(0)..seconds(20), seconds(22)..seconds(29)];
    let schedule = signal_bars::schedule(Timeframe::FiveMinutes, &windows, date, date);
    let candles: Vec<_> = observed()
        .map(|i| {
            let c = candle(i);
            NativeCandle {
                time: seconds(i),
                open_paise: c.open_paise,
                high_paise: c.high_paise,
                low_paise: c.low_paise,
                close_paise: c.close_paise,
                volume: c.volume,
            }
        })
        .collect();
    assert_eq!(signal_bars::warmup_tail(&schedule, &candles, 5), [12700]);
    signal_bars::complete_closes(&schedule, &candles)
        .into_keys()
        .map(|seconds| seconds as u64 * 1_000_000_000)
        .collect()
}

#[derive(Debug)]
struct Consumer {
    core: StrategyCore,
    source: BarType,
    reconnect: bool,
    eligible: Option<Rc<BTreeSet<u64>>>,
    bars: Rc<RefCell<Vec<Bar>>>,
}

nautilus_strategy!(Consumer, {});

impl DataActor for Consumer {
    fn on_start(&mut self) -> anyhow::Result<()> {
        self.subscribe_bars(self.source, None, None);
        if self.source.is_composite() || self.eligible.is_some() {
            for &minute in if self.reconnect {
                &[6, 11, 21, 22][..]
            } else {
                &[21, 22][..]
            } {
                let name = format!("{}-{minute}", self.id());
                self.clock().set_time_alert_ns(
                    &name,
                    minute_start(minute).into(),
                    None,
                    Some(false),
                )?;
            }
        }
        Ok(())
    }

    fn on_time_event(&mut self, event: &TimeEvent) -> anyhow::Result<()> {
        let time = event.ts_event.as_u64();
        if time == minute_start(22) && self.source.is_composite() {
            let params = nautilus_core::Params::new(
                [("origin_offset".to_owned(), serde_json::json!(2 * MINUTE_NS))].into(),
            );
            self.subscribe_bars(self.source, None, Some(params));
        } else if time == minute_start(6) || time == minute_start(21) {
            self.unsubscribe_bars(self.source, None, None);
        } else {
            self.subscribe_bars(self.source, None, None);
        }
        Ok(())
    }

    fn on_bar(&mut self, bar: &Bar) -> anyhow::Result<()> {
        if self
            .eligible
            .as_ref()
            .is_none_or(|times| times.contains(&bar.ts_event.as_u64()))
        {
            self.bars.borrow_mut().push(*bar);
        }
        Ok(())
    }
}

fn shared_streams(composite_delay_us: Option<u64>) -> anyhow::Result<Vec<Vec<Bar>>> {
    let minute = BarType::from("INFY.NSE-1-MINUTE-LAST-EXTERNAL");
    let five = if composite_delay_us.is_some() {
        BarType::from("INFY.NSE-5-MINUTE-LAST-INTERNAL@1-MINUTE-EXTERNAL")
    } else {
        minute
    };
    let eligible = Rc::new(validated_closes());
    let instrument_id = minute.instrument_id();
    let instrument = Equity::builder()
        .instrument_id(instrument_id)
        .raw_symbol(instrument_id.symbol)
        .currency(Currency::INR())
        .price_precision(2)
        .price_increment(price(5))
        .lot_size(Quantity::from(1))
        .ts_event(0.into())
        .ts_init(0.into())
        .build()?;
    let mut config = BacktestEngineConfig {
        bypass_logging: true,
        ..Default::default()
    };
    let data_config = config.data_engine.get_or_insert_default();
    data_config.time_bars_build_with_no_updates = false;
    data_config.validate_data_sequence = true;
    data_config.time_bars_build_delay = composite_delay_us.unwrap_or_default();
    let mut engine = BacktestEngine::new(config)?;
    engine.add_venue(
        SimulatedVenueConfig::builder()
            .venue(instrument_id.venue)
            .oms_type(OmsType::Netting)
            .account_type(AccountType::Cash)
            .book_type(BookType::L1_MBP)
            .bar_execution(false)
            .fee_model(FeeModelHandle::new(MakerTakerFeeModel::zero()))
            .starting_balances(vec![Money::from("2000 INR")])
            .build()?,
    )?;
    engine.add_instrument(&instrument.into_any())?;
    let mut traces = Vec::new();
    for (i, source) in [minute, five, five, five].into_iter().enumerate() {
        let bars = Rc::new(RefCell::new(Vec::new()));
        engine.add_strategy(Consumer {
            core: StrategyCore::new(StrategyConfig {
                strategy_id: Some(StrategyId::from(format!("STREAM-{i}").as_str())),
                order_id_tag: Some(format!("{i}")),
                ..Default::default()
            }),
            source,
            reconnect: i == 3,
            eligible: (i > 0 && composite_delay_us.is_none()).then(|| Rc::clone(&eligible)),
            bars: Rc::clone(&bars),
        })?;
        traces.push(bars);
    }
    let mut data = vec![Candle::new(0, 99, 99, 99, 99).quote(minute, minute_start(0), 9900)];
    for i in observed() {
        let mut row = candle(i).bar(minute);
        if let Data::Bar(bar) = &mut row
            && i == 14
        {
            bar.ts_init = (minute_start(15) + LATE_NS).into();
        }
        data.push(row);
    }
    // A delayed quote arriving in the missing minute is not a published close.
    let mut stale = candle(16).quote(minute, minute_start(16), 9900);
    if let Data::Quote(quote) = &mut stale {
        quote.ts_init = minute_start(18).into();
    }
    data.push(stale);
    engine.add_data(data, None, true, true)?;
    engine.run(None, None, None, false)?;
    Ok(traces.iter().map(|trace| trace.take()).collect())
}

#[test]
fn validated_minute_subscriptions_share_closes_across_reconnect() -> anyhow::Result<()> {
    let traces = shared_streams(None)?;
    for (i, trace) in traces.iter().enumerate() {
        let ends: Vec<u64> = match i {
            0 => (1..=20).filter(|i| *i != 18).chain(23..=29).collect(),
            3 => vec![5, 15, 27],
            _ => vec![5, 10, 15, 27],
        };
        let expected: Vec<_> = ends
            .into_iter()
            .map(|m| {
                let end = minute_start(m);
                (
                    end,
                    end + if m == 15 { LATE_NS } else { 0 },
                    price((100 + m) * 100),
                )
            })
            .collect();
        let seen: Vec<_> = trace
            .iter()
            .map(|b| (b.ts_event.as_u64(), b.ts_init.as_u64(), b.close))
            .collect();
        assert_eq!(seen, expected, "consumer {i}");
    }
    Ok(())
}

#[test]
fn rc12_composite_publishes_before_late_close_and_accepts_incomplete_minutes() -> anyhow::Result<()>
{
    let traces = shared_streams(Some(0))?;
    let seen: Vec<_> = traces[1]
        .iter()
        .map(|b| (b.ts_event.as_u64(), b.close))
        .collect();
    assert_eq!(
        seen,
        [
            (minute_start(5), price(10500)),
            (minute_start(10), price(11000)),
            (minute_start(15), price(11400)), // expected 11500 when published
            (minute_start(20), price(12000)), // missing minute 17
            (minute_start(27), price(12700)),
        ]
    );
    Ok(())
}

#[test]
fn rc12_fixed_delay_changes_even_on_time_event_timestamps() -> anyhow::Result<()> {
    let traces = shared_streams(Some(LATE_NS / 1000))?;
    assert_eq!(traces[1][0].ts_event.as_u64(), minute_start(5) + LATE_NS);
    assert_eq!(traces[1][2].close, price(11500));
    Ok(())
}
