use std::{future::Future, time::Duration as Timeout};
use tokio::{sync::Mutex, time::Instant};

use anyhow::{Context, ensure};
use serde_json::Value;

use super::time_series::{IndexedDay, complete_calendar, observations, pin_range};
use super::*;
use crate::{
    broker::Zerodha,
    providers::{self, History, Settings},
};

pub(crate) async fn pin_history(
    connection: &mut PgConnection,
    stock: &str,
    from: NaiveDate,
    to: NaiveDate,
    settings: Settings,
    broker: Option<&Zerodha>,
) -> Result<String, ApiError> {
    if !providers::symbol_valid(stock)
        || !(1..=2192).contains(&((to - from).num_days() + 1))
        || !(1900..=9998).contains(&from.year())
        || !(1900..=9998).contains(&to.year())
    {
        return Err(invalid(
            "Choose a valid NSE equity symbol and up to 2192 ordered calendar dates",
        ));
    }
    let mut errors = Vec::new();
    let mut missing_history = None;
    for provider in [
        Some(settings.historical),
        (settings.yfinance_fallback && settings.historical != History::Yfinance)
            .then_some(History::Yfinance),
    ]
    .into_iter()
    .flatten()
    {
        let result = match provider {
            History::Assigned => pin_range(connection, stock, from, to, None, false).await,
            _ => pin_download(connection, stock, from, to, provider, broker, false).await,
        };
        match result {
            Ok(revision) => return Ok(revision),
            Err((StatusCode::UNPROCESSABLE_ENTITY, Json(mut body))) => {
                if let Some(mut coverage) = body.missing_history.take() {
                    coverage.provider = Some(match provider {
                        History::Assigned => "Assigned imports",
                        History::Zerodha => "Zerodha",
                        History::ZerodhaKiteCli => "Zerodha Kite CLI",
                        History::Upstox => "Upstox",
                        History::Yfinance => "yfinance",
                    });
                    missing_history.get_or_insert(coverage);
                }
                errors.push(body.error);
            }
            Err(error) => return Err(error),
        }
    }
    let mut error = invalid(format!(
        "{stock} · 1m · {from} to {to}: {}",
        errors.join("; ")
    ));
    error.1.missing_history = missing_history;
    Err(error)
}

// The scored pin selects the source. Warm-up never triggers provider fallback.
pub(crate) async fn pin_warmup(
    connection: &mut PgConnection,
    snapshot: &StoredSnapshot,
    from: NaiveDate,
    to: NaiveDate,
    broker: Option<&Zerodha>,
) -> Result<String, ApiError> {
    let metadata = &snapshot.metadata;
    let source = Some((
        metadata.source.as_str(),
        metadata.adjustment_policy.as_str(),
    ));
    let provider = match (
        metadata.source.as_str(),
        metadata.adjustment_policy.as_str(),
    ) {
        ("zerodha-kite", "provider-native") => Some(History::Zerodha),
        (crate::kite_cli::ID, "provider-native") => Some(History::ZerodhaKiteCli),
        ("upstox", "provider-native") => Some(History::Upstox),
        ("yfinance", "yahoo-ohlc-auto-adjust-disabled") => Some(History::Yfinance),
        _ => None,
    };
    if let Some(provider) = provider {
        match pin_download(
            connection,
            &metadata.symbol,
            from,
            to,
            provider,
            broker,
            true,
        )
        .await
        {
            Ok(revision) => return Ok(revision),
            Err(error)
                if matches!(
                    error.0,
                    StatusCode::CONFLICT | StatusCode::INTERNAL_SERVER_ERROR
                ) =>
            {
                return Err(error);
            }
            Err(_) => {} // An unavailable download does not invalidate stored warm-up.
        }
    }
    pin_range(connection, &metadata.symbol, from, to, source, true).await
}

fn validate_history_session(session: &Session, now: DateTime<Utc>) -> Result<(), ApiError> {
    if session.ends_at <= now {
        return Ok(());
    }
    let close = session.ends_at + Duration::minutes(330);
    // Changing providers cannot make an unfinished trading session complete.
    Err(api_error(
        StatusCode::BAD_REQUEST,
        format!(
            "The NSE session on {} hasn’t closed yet. Choose an earlier end date, or try again after {} IST.",
            session.date.format("%-d %b %Y"),
            close.format("%H:%M"),
        ),
    ))
}

async fn pin_download(
    connection: &mut PgConnection,
    stock: &str,
    from: NaiveDate,
    to: NaiveDate,
    provider: History,
    broker: Option<&Zerodha>,
    allow_gaps: bool,
) -> Result<String, ApiError> {
    let (source, adjustment) = match provider {
        History::Zerodha => ("zerodha-kite", "provider-native"),
        History::ZerodhaKiteCli => (crate::kite_cli::ID, "provider-native"),
        History::Upstox => ("upstox", "provider-native"),
        History::Yfinance => ("yfinance", "yahoo-ohlc-auto-adjust-disabled"),
        History::Assigned => unreachable!(),
    };
    // With an explicit workspace calendar, revalidate against that declaration.
    if std::env::var_os("NSE_CALENDAR_PATH").is_none()
        && !session_profiles::needs_instrument_profile(from, to)
    {
        match pin_range(
            connection,
            stock,
            from,
            to,
            Some((source, adjustment)),
            false,
        )
        .await
        {
            Ok(revision) => return Ok(revision),
            Err((StatusCode::UNPROCESSABLE_ENTITY, _)) => {}
            Err(error) => return Err(error),
        }
    }
    if provider == History::Yfinance && from < Utc::now().date_naive() - Duration::days(60) {
        return Err(invalid(
            "yfinance: requested minute history is outside its intraday window",
        ));
    }
    if provider == History::Zerodha && broker.is_none() {
        return Err(invalid("zerodha-kite: Zerodha is not configured"));
    }
    if provider == History::Upstox
        && crate::auth::setting("UPSTOX_ACCESS_TOKEN")
            .ok()
            .flatten()
            .is_none()
    {
        return Err(invalid("upstox: Upstox access token is not configured"));
    }
    let mut calendar = if let Some(path) = std::env::var_os("NSE_CALENDAR_PATH") {
        let mut calendar: CalendarDeclaration = std::fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .ok_or_else(|| invalid("NSE calendar configuration could not be read"))?;
        calendar.days.retain(|day| {
            day.session_date
                .parse::<NaiveDate>()
                .is_ok_and(|date| (from..=to).contains(&date))
        });
        let days = declared_schedule(&calendar, from..=to, false)?
            .into_iter()
            .map(|(date, session)| {
                session
                    .as_ref()
                    .map_or_else(|| RangeDay::closed(date), RangeDay::open)
            })
            .collect::<Vec<_>>();
        RangeCoverage {
            calendar_id: declared_calendar_id(&calendar.source, &days),
            calendar_source: Some(calendar.source),
            days,
        }
    } else {
        let mut stored: Vec<super::time_series::IndexedDay> = sqlx::query_as(
            "WITH distinct_windows AS (
                 SELECT d.session_date, d.starts_at, d.ends_at, d.breaks, min(d.calendar_id) AS calendar_id
                 FROM historical_series_days d JOIN candle_series s ON s.id = d.series_id
                 JOIN instruments i ON i.id = s.instrument_id JOIN venues v ON v.id = i.venue_id
                 WHERE v.code = 'NSE' AND i.asset_class = 'equity' AND i.symbol = $5 AND d.session_date BETWEEN $1 AND $2
                   AND NOT (d.session_date >= $3 AND d.session_date < $4)
                 GROUP BY d.session_date, d.starts_at, d.ends_at, d.breaks
             ), consistent AS (
                 SELECT session_date FROM distinct_windows GROUP BY session_date HAVING count(*) = 1
             )
             SELECT w.* FROM distinct_windows w JOIN consistent c USING (session_date) ORDER BY session_date"
        )
        .bind(from)
        .bind(to)
        .bind(session_profiles::FIRST_EARLY_AUCTION)
        .bind(session_profiles::END_EARLY_AUCTION)
        .bind(stock)
        .fetch_all(&mut *connection)
        .await
        .map_err(database_error)?;
        let existing = stored
            .iter()
            .map(|row| row.day.session_date)
            .collect::<std::collections::BTreeSet<_>>();
        let missing = from
            .iter_days()
            .take_while(|date| *date <= to)
            .filter(|date| {
                !existing.contains(date)
                    && (!is_verified_date(*date)
                        || session_profiles::needs_instrument_profile(*date, *date))
            })
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let fetched = tokio::time::timeout(
                calendar_timeout(missing.len()),
                fetch_calendar(&missing),
            )
            .await
            .map_err(|_| api_error(
                StatusCode::GATEWAY_TIMEOUT,
                "The NSE trading calendar took too long to verify. No backtest was started. Retry to reuse the dates already verified, or try a shorter range.",
            ))?
            .map_err(|error| api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("Could not verify the NSE trading calendar for {error}. No backtest was started. Try again shortly."),
            ))?;
            stored.extend(fetched);
            stored.sort_by_key(|row| row.day.session_date);
        }
        let (days, _) = complete_calendar(stock, from, to, stored)?;
        let label = "Verified NSE sessions";
        RangeCoverage {
            calendar_id: declared_calendar_id(label, &days),
            calendar_source: Some(label.into()),
            days,
        }
    };
    if session_profiles::needs_instrument_profile(from, to) {
        let master = match std::env::var_os("NSE_INSTRUMENT_MASTER_PATH") {
            Some(path) => session_profiles::InstrumentMaster::read(std::path::Path::new(&path))?,
            None => {
                session_profiles::InstrumentMaster::from_nse_reports(stock, &calendar.days).await
            }
        };
        if session_profiles::resolve(stock, &mut calendar.days, Some(&master))? {
            let label = session_profiles::provenance(&master);
            calendar.calendar_id = declared_calendar_id(&label, &calendar.days);
            calendar.calendar_source = Some(label);
        }
    }
    let now = Utc::now();
    for session in calendar.days.iter().filter_map(RangeDay::session) {
        validate_history_session(&session, now)?;
    }
    let rows = tokio::time::timeout(
        Timeout::from_secs(45),
        download(provider, stock, from, to, broker),
    )
    .await
    .map_err(|_| invalid(format!("{source}: historical download timed out")))?
    .map_err(|error| download_error(source, error))?;
    let mut by_day = BTreeMap::<_, Vec<_>>::new();
    for row in rows {
        let Some(time) = DateTime::<Utc>::from_timestamp(row.time, 0) else {
            return Err(invalid(format!("{source}: invalid candle time")));
        };
        let date = (time + Duration::minutes(330)).date_naive();
        by_day.entry(date).or_default().push(row);
    }
    let mut candles = Vec::new();
    for session in calendar.days.iter().filter_map(RangeDay::session) {
        if let Some(mut rows) = by_day.remove(&session.date) {
            let windows = session.windows().collect::<Vec<_>>();
            rows.retain(|row| windows.iter().any(|window| window.contains(&row.time)));
            candles.extend(normalize_candles(&rows, &session, DEFAULT_PRICE_SCALE)?);
        }
    }
    let sessions = observations(stock, &calendar.days, candles, allow_gaps).map_err(
        |(status, mut body)| {
            body.error = format!("{source}: {}", body.error);
            (status, body)
        },
    )?;
    // A failed scored range cannot contribute bars to a fallback revision.
    sqlx::query("INSERT INTO venues (code) VALUES ('NSE') ON CONFLICT DO NOTHING")
        .execute(&mut *connection)
        .await
        .map_err(database_error)?;
    sqlx::query(
        "INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
         SELECT id, $1, 'equity', 'INR', $2::text::numeric, $3 FROM venues WHERE code = 'NSE'
         ON CONFLICT DO NOTHING",
    )
    .bind(stock)
    .bind("0.01")
    .bind(1_i64)
    .execute(&mut *connection)
    .await
    .map_err(database_error)?;
    sqlx::query("INSERT INTO data_sources (code) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(source)
        .execute(&mut *connection)
        .await
        .map_err(database_error)?;
    let series: i64 = sqlx::query_scalar(
        "INSERT INTO candle_series (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
         SELECT i.id, d.id, '1m', $3, $4, 0 FROM instruments i JOIN venues v ON v.id = i.venue_id
         CROSS JOIN data_sources d WHERE v.code = 'NSE' AND i.symbol = $1 AND i.asset_class = 'equity' AND i.currency = 'INR' AND d.code = $2
         ON CONFLICT (instrument_id, data_source_id, interval_code, adjustment_policy)
         DO UPDATE SET price_scale = candle_series.price_scale
         WHERE candle_series.price_scale = EXCLUDED.price_scale AND candle_series.quantity_scale = 0
         RETURNING id"
    ).bind(stock).bind(source).bind(adjustment).bind(DEFAULT_PRICE_SCALE).fetch_optional(&mut *connection)
        .await.map_err(database_error)?.ok_or_else(|| invalid("The existing series has incompatible currency or scales"))?;
    let (_, result) = publish_revision(
        connection,
        series,
        SnapshotMetadata {
            symbol: stock.into(),
            currency: "INR".into(),
            source: source.into(),
            adjustment_policy: adjustment.into(),
            price_scale: DEFAULT_PRICE_SCALE,
        },
        sessions,
        Some(calendar),
        None,
        None,
    )
    .await?;
    Ok(result.snapshot.revision.clone())
}

const CALENDAR_BATCH: usize = 6;
type CalendarCache = BTreeMap<NaiveDate, (Instant, IndexedDay)>;

fn calendar_timeout(date_count: usize) -> Timeout {
    // Budget for paced batches as well as network latency.
    Timeout::from_secs(25 + 2 * date_count.div_ceil(CALENDAR_BATCH) as u64)
}

async fn fetch_calendar(dates: &[NaiveDate]) -> anyhow::Result<Vec<IndexedDay>> {
    static CACHE: Mutex<CalendarCache> = Mutex::const_new(BTreeMap::new());
    let mut cache = CACHE.lock().await;
    cache.retain(|_, (verified, _)| verified.elapsed() < Timeout::from_secs(24 * 60 * 60));
    let today = (Utc::now() + Duration::minutes(330)).date_naive();
    verify_calendar(dates, today, &mut cache, fetch_calendar_day).await
}

async fn verify_calendar<F, Lookup>(
    dates: &[NaiveDate],
    today: NaiveDate,
    cache: &mut CalendarCache,
    lookup: F,
) -> anyhow::Result<Vec<IndexedDay>>
where
    F: Fn(NaiveDate) -> Lookup,
    Lookup: Future<Output = anyhow::Result<IndexedDay>> + Send + 'static,
{
    let mut days = Vec::with_capacity(dates.len());
    let mut uncached = Vec::new();
    for &date in dates {
        match cache.get(&date) {
            Some((_, day)) => days.push(day.clone()),
            None => uncached.push(date),
        }
    }
    let mut batches = uncached.chunks(CALENDAR_BATCH).peekable();
    while let Some(batch) = batches.next() {
        let mut jobs = tokio::task::JoinSet::new();
        for &date in batch {
            let result = lookup(date);
            jobs.spawn(async move { result.await.with_context(|| date.to_string()) });
        }
        let mut failed = None;
        while let Some(result) = jobs.join_next().await {
            match result? {
                Ok(day) => {
                    if day.day.session_date < today {
                        cache.insert(day.day.session_date, (Instant::now(), day.clone()));
                    }
                    days.push(day);
                }
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        if batches.peek().is_some() {
            tokio::time::sleep(Timeout::from_secs(1)).await;
        }
    }
    Ok(days)
}

async fn fetch_calendar_day(date: NaiveDate) -> anyhow::Result<IndexedDay> {
    let windows = providers::nse_windows(date).await?;
    let day = if windows.is_empty() {
        RangeDay::closed(date)
    } else {
        let local =
            |time: DateTime<Utc>| (time + Duration::minutes(330)).format("%H:%M").to_string();
        let times = windows
            .into_iter()
            .map(|(start, end)| (local(start), local(end)))
            .collect::<Vec<_>>();
        let session = special_session(
            date,
            times
                .iter()
                .map(|(start, end)| (start.as_str(), end.as_str())),
        )
        .map_err(|(_, error)| anyhow::anyhow!("{}", error.error))?;
        RangeDay::open(&session)
    };
    Ok(IndexedDay {
        day,
        calendar_id: "upstox-nse-market-timings-v2".into(),
    })
}

fn download_error(source: &str, error: anyhow::Error) -> ApiError {
    let message = format!("{source}: {error}");
    match error.downcast_ref::<crate::kite_cli::Error>() {
        // A missing executable or login is a setup problem, not missing coverage.
        Some(crate::kite_cli::Error::Missing | crate::kite_cli::Error::Session) => {
            api_error(StatusCode::SERVICE_UNAVAILABLE, message)
        }
        _ => invalid(message),
    }
}

async fn download(
    provider: History,
    stock: &str,
    from: NaiveDate,
    to: NaiveDate,
    broker: Option<&Zerodha>,
) -> anyhow::Result<Vec<UploadCandle>> {
    let mut rows = Vec::<Vec<Value>>::new();
    match provider {
        History::Zerodha | History::ZerodhaKiteCli | History::Upstox => {
            let mut date = from;
            let token = match provider {
                History::Zerodha => Some(
                    broker
                        .context("Zerodha is not configured")?
                        .history_token(stock)
                        .await?,
                ),
                History::ZerodhaKiteCli => Some(crate::kite_cli::instrument(stock).await?),
                _ => None,
            };
            let key = match provider {
                History::Upstox => Some(providers::upstox_key(stock).await?.replace('|', "%7C")),
                _ => None,
            };
            while date <= to {
                let end = to.min(date + Duration::days(27));
                if let Some(token) = token.filter(|_| provider == History::ZerodhaKiteCli) {
                    rows.extend(
                        crate::kite_cli::history(
                            token,
                            date.and_hms_opt(0, 0, 0).unwrap(),
                            end.and_hms_opt(23, 59, 59).unwrap(),
                        )
                        .await?,
                    );
                } else if let Some(token) = token {
                    rows.extend(
                        broker
                            .context("Zerodha is not configured")?
                            .history(token, "minute", date, end)
                            .await?,
                    );
                } else if let Some(key) = &key {
                    #[derive(Deserialize)]
                    struct Response {
                        candles: Vec<Vec<Value>>,
                    }
                    let result: Response = providers::upstox(
                        &format!("v3/historical-candle/{key}/minutes/1/{end}/{date}"),
                        &[],
                    )
                    .await?;
                    rows.extend(result.candles);
                }
                date = end + Duration::days(1);
            }
        }
        History::Yfinance => {
            let python = std::env::var_os("YFINANCE_PYTHON").unwrap_or_else(|| "python3".into());
            let output = tokio::process::Command::new(python)
                .kill_on_drop(true)
                .env_clear()
                .envs(std::env::vars_os().filter(|(name, _)| {
                    matches!(
                        name.to_str(),
                        Some(
                            "PATH"
                                | "SSL_CERT_FILE"
                                | "SSL_CERT_DIR"
                                | "HTTPS_PROXY"
                                | "HTTP_PROXY"
                                | "NO_PROXY"
                        )
                    )
                }))
                .args([
                    "-c",
                    include_str!("fetch_yahoo_history.py"),
                    stock,
                    &from.to_string(),
                    &to.to_string(),
                    "1m",
                ])
                .output()
                .await
                .context("yfinance runtime unavailable")?;
            ensure!(output.status.success(), "yfinance download failed");
            rows = serde_json::from_slice(&output.stdout).context("Invalid yfinance response")?;
        }
        History::Assigned => unreachable!(),
    }
    rows.into_iter().map(fetch_row).collect()
}

fn fetch_row(row: Vec<Value>) -> anyhow::Result<UploadCandle> {
    let [date, open, high, low, close, volume, ..] = row.as_slice() else {
        anyhow::bail!("Malformed historical candle");
    };
    let time = if let Some(time) = date.as_i64() {
        time
    } else {
        DateTime::parse_from_rfc3339(date.as_str().context("Missing candle time")?)?.timestamp()
    };
    let price = |value: &Value| -> anyhow::Result<Box<RawValue>> {
        let value = value.as_f64().context("Missing candle price")?;
        Ok(RawValue::from_string(format!("{value:.6}"))?)
    };
    Ok(UploadCandle {
        time,
        open: price(open)?,
        high: price(high)?,
        low: price(low)?,
        close: price(close)?,
        volume: volume.as_i64().context("Missing candle volume")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn verifies_a_year_with_pacing_and_reuses_the_results() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let dates: Vec<_> = (1..=365)
            .rev()
            .map(|offset| today - Duration::days(offset))
            .collect();
        let mut cache = CalendarCache::new();
        let start = Instant::now();
        let days = tokio::time::timeout(
            calendar_timeout(dates.len()),
            verify_calendar(&dates, today, &mut cache, |date| async move {
                Ok(IndexedDay {
                    day: RangeDay::open(&Session::regular(date)),
                    calendar_id: "verified fixture".into(),
                })
            }),
        )
        .await
        .expect("a full year fits the verification budget")
        .unwrap();
        assert_eq!(days.len(), 365);
        assert!(start.elapsed() > Timeout::from_secs(25));
        let reused = verify_calendar(&dates, today, &mut cache, |_| async {
            panic!("verified dates should not be fetched again")
        })
        .await
        .unwrap();
        assert_eq!(reused.len(), 365);
    }

    #[tokio::test(start_paused = true)]
    async fn keeps_verified_dates_on_failure_without_caching_an_unverified_date() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let good = today.pred_opt().unwrap();
        let missing = good.pred_opt().unwrap();
        let dates = [missing, good];
        let mut cache = CalendarCache::new();
        let result = verify_calendar(&dates, today, &mut cache, |date| async move {
            anyhow::ensure!(date != missing, "calendar service unavailable");
            Ok(IndexedDay {
                day: RangeDay::open(&Session::regular(date)),
                calendar_id: "verified fixture".into(),
            })
        })
        .await;
        assert_eq!(result.err().unwrap().to_string(), missing.to_string());
        assert!(cache.contains_key(&good));
        assert!(!cache.contains_key(&missing));
    }

    #[test]
    fn history_accepts_a_session_at_close_but_not_one_second_before() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let session = Session::regular(date);
        let close = date.and_hms_opt(10, 0, 0).unwrap().and_utc();

        let (status, body) =
            validate_history_session(&session, close - Duration::seconds(1)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.error.contains("29 Dec 2026"));
        assert!(body.error.contains("15:30 IST"));
        assert!(body.error.contains("Choose an earlier end date"));
        assert!(validate_history_session(&session, close).is_ok());
    }

    #[test]
    fn history_uses_the_declared_special_session_close_not_regular_hours() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 8).unwrap();
        let session = Session {
            date,
            starts_at: date.and_hms_opt(12, 45, 0).unwrap().and_utc(),
            ends_at: date.and_hms_opt(13, 45, 0).unwrap().and_utc(),
            breaks: Vec::new(),
        };

        let regular_close = date.and_hms_opt(10, 0, 0).unwrap().and_utc();
        let (status, body) = validate_history_session(&session, regular_close).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.error.contains("19:15 IST"));
        assert!(validate_history_session(&session, session.ends_at).is_ok());
    }
}
