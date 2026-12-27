use super::*;
use crate::providers::{self, Live};
use chrono::{NaiveDate, TimeDelta};

pub(super) const REVISION: &str = "Upstox NSE · incoming quotes";

pub(super) struct Review {
    pub strategy: Strategy,
    pub parameters: serde_json::Map<String, serde_json::Value>,
    pub sources: Vec<Recording>,
    pub keys: BTreeMap<String, String>,
    pub hash: String,
    pub open: bool,
}

pub(super) async fn review(pool: &PgPool, selection: Selection) -> Result<Review, ApiError> {
    let mut conn = pool.acquire().await?;
    let settings = providers::settings(&mut conn)
        .await
        .map_err(|(status, body)| ApiError::new(status, body.error.clone()))?;
    drop(conn);
    if settings.live != Live::Upstox || crate::auth::setting("UPSTOX_ACCESS_TOKEN")?.is_none() {
        return Err(ApiError::conflict(
            "No eligible live paper data connection. Select and connect Upstox in Settings.",
        ));
    }
    let definition = strategies::definition(&selection.strategy, selection.version)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Strategy version is unavailable"))?;
    let strategy = Strategy::Compiled(format!("{}@{}", definition.id, definition.version));
    if strategy.compiled().is_none() {
        return Err(ApiError::conflict(format!(
            "{} does not have an incoming-market evaluator yet: {}",
            definition.label, definition.requires
        )));
    }
    let parameters = definition
        .resolve(selection.parameters)
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))?;
    if selection.symbols.is_empty()
        || selection.symbols.len() > 100
        || selection
            .symbols
            .iter()
            .any(|symbol| !providers::symbol_valid(symbol))
        || selection.symbols.iter().collect::<BTreeSet<_>>().len() != selection.symbols.len()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Choose 1 to 100 distinct NSE equity symbols",
        ));
    }
    if let Some(symbol) = definition.fixed_symbol
        && (selection.symbols.len() != 1 || selection.symbols[0] != symbol)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("Choose {symbol} as the only stock"),
        ));
    }
    let mut jobs = tokio::task::JoinSet::new();
    let mut keys = BTreeMap::new();
    for symbols in selection.symbols.chunks(8) {
        for symbol in symbols.iter().cloned() {
            jobs.spawn(async move {
                let key = providers::upstox_key(&symbol).await?;
                anyhow::Ok((format!("{symbol}.NSE"), key))
            });
        }
        while let Some(result) = jobs.join_next().await {
            let (symbol, key) = result
                .map_err(anyhow::Error::from)?
                .map_err(|error| ApiError::conflict(format!("Upstox: {error}")))?;
            keys.insert(symbol, key);
        }
    }
    let now = Utc::now();
    let windows = providers::nse_windows(day(now))
        .await
        .map_err(|error| ApiError::conflict(format!("Upstox market schedule: {error}")))?;
    let open = is_open(&windows, now);
    let quotes = quotes(keys.values().map(String::as_str))
        .await
        .map_err(|error| ApiError::conflict(format!("Upstox live data connection: {error}")))?;
    for (symbol, key) in &keys {
        if open && !quotes.contains_key(key) {
            return Err(ApiError::conflict(format!(
                "{symbol}: Upstox did not return a quote for this stock"
            )));
        }
    }
    let hash = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(REVISION, &keys)).map_err(anyhow::Error::from)?)
    );
    let sources = keys
        .keys()
        .map(|instrument| Recording {
            instrument: instrument.clone(),
            revision: REVISION.into(),
            frames: Vec::new(),
            hash: hash.clone(),
        })
        .collect();
    Ok(Review {
        strategy,
        parameters,
        sources,
        keys,
        hash,
        open,
    })
}

type Window = (DateTime<Utc>, DateTime<Utc>);
fn day(now: DateTime<Utc>) -> NaiveDate {
    (now + TimeDelta::minutes(330)).date_naive()
}
fn is_open(windows: &[Window], now: DateTime<Utc>) -> bool {
    windows
        .iter()
        .any(|&(start, end)| start <= now && now < end)
}

#[derive(Deserialize)]
struct QuoteSnapshot {
    instrument_token: String,
    timestamp: DateTime<Utc>,
    depth: Option<Depth>,
    #[serde(default)]
    cas_eligible: bool,
}

#[derive(Deserialize)]
struct Depth {
    buy: Vec<Level>,
    sell: Vec<Level>,
}
#[derive(Deserialize)]
struct Level {
    price: f64,
    quantity: i64,
}

fn price_paise(price: f64) -> Option<i64> {
    let price = (price * 100.0).round();
    (price > 0.0 && price <= 100_000_000_000.0).then_some(price as i64)
}

#[derive(Deserialize)]
struct MarketStatus {
    exchange: String,
    status: String,
    cas_eligible_status: Option<TradingStatus>,
}

#[derive(Deserialize)]
struct TradingStatus {
    status: String,
}

impl MarketStatus {
    fn continuous(&self, cas_eligible: bool) -> bool {
        self.exchange == "NSE"
            && self.status == "NORMAL_OPEN"
            && (!cas_eligible
                || self
                    .cas_eligible_status
                    .as_ref()
                    .is_none_or(|phase| phase.status == "NORMAL_OPEN"))
    }
}

impl QuoteSnapshot {
    fn book(&self) -> Option<TopOfBook> {
        let depth = self.depth.as_ref()?;
        let bid = depth.buy.first()?;
        let ask = depth.sell.first()?;
        let bid_paise = price_paise(bid.price)?;
        let ask_paise = price_paise(ask.price)?;
        (bid.quantity > 0 && ask.quantity > 0 && bid_paise <= ask_paise).then_some(TopOfBook {
            bid_paise,
            ask_paise,
            bid_shares: bid.quantity,
            ask_shares: ask.quantity,
        })
    }
}

async fn quotes<'a>(
    keys: impl Iterator<Item = &'a str>,
) -> anyhow::Result<BTreeMap<String, QuoteSnapshot>> {
    let keys: Vec<_> = keys.collect::<BTreeSet<_>>().into_iter().collect();
    let mut book = BTreeMap::new();
    for batch in keys.chunks(500) {
        let data: BTreeMap<String, QuoteSnapshot> = providers::upstox(
            "v3/market-quote/quotes",
            &[("instrument_key", &batch.join(","))],
        )
        .await?;
        book.extend(
            data.into_values()
                .map(|quote| (quote.instrument_token.clone(), quote)),
        );
    }
    Ok(book)
}

#[derive(Deserialize)]
struct Ohlc {
    instrument_token: String,
    prev_ohlc: Option<Candle>,
}
#[derive(Deserialize)]
struct Candle {
    ts: i64,
    close: f64,
}

pub(super) async fn worker(pool: PgPool) {
    let mut schedule = None;
    loop {
        if let Err(error) = tick(&pool, &mut schedule).await {
            eprintln!("Incoming paper worker: {error:#}");
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

async fn tick(
    pool: &PgPool,
    schedule: &mut Option<(NaiveDate, Vec<Window>)>,
) -> anyhow::Result<()> {
    let keys: BTreeSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT state->>'live_key' FROM paper_runs WHERE state->>'live_key' IS NOT NULL
         AND state->'view'->>'status' IN ('running', 'paused', 'closing')
         AND state->'view'->>'feedStatus' IN ('available', 'waitingForMarket', 'waitingForData')",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let now = Utc::now();
    if schedule.as_ref().is_none_or(|(date, _)| *date != day(now)) {
        *schedule = Some((day(now), providers::nse_windows(day(now)).await?));
    }
    let windows = &schedule.as_ref().expect("schedule loaded").1;
    let scheduled = is_open(windows, now);
    let status: anyhow::Result<MarketStatus> = if scheduled {
        providers::upstox("v2/market/status/NSE", &[]).await
    } else {
        Ok(MarketStatus {
            exchange: "NSE".into(),
            status: "NORMAL_CLOSE".into(),
            cas_eligible_status: None,
        })
    };
    let normal = status.as_ref().is_ok_and(|value| value.continuous(false));
    let mut candles = BTreeMap::new();
    let quotes = if normal {
        let keys = keys.iter().map(String::as_str).collect::<Vec<_>>();
        for batch in keys.chunks(500) {
            let data: anyhow::Result<BTreeMap<String, Ohlc>> = providers::upstox(
                "v3/market-quote/ohlc",
                &[("instrument_key", &batch.join(",")), ("interval", "I1")],
            )
            .await;
            if let Ok(data) = data {
                candles.extend(
                    data.into_values()
                        .filter_map(|row| Some((row.instrument_token, row.prev_ohlc?))),
                );
            }
        }
        quotes(keys.into_iter()).await
    } else {
        Ok(BTreeMap::new())
    };

    let (mut tx, mut state) = load(pool).await?;
    let mut remaining = BTreeMap::new();
    for index in 0..state.runs.len() {
        let run = &state.runs[index];
        let Some(key) = run.live_key.as_ref().filter(|key| keys.contains(*key)) else {
            continue;
        };
        if !run.active()
            || matches!(
                run.view.feed_status,
                FeedStatus::Interrupted | FeedStatus::AwaitingReview
            )
        {
            continue;
        }
        let spendable = state.spendable(run, state.balance().available_paise);
        let key = key.clone();
        let run = &mut state.runs[index];
        let now = Utc::now();
        let cas_eligible = quotes
            .as_ref()
            .ok()
            .and_then(|book| book.get(&key))
            .is_some_and(|snapshot| snapshot.cas_eligible);
        if !is_open(windows, now)
            || status
                .as_ref()
                .is_ok_and(|market| !market.continuous(cas_eligible))
        {
            if run.view.feed_status != FeedStatus::WaitingForMarket {
                run.cancel_pending("Paper IOC expired when the market closed.");
                run.view.feed_status = FeedStatus::WaitingForMarket;
                run.close_state = None;
                save(&mut tx, run).await?;
            }
            continue;
        }
        let quote = quotes
            .as_ref()
            .ok()
            .and_then(|quotes| quotes.get(&key))
            .filter(|quote| {
                quote.timestamp <= now
                    && now - quote.timestamp <= TimeDelta::seconds(5)
                    && is_open(windows, quote.timestamp)
            });
        let Some((snapshot, book)) = quote.and_then(|quote| Some((quote, quote.book()?))) else {
            if run.view.feed_status == FeedStatus::Available {
                run.gap_unresolved |= run.pending();
                run.interrupt(
                    "Fresh Upstox top-of-book unavailable. Reconcile before resuming.",
                    None,
                );
                save(&mut tx, run).await?;
            } else if run.view.feed_status != FeedStatus::WaitingForData {
                run.view.feed_status = FeedStatus::WaitingForData;
                save(&mut tx, run).await?;
            }
            continue;
        };
        if run
            .view
            .valuation_time
            .is_some_and(|prior| prior >= snapshot.timestamp)
        {
            continue;
        }
        let minute = snapshot.timestamp.timestamp().div_euclid(60) * 60;
        let close = candles
            .get(&key)
            .filter(|bar| {
                bar.ts == (minute - 60) * 1000
                    && DateTime::from_timestamp(minute - 60, 0)
                        .is_some_and(|start| is_open(windows, start))
                    && run
                        .close_state
                        .as_ref()
                        .is_none_or(|(prior, _)| prior.timestamp() < minute)
            })
            .and_then(|bar| price_paise(bar.close))
            .map(|price| price as u64);
        if run.view.feed_status != FeedStatus::Available {
            if close.is_none() && run.view.status == RunStatus::Running {
                continue;
            }
            run.view.feed_status = FeedStatus::Available;
            run.event(
                "liveFeedReady",
                "Fresh NSE market data is available.",
                Some(snapshot.timestamp),
            );
        }
        let frame = Frame {
            time: snapshot.timestamp,
            quote: Some(book),
            entry_one: false,
            entry_two: false,
            close_only: false,
            close_paise: close,
        };
        let cursor = run.cursor;
        if run.view.status != RunStatus::Paused || run.pending() {
            run.apply_frame(
                &frame,
                cursor,
                book,
                remaining.entry(key).or_insert(book),
                spendable,
            )?;
        } else {
            run.mark(book.bid_paise, frame.time);
        }
        save(&mut tx, run).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_auction_is_not_an_executable_continuous_book() -> anyhow::Result<()> {
        let state: MarketStatus = serde_json::from_value(serde_json::json!({
            "exchange": "NSE", "status": "NORMAL_OPEN",
            "cas_eligible_status": { "status": "CTS_CLOSE" }
        }))?;
        assert!(state.continuous(false));
        assert!(!state.continuous(true));
        let snapshot: QuoteSnapshot = serde_json::from_value(serde_json::json!({
            "instrument_token": "NSE_EQ|INE002A01018",
            "timestamp": "2026-12-28T09:15:02+05:30",
            "depth": { "buy": [{ "price": 100.05, "quantity": 3 }],
                       "sell": [{ "price": 100.10, "quantity": 5 }] }
        }))?;
        let book = snapshot.book().expect("executable two-sided book");
        assert_eq!(
            (
                book.bid_paise,
                book.bid_shares,
                book.ask_paise,
                book.ask_shares
            ),
            (10_005, 3, 10_010, 5)
        );
        Ok(())
    }
}
