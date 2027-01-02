use super::*;
use crate::{
    kite,
    providers::{self, Live},
};
use chrono::{NaiveDate, TimeDelta};

const UPSTOX_REVISION: &str = "Upstox NSE · incoming quotes";
const KITE_REVISION: &str = "Zerodha Kite Connect NSE · incoming quotes";

#[derive(Clone, Copy)]
enum Feed {
    Upstox,
    Kite,
}

impl Feed {
    fn revision(self) -> &'static str {
        match self {
            Self::Upstox => UPSTOX_REVISION,
            Self::Kite => KITE_REVISION,
        }
    }

    fn owns(self, key: &str) -> bool {
        match self {
            Self::Upstox => key.starts_with("NSE_EQ|"),
            Self::Kite => kite_key(key).is_some(),
        }
    }

    async fn instrument(self, broker: Option<&Zerodha>, symbol: &str) -> anyhow::Result<String> {
        match self {
            Self::Upstox => providers::upstox_key(symbol).await,
            Self::Kite => Ok(format!(
                "NSE:{symbol}:{}",
                kite::instrument(broker, symbol).await?
            )),
        }
    }
}

fn kite_key(key: &str) -> Option<(&str, u32)> {
    let (symbol, token) = key.rsplit_once(':')?;
    symbol.strip_prefix("NSE:")?;
    Some((symbol, token.parse().ok()?))
}

pub(super) struct Review {
    pub strategy: Strategy,
    pub parameters: serde_json::Map<String, serde_json::Value>,
    pub sources: Vec<Recording>,
    pub keys: BTreeMap<String, String>,
    pub hash: String,
    pub open: bool,
    pub revision: &'static str,
}

pub(super) async fn review(
    pool: &PgPool,
    broker: Option<Arc<Zerodha>>,
    selection: Selection,
) -> Result<Review, ApiError> {
    let mut conn = pool.acquire().await?;
    let settings = providers::settings(&mut conn)
        .await
        .map_err(|(status, body)| ApiError::new(status, body.error.clone()))?;
    drop(conn);
    let feed = match settings.live {
        Live::Upstox if crate::auth::setting("UPSTOX_ACCESS_TOKEN")?.is_some() => Feed::Upstox,
        Live::Zerodha => Feed::Kite,
        _ => {
            return Err(ApiError::conflict(
                "No eligible live paper data connection. Select a connected provider in Settings.",
            ));
        }
    };
    let revision = feed.revision();
    let selection = selection.validate()?;
    selection.check_fixed_symbol()?;
    let ValidatedSelection {
        definition,
        parameters,
        symbols,
    } = selection;
    let strategy = Strategy::Compiled(format!("{}@{}", definition.id, definition.version));
    if strategy.compiled().is_none() {
        return Err(ApiError::conflict(format!(
            "{} does not have an incoming-market evaluator yet: {}",
            definition.label, definition.requires
        )));
    }
    let mut jobs = tokio::task::JoinSet::new();
    let mut keys = BTreeMap::new();
    for symbols in symbols.chunks(8) {
        for symbol in symbols.iter().cloned() {
            let broker = broker.clone();
            jobs.spawn(async move {
                let key = feed.instrument(broker.as_deref(), &symbol).await?;
                anyhow::Ok((format!("{symbol}.NSE"), key))
            });
        }
        while let Some(result) = jobs.join_next().await {
            let (symbol, key) = result
                .map_err(anyhow::Error::from)?
                .map_err(|error| ApiError::conflict(format!("{revision}: {error}")))?;
            keys.insert(symbol, key);
        }
    }
    let now = Utc::now();
    let windows = providers::nse_windows(day(now))
        .await
        .map_err(|error| ApiError::conflict(format!("NSE market schedule: {error}")))?;
    let windows = feed_windows(feed, windows);
    let open = is_open(&windows, now);
    let quotes = match feed {
        Feed::Upstox => upstox_quotes(keys.values().map(String::as_str)).await,
        Feed::Kite if open => {
            async {
                static REVIEW_STREAM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
                let _review = REVIEW_STREAM.lock().await;
                let mut stream = kite::QuoteStream::new(
                    broker.clone(),
                    kite_tokens(keys.values().map(String::as_str)),
                );
                stream.wait_for_quotes(Duration::from_secs(8)).await?;
                Ok(kite_quotes(&stream, keys.values().map(String::as_str)))
            }
            .await
        }
        Feed::Kite => Ok(BTreeMap::new()),
    }
    .map_err(|error| ApiError::conflict(format!("{revision}: {error}")))?;
    for (symbol, key) in &keys {
        let received = Utc::now();
        let available = quotes.get(key).is_some_and(|quote| match feed {
            Feed::Upstox => true,
            Feed::Kite => {
                quote.timestamp <= received
                    && received - quote.timestamp <= TimeDelta::seconds(5)
                    && is_open(&windows, quote.timestamp)
                    && quote.book().is_some()
            }
        });
        if open && !available {
            return Err(ApiError::conflict(format!(
                "{symbol}: {revision} did not return a quote for this stock"
            )));
        }
    }
    let hash = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(revision, &keys)).map_err(anyhow::Error::from)?)
    );
    let sources = keys
        .keys()
        .map(|instrument| Recording {
            instrument: instrument.clone(),
            revision: revision.into(),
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
        revision,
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

fn feed_windows(feed: Feed, mut windows: Vec<Window>) -> Vec<Window> {
    if matches!(feed, Feed::Kite) {
        // Kite quotes do not distinguish auction phases. Only use the intersection
        // of the exchange calendar and regular NSE continuous-trading hours.
        for (start, end) in &mut windows {
            let date = day(*start);
            let regular = |h, m| {
                date.and_hms_opt(h, m, 0)
                    .unwrap()
                    .and_local_timezone(kite::ist())
                    .unwrap()
                    .to_utc()
            };
            *start = (*start).max(regular(9, 15));
            *end = (*end).min(regular(15, 30));
        }
        windows.retain(|(start, end)| start < end);
    }
    windows
}

#[derive(Deserialize)]
struct QuoteSnapshot {
    instrument_token: String,
    timestamp: DateTime<Utc>,
    depth: Option<Depth>,
    #[serde(default)]
    cas_eligible: bool,
}

#[derive(Clone, Deserialize)]
struct Depth {
    buy: Vec<Level>,
    sell: Vec<Level>,
}
#[derive(Clone, Deserialize)]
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

async fn upstox_quotes<'a>(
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

fn kite_tokens<'a>(keys: impl Iterator<Item = &'a str>) -> BTreeSet<u32> {
    keys.filter_map(|key| kite_key(key).map(|(_, token)| token))
        .collect()
}

fn kite_quotes<'a>(
    stream: &kite::QuoteStream,
    keys: impl Iterator<Item = &'a str>,
) -> BTreeMap<String, QuoteSnapshot> {
    let levels = |rows: &[kiteconnect::ticker::DepthEntry]| {
        rows.iter()
            .map(|row| Level {
                price: row.price,
                quantity: i64::from(row.quantity),
            })
            .collect()
    };
    let latest = stream.quotes();
    keys.filter_map(|key| {
        let (_, token) = kite_key(key)?;
        let quote = latest.get(&token)?;
        let timestamp = DateTime::from_timestamp(i64::from(quote.exchange_time?), 0)?;
        Some((
            key.into(),
            QuoteSnapshot {
                instrument_token: key.into(),
                timestamp,
                depth: quote.depth.as_ref().map(|depth| Depth {
                    buy: levels(&depth.buy),
                    sell: levels(&depth.sell),
                }),
                cas_eligible: false,
            },
        ))
    })
    .collect()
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

#[derive(Default)]
struct KiteBars {
    minute: Option<i64>,
    pending: tokio::task::JoinSet<Option<(String, Candle)>>,
    ready: BTreeMap<String, Candle>,
}

impl KiteBars {
    fn update(
        &mut self,
        broker: &Option<Arc<Zerodha>>,
        now: DateTime<Utc>,
        keys: &BTreeSet<String>,
        windows: &[Window],
    ) {
        let minute = now.timestamp().div_euclid(60) * 60;
        if self.minute != Some(minute) {
            self.minute = Some(minute);
            self.pending.abort_all();
            self.ready.clear();
        }
        while let Some(result) = self.pending.try_join_next() {
            if let Ok(Some((key, bar))) = result
                && bar.ts == (minute - 60) * 1000
            {
                self.ready.insert(key, bar);
            }
        }
        // A candle may not be published at the minute boundary; retry missing
        // bars on later quote polls without fetching bars already received.
        if !self.pending.is_empty() {
            return;
        }
        let Some(start) =
            DateTime::from_timestamp(minute - 60, 0).filter(|start| is_open(windows, *start))
        else {
            return;
        };
        for key in keys.iter().filter(|key| !self.ready.contains_key(*key)) {
            let Some((_, token)) = kite_key(key) else {
                continue;
            };
            let key = key.clone();
            let broker = broker.clone();
            self.pending.spawn(async move {
                let from = start.with_timezone(&kite::ist()).naive_local();
                let rows = kite::history(
                    broker.as_deref(),
                    token,
                    from,
                    from + TimeDelta::seconds(59),
                )
                .await
                .ok()?;
                let close = rows
                    .iter()
                    .filter(|row| {
                        row.first().and_then(serde_json::Value::as_i64) == Some(start.timestamp())
                    })
                    .find_map(|row| row.get(4)?.as_f64())?;
                Some((
                    key,
                    Candle {
                        ts: start.timestamp_millis(),
                        close,
                    },
                ))
            });
        }
    }
}

pub(super) async fn worker(pool: PgPool, broker: Option<Arc<Zerodha>>) {
    tokio::join!(
        feed_worker(&pool, Feed::Upstox, None),
        feed_worker(&pool, Feed::Kite, broker)
    );
}

async fn feed_worker(pool: &PgPool, feed: Feed, broker: Option<Arc<Zerodha>>) {
    let mut schedule = None;
    let mut kite_bars = KiteBars::default();
    let mut kite_stream = None;
    let mut runtime = Runtime::default();
    loop {
        if let Err(error) = tick(
            pool,
            feed,
            &broker,
            &mut schedule,
            &mut kite_bars,
            &mut kite_stream,
            &mut runtime,
        )
        .await
        {
            eprintln!("Incoming paper worker ({}): {error:#}", feed.revision());
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

async fn tick(
    pool: &PgPool,
    feed: Feed,
    broker: &Option<Arc<Zerodha>>,
    schedule: &mut Option<(NaiveDate, Vec<Window>)>,
    kite_bars: &mut KiteBars,
    kite_stream: &mut Option<kite::QuoteStream>,
    runtime: &mut Runtime,
) -> anyhow::Result<()> {
    let keys: BTreeSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT state->>'live_key' FROM paper_runs WHERE state->>'live_key' IS NOT NULL
         AND state->'view'->>'status' IN ('running', 'paused', 'closing')
         AND state->'view'->>'feedStatus' IN ('available', 'waitingForMarket', 'waitingForData')",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .filter(|key| feed.owns(key))
    .collect();
    if keys.is_empty() {
        *kite_stream = None;
        return Ok(());
    }
    let now = Utc::now();
    if schedule.as_ref().is_none_or(|(date, _)| *date != day(now)) {
        *schedule = Some((
            day(now),
            feed_windows(feed, providers::nse_windows(day(now)).await?),
        ));
    }
    let windows = &schedule.as_ref().expect("schedule loaded").1;
    let scheduled = is_open(windows, now);
    let status: anyhow::Result<MarketStatus> = match feed {
        Feed::Upstox if scheduled => providers::upstox("v2/market/status/NSE", &[]).await,
        _ => Ok(MarketStatus {
            exchange: "NSE".into(),
            status: if scheduled {
                "NORMAL_OPEN"
            } else {
                "NORMAL_CLOSE"
            }
            .into(),
            cas_eligible_status: None,
        }),
    };
    let normal = status.as_ref().is_ok_and(|value| value.continuous(false));
    let mut upstox_candles = BTreeMap::new();
    let mut candles = &upstox_candles;
    let quotes = if normal {
        let inputs = keys.iter().map(String::as_str).collect::<Vec<_>>();
        match feed {
            Feed::Upstox => {
                for batch in inputs.chunks(500) {
                    let data: anyhow::Result<BTreeMap<String, Ohlc>> = providers::upstox(
                        "v3/market-quote/ohlc",
                        &[("instrument_key", &batch.join(",")), ("interval", "I1")],
                    )
                    .await;
                    if let Ok(data) = data {
                        upstox_candles.extend(
                            data.into_values()
                                .filter_map(|row| Some((row.instrument_token, row.prev_ohlc?))),
                        );
                    }
                }
                candles = &upstox_candles;
                upstox_quotes(inputs.into_iter()).await
            }
            Feed::Kite => {
                kite_bars.update(broker, now, &keys, windows);
                candles = &kite_bars.ready;
                let tokens = kite_tokens(keys.iter().map(String::as_str));
                if kite_stream
                    .as_ref()
                    .is_none_or(|stream| !stream.matches(&tokens))
                {
                    *kite_stream = None;
                    *kite_stream = Some(kite::QuoteStream::new(broker.clone(), tokens));
                }
                let stream = kite_stream.as_mut().expect("Kite stream started");
                let _ = stream.wait_for_quotes(Duration::from_secs(2)).await;
                Ok(kite_quotes(stream, inputs.into_iter()))
            }
        }
    } else {
        *kite_stream = None;
        Ok(BTreeMap::new())
    };

    let (mut tx, mut state) = load(pool).await?;
    let mut remaining =
        state.remaining_books(quotes.iter().flat_map(|map| map.iter()).filter_map(
            |(key, snapshot)| Some((key.as_str(), snapshot.timestamp, snapshot.book()?)),
        ));
    let mut matcher = std::mem::take(runtime);
    matcher.retain(
        state
            .runs
            .iter()
            .filter(|run| run.live_key.as_ref().is_some_and(|key| keys.contains(key))),
    )?;
    matcher.matcher.next_frame();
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
        let available = state.balance().available_paise;
        let spendable = state.spendable(run, available);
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
                run.closes.clear();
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
                    &format!(
                        "Fresh top-of-book unavailable from {}. Reconcile before resuming.",
                        feed.revision()
                    ),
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
                        .closes
                        .last()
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
        let prior_position = run.view.position_shares;
        let cursor = run.cursor;
        if run.view.status != RunStatus::Paused || run.pending() {
            run.apply_frame(
                &frame,
                cursor,
                book,
                &mut remaining
                    .get_mut(key.as_str())
                    .context("Missing snapshot depth")?
                    .1,
                (spendable, available),
                &mut matcher,
            )?;
        } else {
            run.mark(book.bid_paise, frame.time);
        }
        if run.view.position_shares != prior_position {
            for changed in state.reconcile_charges()? {
                if changed != index {
                    save(&mut tx, &state.runs[changed]).await?;
                }
            }
        }
        save(&mut tx, &state.runs[index]).await?;
    }
    tx.commit().await?;
    *runtime = matcher;
    Ok(())
}

impl AccountState {
    // A closed neighbor can rejoin while the same provider snapshot is still fresh.
    pub(super) fn remaining_books<'a>(
        &self,
        quotes: impl IntoIterator<Item = (&'a str, DateTime<Utc>, TopOfBook)>,
    ) -> BTreeMap<&'a str, (DateTime<Utc>, TopOfBook)> {
        let mut books: BTreeMap<_, _> = quotes
            .into_iter()
            .map(|(key, time, book)| (key, (time, book)))
            .collect();
        for run in &self.runs {
            let Some((time, book)) = run.live_key.as_deref().and_then(|key| books.get_mut(key))
            else {
                continue;
            };
            for order in &run.view.orders {
                for fill in order.fills.iter().filter(|fill| fill.quote_time == *time) {
                    let shares = match order.side {
                        OrderSide::Buy => &mut book.ask_shares,
                        OrderSide::Sell => &mut book.bid_shares,
                    };
                    *shares = shares.saturating_sub(fill.shares).max(0);
                }
            }
        }
        books
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incoming_paper_streams_are_partitioned_before_subscription() {
        let keys = [
            "NSE:INFY:408065",
            "NSE_EQ|INE009A01021",
            "INFY.NSE",
            "INFY.NS",
            "recording:INFY",
        ];
        for (feed, expected) in [(Feed::Kite, keys[0]), (Feed::Upstox, keys[1])] {
            let eligible: Vec<_> = keys.into_iter().filter(|key| feed.owns(key)).collect();
            assert_eq!(eligible, [expected]);
        }
    }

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
