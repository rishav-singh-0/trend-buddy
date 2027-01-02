use axum::http::StatusCode;
use chrono::{Datelike, Days, NaiveDate};
use nautilus_model::identifiers::{InstrumentId, Symbol, Venue};
use sqlx::postgres::PgConnection;
use trend_buddy_strategy_core::{scheduled_close::CloseBacktest, settings::Timeframe};

use super::{
    ApiError, Launch, Prepared, Stock, WarmupPin,
    candles::{load_candles, load_revision},
    invalid, native_replay, signal_bars,
};
use trend_buddy_strategy_core::replay::{ReportModel, report};

pub(super) async fn prepare(
    connection: &mut PgConnection,
    input: &mut Launch,
    strategy: &'static CloseBacktest,
    acquisition: Option<super::Acquisition<'_>>,
) -> Result<Prepared, ApiError> {
    if !input.observations.is_empty() {
        return Err(invalid(
            "This strategy uses candles only and does not accept an observations file",
        ));
    }
    if let Some(symbol) = strategy.definition.fixed_symbol
        && (input.stocks.len() != 1 || input.stocks[0].symbol != symbol)
    {
        return Err(invalid(format!("Choose {symbol} as the only symbol")));
    }
    let costs = input.costs;
    costs.validate().map_err(invalid)?;
    let run = (strategy.configure)(&input.parameters);
    let timeframe = input.timeframe.unwrap_or(Timeframe::Minute);
    if timeframe == Timeframe::Week && !signal_bars::has_complete_week(input.from, input.to) {
        return Err(invalid(
            "Weekly backtests need at least one complete Monday–Sunday week.",
        ));
    }
    let mut stocks = Vec::with_capacity(input.stocks.len());
    let mut warmup = Vec::with_capacity(input.stocks.len());
    for selection in &mut input.stocks {
        let stock = load_candles(connection, input.from, input.to, selection, acquisition).await?;
        native_replay::validate_schedule(&stock.candles, &stock.windows, run.lookback)
            .map_err(|error| invalid(format!("{}: {error}", stock.symbol)))?;
        native_replay::validate_candles(costs, &stock.candles).map_err(invalid)?;
        warmup.push(
            load_warmup(
                connection,
                selection,
                input.from,
                timeframe,
                run.warmup_candles,
                acquisition,
            )
            .await?,
        );
        stocks.push(stock);
    }
    let signal_bars: Vec<_> = stocks
        .iter()
        .map(|stock| {
            input
                .timeframe
                .filter(|timeframe| *timeframe != Timeframe::Minute)
                .map(|timeframe| {
                    signal_bars::schedule(timeframe, &stock.windows, input.from, input.to)
                })
        })
        .collect();
    let cash = input.starting_cash_paise;
    Ok(Box::new(move || {
        let native: Vec<_> = stocks
            .iter()
            .zip(&signal_bars)
            .zip(&warmup)
            .map(|((stock, bars), warmup)| {
                let instrument =
                    InstrumentId::new(Symbol::new_checked(&stock.symbol)?, Venue::from("NSE"));
                anyhow::Ok(native_replay::ReplayStock {
                    instrument,
                    candles: &stock.candles,
                    sessions: &stock.windows,
                    signal_bars: bars.as_deref(),
                    warmup,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        let frames = native_replay::simulate(&native, run, strategy.order_tag, costs, cash)?;
        report::summarize(
            &stocks,
            frames,
            cash,
            costs,
            ReportModel {
                name: "nautilus-0.69.0-scheduled-open-v1",
                standard_benchmark: true,
                fill_event_uses_candle_time: false,
            },
        )
    }))
}

async fn load_warmup(
    connection: &mut PgConnection,
    selection: &mut Stock,
    scored_from: NaiveDate,
    timeframe: Timeframe,
    target: usize,
    acquisition: Option<super::Acquisition<'_>>,
) -> Result<Vec<u64>, ApiError> {
    if target == 0 {
        return Ok(Vec::new());
    }
    if let Some(acquisition) = acquisition {
        let Some((from, to)) = warmup_dates(scored_from, timeframe, target) else {
            return Ok(Vec::new());
        };
        let snapshot =
            crate::snapshot_import::lookup_revision(connection, &selection.revision).await?;
        let local_date = |time: chrono::DateTime<chrono::Utc>| {
            (time + chrono::Duration::minutes(330)).date_naive()
        };
        let first = local_date(snapshot.starts_at);
        let pin = if first <= from {
            Some((selection.revision.clone(), from))
        } else {
            match crate::snapshot_import::pin_warmup(
                connection,
                &snapshot,
                from,
                to,
                acquisition.broker,
            )
            .await
            {
                Ok(revision) => {
                    let saved =
                        crate::snapshot_import::lookup_revision(connection, &revision).await?;
                    Some((revision, from.max(local_date(saved.starts_at))))
                }
                Err(error)
                    if error.0 == StatusCode::CONFLICT
                        || error.0 == StatusCode::INTERNAL_SERVER_ERROR =>
                {
                    return Err(error);
                }
                Err(_) if first <= to => Some((selection.revision.clone(), first)),
                Err(_) => None,
            }
        };
        selection.warmup = pin.map(|(revision, from)| WarmupPin { revision, from, to });
    }
    let Some(pin) = &selection.warmup else {
        return Ok(Vec::new());
    };
    let history = Stock {
        symbol: selection.symbol.clone(),
        revision: pin.revision.clone(),
        warmup: None,
    };
    let candles = load_revision(connection, pin.from, pin.to, &history).await?;
    let bars = signal_bars::schedule(timeframe, &candles.windows, pin.from, pin.to);
    Ok(signal_bars::warmup_tail(&bars, &candles.candles, target))
}

fn warmup_dates(
    scored_from: NaiveDate,
    timeframe: Timeframe,
    count: usize,
) -> Option<(NaiveDate, NaiveDate)> {
    let end = if timeframe == Timeframe::Week {
        scored_from.checked_sub_days(Days::new(
            u64::from(scored_from.weekday().num_days_from_monday()) + 1,
        ))?
    } else {
        scored_from.pred_opt()?
    };
    // Estimate calendar dates from normal NSE session capacity, with room for holidays.
    let days = match timeframe {
        Timeframe::Minute => count.div_ceil(375) * 2 + 3,
        Timeframe::FiveMinutes => count.div_ceil(75) * 2 + 3,
        Timeframe::FifteenMinutes => count.div_ceil(25) * 2 + 3,
        Timeframe::Hour => count.div_ceil(6) * 2 + 3,
        Timeframe::Day => count * 2 + 3,
        Timeframe::Week => (count + 1) * 7,
    };
    let first = end.checked_sub_days(Days::new(days.min(2191) as u64))?;
    Some((first, end))
}
