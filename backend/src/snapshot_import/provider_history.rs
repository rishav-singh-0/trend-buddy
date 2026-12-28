use std::time::Duration as Timeout;

use anyhow::{Context, ensure};
use serde_json::Value;

use super::time_series::{complete_calendar, complete_observations, pin_range};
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
    for provider in [
        Some(settings.historical),
        (settings.yfinance_fallback && settings.historical != History::Yfinance)
            .then_some(History::Yfinance),
    ]
    .into_iter()
    .flatten()
    {
        let result = match provider {
            History::Assigned => pin_range(connection, stock, from, to, None).await,
            _ => pin_download(connection, stock, from, to, provider, broker).await,
        };
        match result {
            Ok(revision) => return Ok(revision),
            Err((StatusCode::UNPROCESSABLE_ENTITY, body)) => errors.push(body.error.clone()),
            Err(error) => return Err(error),
        }
    }
    Err(invalid(format!(
        "{stock} · 1m · {from} to {to}: {}",
        errors.join("; ")
    )))
}

async fn pin_download(
    connection: &mut PgConnection,
    stock: &str,
    from: NaiveDate,
    to: NaiveDate,
    provider: History,
    broker: Option<&Zerodha>,
) -> Result<String, ApiError> {
    let (source, adjustment) = match provider {
        History::Zerodha => ("zerodha-kite", "provider-native"),
        History::ZerodhaKiteCli => (crate::kite_cli::ID, "provider-native"),
        History::Upstox => ("upstox", "provider-native"),
        History::Yfinance => ("yfinance", "yahoo-ohlc-auto-adjust-disabled"),
        History::Assigned => unreachable!(),
    };
    // With an explicit workspace calendar, revalidate against that declaration.
    if std::env::var_os("NSE_CALENDAR_PATH").is_none() {
        match pin_range(connection, stock, from, to, Some((source, adjustment))).await {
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
    let calendar = if let Some(path) = std::env::var_os("NSE_CALENDAR_PATH") {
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
                 WHERE v.code = 'NSE' AND i.asset_class = 'equity' AND d.session_date BETWEEN $1 AND $2
                 GROUP BY d.session_date, d.starts_at, d.ends_at, d.breaks
             ), consistent AS (
                 SELECT session_date FROM distinct_windows GROUP BY session_date HAVING count(*) = 1
             )
             SELECT w.* FROM distinct_windows w JOIN consistent c USING (session_date) ORDER BY session_date"
        ).bind(from).bind(to).fetch_all(&mut *connection).await.map_err(database_error)?;
        let existing = stored
            .iter()
            .map(|row| row.day.session_date)
            .collect::<std::collections::BTreeSet<_>>();
        let missing = from
            .iter_days()
            .take_while(|date| *date <= to)
            .filter(|date| !existing.contains(date) && !is_verified_date(*date))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let fetched = tokio::time::timeout(Timeout::from_secs(25), fetch_calendar(&missing))
                .await
                .map_err(|_| {
                    invalid("NSE calendar verification timed out; supply a calendar for the range")
                })?
                .map_err(|error| invalid(format!("NSE calendar: {error}")))?;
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
    for session in calendar.days.iter().filter_map(RangeDay::session) {
        completed_session(session)?;
    }
    let rows = tokio::time::timeout(
        Timeout::from_secs(45),
        download(provider, stock, from, to, broker),
    )
    .await
    .map_err(|_| invalid(format!("{source}: historical download timed out")))?
    .map_err(|error| invalid(format!("{source}: {error}")))?;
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
    let sessions = complete_observations(stock, &calendar.days, candles)
        .map_err(|(status, body)| api_error(status, format!("{source}: {}", body.error)))?;
    // Persist only a fully validated provider response. A failed primary cannot
    // change the source assignment or contribute bars to a fallback revision.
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

async fn fetch_calendar(
    dates: &[NaiveDate],
) -> anyhow::Result<Vec<super::time_series::IndexedDay>> {
    let mut days = Vec::with_capacity(dates.len());
    let mut jobs = tokio::task::JoinSet::new();
    for block in dates.chunks(6) {
        for &date in block {
            jobs.spawn(async move {
                let windows = providers::nse_windows(date).await?;
                let day = if windows.is_empty() {
                    RangeDay::closed(date)
                } else {
                    let local = |time: DateTime<Utc>| {
                        (time + Duration::minutes(330)).format("%H:%M").to_string()
                    };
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
                anyhow::Ok(super::time_series::IndexedDay {
                    day,
                    calendar_id: "upstox-nse-market-timings-v2".into(),
                })
            });
        }
        while let Some(result) = jobs.join_next().await {
            days.push(result??);
        }
        // Stay below the provider's minute limit across concurrent range launches.
        if days.len() < dates.len() {
            tokio::time::sleep(Timeout::from_secs(1)).await;
        }
    }
    Ok(days)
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
