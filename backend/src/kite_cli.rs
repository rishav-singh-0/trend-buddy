use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    process::Stdio,
    time::Duration,
};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::{Mutex, watch},
    task::JoinSet,
    time::{Instant, timeout},
};

pub(crate) const ID: &str = "zerodha-kite-cli";
pub(crate) const LABEL: &str = "Zerodha Kite CLI";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Missing,
    Session,
    Unavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "The Trend Buddy backend cannot find kite on its PATH. If it runs in Docker, rebuild the app image; a host installation is separate.",
            Self::Session => "Sign in to Kite CLI where Trend Buddy runs. For Docker Compose, run docker compose exec app kite auth login.",
            Self::Unavailable => "Kite CLI request failed",
        })
    }
}

impl std::error::Error for Error {}

async fn run<T: DeserializeOwned>(args: &[&str]) -> Result<T, Error> {
    let output = tokio::time::timeout(
        Duration::from_secs(8),
        Command::new("kite")
            .arg("--json")
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| Error::Unavailable)?
    .map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Error::Missing,
        _ => Error::Unavailable,
    })?;
    if !output.status.success() {
        // Never return process diagnostics or arguments to the browser or logs.
        return Err(
            if [&output.stdout, &output.stderr].iter().any(|bytes| {
                let message = String::from_utf8_lossy(bytes);
                message.contains("TokenException")
                    || message.contains("kite auth login")
                    || message.contains("Incorrect `api_key` or `access_token`")
            }) {
                Error::Session
            } else {
                Error::Unavailable
            },
        );
    }
    serde_json::from_slice(&output.stdout).map_err(|_| Error::Unavailable)
}

pub(crate) async fn get<T: DeserializeOwned>(
    path: &str,
    query: &[(&str, &str)],
) -> Result<T, Error> {
    let params = query
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>();
    let mut args = vec!["request", "get", path];
    for param in &params {
        args.extend(["--query", param]);
    }
    run::<RawResponse<T>>(&args).await?.into_data()
}

#[derive(Deserialize)]
struct RawResponse<T> {
    http_status: u16,
    response: RawBody<T>,
}

#[derive(Deserialize)]
struct RawBody<T> {
    status: String,
    data: Option<T>,
    error_type: Option<String>,
}

impl<T> RawResponse<T> {
    fn into_data(self) -> Result<T, Error> {
        if self.http_status == 401 || self.response.error_type.as_deref() == Some("TokenException")
        {
            return Err(Error::Session);
        }
        if !(200..300).contains(&self.http_status) || self.response.status != "success" {
            return Err(Error::Unavailable);
        }
        self.response.data.ok_or(Error::Unavailable)
    }
}

pub(crate) async fn instrument(symbol: &str) -> anyhow::Result<u32> {
    #[derive(Deserialize)]
    struct Matches {
        matches: Vec<Instrument>,
    }
    #[derive(Deserialize)]
    struct Instrument {
        instrument_token: u32,
        tradingsymbol: String,
        exchange: String,
        segment: String,
        instrument_type: String,
    }
    anyhow::ensure!(crate::providers::symbol_valid(symbol), "Invalid NSE symbol");
    let matches: Matches = run(&["market", "resolve", &format!("NSE:{symbol}")]).await?;
    let mut exact = matches.matches.into_iter().filter(|row| {
        row.tradingsymbol == symbol
            && row.exchange == "NSE"
            && row.segment == "NSE"
            && row.instrument_type == "EQ"
    });
    let instrument = exact
        .next()
        .ok_or_else(|| anyhow::anyhow!("{symbol}: no matching NSE equity in Kite"))?;
    anyhow::ensure!(
        exact.next().is_none(),
        "{symbol}: ambiguous Kite instrument"
    );
    Ok(instrument.instrument_token)
}

pub(crate) async fn history(
    token: u32,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<Vec<Vec<Value>>, Error> {
    #[derive(Deserialize)]
    struct Candles {
        candles: Vec<Vec<Value>>,
    }
    static NEXT: Mutex<Option<Instant>> = Mutex::const_new(None);
    {
        let mut next = NEXT.lock().await;
        if let Some(at) = *next {
            tokio::time::sleep_until(at).await;
        }
        *next = Some(Instant::now() + Duration::from_millis(350));
    }
    let response: Candles = get(
        &format!("/instruments/historical/{token}/minute"),
        &[("from", &from.to_string()), ("to", &to.to_string())],
    )
    .await?;
    normalize_candles(response.candles)
}

fn normalize_candles(mut rows: Vec<Vec<Value>>) -> Result<Vec<Vec<Value>>, Error> {
    for row in &mut rows {
        let field = row.first_mut().ok_or(Error::Unavailable)?;
        let timestamp = field.as_str().ok_or(Error::Unavailable)?;
        let time = DateTime::parse_from_rfc3339(timestamp)
            .or_else(|_| DateTime::parse_from_str(timestamp, "%Y-%m-%dT%H:%M:%S%z"))
            .map_err(|_| Error::Unavailable)?;
        *field = Value::from(time.timestamp());
    }
    Ok(rows)
}

pub(crate) fn ist() -> FixedOffset {
    FixedOffset::east_opt(330 * 60).expect("valid NSE offset")
}

#[derive(Clone, Deserialize)]
pub(crate) struct Quote<D> {
    pub instrument_token: u32,
    pub exchange_time: Option<i64>,
    pub depth: Option<D>,
}

type Quotes<D> = BTreeMap<u32, (Instant, Quote<D>)>;

pub(crate) struct QuoteStream<D> {
    tokens: BTreeSet<u32>,
    latest: watch::Receiver<Quotes<D>>,
    _task: JoinSet<()>,
}

impl<D: Clone + DeserializeOwned + Send + Sync + 'static> QuoteStream<D> {
    pub(crate) fn new(tokens: BTreeSet<u32>) -> Self {
        let (send, latest) = watch::channel(BTreeMap::new());
        let mut task = JoinSet::new();
        task.spawn(stream(tokens.clone(), send));
        Self {
            tokens,
            latest,
            _task: task,
        }
    }

    pub(crate) fn matches(&self, tokens: &BTreeSet<u32>) -> bool {
        self.tokens == *tokens && self.latest.has_changed().is_ok()
    }

    pub(crate) fn quotes(&self) -> BTreeMap<u32, Quote<D>> {
        self.latest
            .borrow()
            .iter()
            .filter(|(_, (received, _))| received.elapsed() <= Duration::from_secs(5))
            .map(|(&token, (_, quote))| (token, quote.clone()))
            .collect()
    }

    pub(crate) async fn wait_for_quotes(&mut self, wait: Duration) -> Result<(), Error> {
        let oldest = chrono::Utc::now().timestamp() - 5;
        let ready = self.latest.wait_for(|quotes| {
            quotes.len() == self.tokens.len()
                && quotes.values().all(|(received, quote)| {
                    received.elapsed() <= Duration::from_secs(5)
                        && quote.exchange_time.is_some_and(|time| time >= oldest)
                        && quote.depth.is_some()
                })
        });
        match timeout(wait, ready).await {
            Ok(Err(_)) => Err(Error::Unavailable),
            _ => Ok(()),
        }
    }
}

async fn stream<D: DeserializeOwned>(tokens: BTreeSet<u32>, latest: watch::Sender<Quotes<D>>) {
    let subscribed = tokens
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let Ok(mut child) = Command::new("kite")
        .args([
            "--json",
            "stream",
            "ticks",
            "--mode",
            "full",
            "--limit",
            "0",
            "--timeout-seconds",
            "0",
            "--tokens",
            &subscribed,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return;
    };
    let mut lines = BufReader::new(child.stdout.take().expect("piped Kite stdout")).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(quote) = serde_json::from_str::<Quote<D>>(&line) else {
            continue;
        };
        if tokens.contains(&quote.instrument_token) {
            latest.send_modify(|quotes| {
                quotes.insert(quote.instrument_token, (Instant::now(), quote));
            });
        }
    }
    latest.send_modify(BTreeMap::clear);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_request_uses_cli_envelope_and_handles_broker_errors() {
        let ok: RawResponse<Vec<Value>> = serde_json::from_value(serde_json::json!({
            "http_status": 200, "content_type": "application/json",
            "response": {"status": "success", "data": []}
        }))
        .unwrap();
        assert!(ok.into_data().unwrap().is_empty());
        let rejected: RawResponse<Value> = serde_json::from_value(serde_json::json!({
            "http_status": 403,
            "response": {"status": "error", "error_type": "TokenException"}
        }))
        .unwrap();
        assert_eq!(rejected.into_data(), Err(Error::Session));
    }

    #[test]
    fn historical_candles_normalize_kites_compact_offset() {
        let rows = vec![vec![
            Value::from("2026-12-24T09:15:00+0530"),
            Value::from(100),
        ]];
        let rows = normalize_candles(rows).unwrap();
        let expected = DateTime::parse_from_rfc3339("2026-12-24T03:45:00Z").unwrap();
        assert_eq!(rows[0][0], expected.timestamp());
        assert_eq!(rows[0][1], 100);
    }

    #[test]
    fn full_stream_uses_exchange_epoch_and_depth() {
        let quote: Quote<Value> = serde_json::from_str(
            r#"{"instrument_token":408065,"exchange_time":1798454387,"last_trade_time":0,"depth":{"buy":[{"quantity":100,"price":104.0}],"sell":[{"quantity":100,"price":105.0}]}}"#,
        )
        .unwrap();
        assert_eq!(quote.instrument_token, 408065);
        assert_eq!(quote.exchange_time, Some(1798454387));
        assert_eq!(quote.depth.unwrap()["buy"][0]["quantity"], 100);
    }
}
