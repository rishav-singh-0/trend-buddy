use nautilus_model::identifiers::{InstrumentId, Symbol, Venue};
use sqlx::postgres::PgConnection;
use trend_buddy_strategy_core::{scheduled_close::CloseBacktest, settings::Timeframe};

use super::{
    ApiError, Launch, Prepared, candles::load_candles, invalid, native_replay, signal_bars,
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
    let mut stocks = Vec::with_capacity(input.stocks.len());
    for stock in &mut input.stocks {
        let stock = load_candles(connection, input.from, input.to, stock, acquisition).await?;
        native_replay::validate_schedule(&stock.candles, &stock.windows, run.lookback)
            .map_err(|error| invalid(format!("{}: {error}", stock.symbol)))?;
        native_replay::validate_candles(costs, &stock.candles).map_err(invalid)?;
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
    if signal_bars
        .iter()
        .flatten()
        .any(|bars| bars.len() < run.lookback)
    {
        return Err(invalid(
            "Choose a longer date range or a shorter lookback for this timeframe",
        ));
    }
    let cash = input.starting_cash_paise;
    Ok(Box::new(move || {
        let native: Vec<_> = stocks
            .iter()
            .zip(&signal_bars)
            .map(|(stock, bars)| {
                let instrument =
                    InstrumentId::new(Symbol::new_checked(&stock.symbol)?, Venue::from("NSE"));
                anyhow::Ok(native_replay::ReplayStock {
                    instrument,
                    candles: &stock.candles,
                    sessions: &stock.windows,
                    signal_bars: bars.as_deref(),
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
