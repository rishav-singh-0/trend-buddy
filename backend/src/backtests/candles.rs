use anyhow::{Context, ensure};
use chrono::NaiveDate;
use sqlx::postgres::PgConnection;
use trend_buddy_strategy_core::replay::{CandleInput, NativeCandle};

use super::{ApiError, invalid};
use crate::snapshot_import::api_error;

pub(super) async fn load_candles(
    connection: &mut PgConnection,
    from: NaiveDate,
    to: NaiveDate,
    stock: &mut super::Stock,
    acquisition: Option<super::Acquisition<'_>>,
) -> Result<CandleInput, ApiError> {
    if stock.revision.is_empty() {
        let acquisition =
            acquisition.ok_or_else(|| invalid("Saved backtest has no pinned candle revision"))?;
        stock.revision = crate::snapshot_import::pin_history(
            connection,
            &stock.symbol,
            from,
            to,
            acquisition.settings,
            acquisition.broker,
        )
        .await?;
    }
    let input = load_revision(connection, from, to, stock).await?;
    if input.candles.is_empty() {
        return Err(invalid(format!(
            "{}: no observed candles in the requested range",
            stock.symbol
        )));
    }
    Ok(input)
}

pub(super) async fn load_revision(
    connection: &mut PgConnection,
    from: NaiveDate,
    to: NaiveDate,
    stock: &super::Stock,
) -> Result<CandleInput, ApiError> {
    let (snapshot, rows, sessions, calendar) =
        crate::snapshot_import::backtest_range(connection, &stock.revision, from, to)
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
    let windows = sessions
        .iter()
        .flat_map(|session| session.windows())
        .collect::<Vec<_>>();
    Ok(CandleInput {
        symbol: stock.symbol.clone(),
        candles,
        windows,
        calendar,
        source: snapshot.metadata.source,
        adjustment: snapshot.metadata.adjustment_policy,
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
