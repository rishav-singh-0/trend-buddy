use std::{collections::BTreeMap, io, process::Stdio, time::Duration};

use chrono::{DateTime, FixedOffset, NaiveDateTime, Utc};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{process::Command, sync::Mutex, time::Instant};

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
            Self::Missing => "kite is not installed on the backend host",
            Self::Session => "Run kite auth login on the backend host",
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

fn quote_time<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    Ok(Option::<String>::deserialize(input)?.and_then(|value| {
        NaiveDateTime::parse_from_str(&value, "%Y-%m-%d %H:%M:%S")
            .ok()?
            .and_local_timezone(ist())
            .single()
            .map(|time| time.to_utc())
    }))
}

#[derive(Deserialize)]
pub(crate) struct Quote<D> {
    pub instrument_token: u32,
    #[serde(default, deserialize_with = "quote_time")]
    pub timestamp: Option<DateTime<Utc>>,
    pub depth: Option<D>,
}

pub(crate) async fn quotes<D: DeserializeOwned>(
    symbols: &[&str],
) -> Result<BTreeMap<String, Quote<D>>, Error> {
    let query = symbols
        .iter()
        .map(|symbol| ("i", *symbol))
        .collect::<Vec<_>>();
    get("/quote", &query).await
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
    fn quote_timestamp_is_exchange_local_not_utc_or_receive_time() {
        let quote: Quote<Value> = serde_json::from_str(
            r#"{"instrument_token":408065,"timestamp":"2026-12-28 09:15:02","depth":null}"#,
        )
        .unwrap();
        assert_eq!(
            quote.timestamp.unwrap().to_rfc3339(),
            "2026-12-28T03:45:02+00:00"
        );
        let quote: Quote<Value> =
            serde_json::from_str(r#"{"instrument_token":408065,"timestamp":null}"#).unwrap();
        assert!(quote.timestamp.is_none());
    }
}
