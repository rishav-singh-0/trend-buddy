use std::ops::Range;

use anyhow::{Context, ensure};
use nautilus_model::identifiers::{InstrumentId, Symbol, Venue};
use sqlx::postgres::PgConnection;

use super::{
    ApiError, Launch, Prepared, invalid,
    native_sma::{self, NativeCandle, NativeConfig, NativeCosts},
    report,
};
use crate::snapshot_import::api_error;

pub(super) struct CandleInput {
    pub(super) instrument: InstrumentId,
    pub(super) candles: Vec<NativeCandle>,
    pub(super) windows: Vec<Range<i64>>,
    pub(super) source: String,
    pub(super) adjustment: String,
    pub(super) calendar: String,
}

pub(super) async fn prepare(
    connection: &mut PgConnection,
    input: &Launch,
) -> Result<Prepared, ApiError> {
    if !input.observations.is_empty() {
        return Err(invalid(
            "SMA only accepts the selected candle snapshot revisions",
        ));
    }
    let costs = NativeCosts::from(input.costs);
    costs.validate().map_err(invalid)?;
    let config = NativeConfig {
        fast_period: input.parameters["fastPeriod"]
            .as_f64()
            .context("Fast period missing")
            .map_err(invalid)? as usize,
        slow_period: input.parameters["slowPeriod"]
            .as_f64()
            .context("Slow period missing")
            .map_err(invalid)? as usize,
    };
    let mut stocks = Vec::with_capacity(input.stocks.len());
    for stock in &input.stocks {
        let (snapshot, rows, sessions, calendar) = crate::snapshot_import::backtest_range(
            connection,
            &stock.revision,
            input.from,
            input.to,
        )
        .await
        .map_err(|(code, body)| api_error(code, format!("{}: {}", stock.symbol, body.error)))?;
        if stock.symbol != snapshot.metadata.symbol || snapshot.metadata.currency != "INR" {
            return Err(invalid(format!(
                "{}: choose a matching INR equity snapshot",
                stock.symbol
            )));
        }
        let candles = rows
            .into_iter()
            .map(|row| {
                let paise = |price| to_paise(price, snapshot.metadata.price_scale);
                anyhow::Ok(NativeCandle {
                    time: row.starts_at.timestamp(),
                    volume: u64::try_from(row.volume)?,
                    open_paise: paise(row.open_price)?,
                    high_paise: paise(row.high_price)?,
                    low_paise: paise(row.low_price)?,
                    close_paise: paise(row.close_price)?,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()
            .map_err(invalid)?;
        if candles.is_empty() {
            return Err(invalid(format!(
                "{}: no observed candles in the requested range",
                stock.symbol
            )));
        }
        let windows = sessions
            .into_iter()
            .map(|session| session.starts_at.timestamp()..session.ends_at.timestamp())
            .collect::<Vec<_>>();
        native_sma::validate_schedule(&candles, &windows, config).map_err(invalid)?;
        costs.validate_candles(&candles).map_err(invalid)?;
        stocks.push(CandleInput {
            instrument: InstrumentId::new(
                Symbol::new_checked(&stock.symbol).map_err(invalid)?,
                Venue::from("NSE"),
            ),
            candles,
            windows,
            calendar,
            source: snapshot.metadata.source,
            adjustment: snapshot.metadata.adjustment_policy,
        });
    }
    if stocks
        .iter()
        .any(|stock| stock.windows != stocks[0].windows)
    {
        return Err(invalid(
            "SMA requires matching session windows across the selected snapshots",
        ));
    }
    let cash = input.starting_cash_paise;
    Ok(Box::new(move || {
        let native: Vec<_> = stocks
            .iter()
            .map(|stock| (stock.instrument, stock.candles.as_slice()))
            .collect();
        let frames = native_sma::simulate(&native, &stocks[0].windows, config, costs, cash)?;
        report::summarize(&stocks, frames, cash, costs)
    }))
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
