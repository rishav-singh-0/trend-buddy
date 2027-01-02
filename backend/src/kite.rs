use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
    time::Duration,
};

use chrono::{FixedOffset, NaiveDateTime};
use tokio::{
    sync::{Mutex, watch},
    task::JoinSet,
    time::Instant,
};

use kiteconnect::{
    AccessToken, KiteConnect, Request,
    ticker::{Mode, Tick, TickerBuilder, TickerEvent},
};
use serde::de::DeserializeOwned;

use crate::broker::Zerodha;

// Existing settings, snapshot sources and API clients use this identifier.
pub(crate) const ID: &str = "zerodha-kite-cli";
pub(crate) const LABEL: &str = "Zerodha";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Missing,
    Session,
    HistoryDenied,
    Unavailable,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => {
                "Set ZERODHA_API_KEY and ZERODHA_API_SECRET in the backend environment."
            }
            Self::Session => "Connect Zerodha in Settings.",
            Self::HistoryDenied => "Zerodha denied historical data access (403). Check the Kite app’s market data subscription.",
            Self::Unavailable => "Kite Connect request failed",
        })
    }
}

impl std::error::Error for Error {}

pub(crate) fn ist() -> FixedOffset {
    FixedOffset::east_opt(330 * 60).expect("valid NSE offset")
}

fn fixture_client() -> Result<&'static KiteConnect, Error> {
    static CLIENT: OnceLock<Result<KiteConnect, Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let setting = |name| crate::auth::setting(name).map_err(|_| Error::Unavailable);
            let url = setting("KITE_API_URL")?.ok_or(Error::Missing)?;
            let key = setting("KITE_API_KEY")?.ok_or(Error::Missing)?;
            let token = setting("KITE_ACCESS_TOKEN")?.ok_or(Error::Session)?;
            build_client(key, token, Some(url))
        })
        .as_ref()
        .map_err(|error| *error)
}

pub(crate) async fn session(
    broker: Option<&Zerodha>,
) -> Result<(KiteConnect, Option<watch::Receiver<()>>), Error> {
    match broker {
        Some(broker) => {
            let (client, ended) = broker.kite_session().await?;
            Ok((client, Some(ended)))
        }
        None => Ok((fixture_client()?.clone(), None)),
    }
}

pub(crate) fn build_client(
    key: String,
    token: String,
    url: Option<String>,
) -> Result<KiteConnect, Error> {
    let mut builder = KiteConnect::builder(key)
        .access_token(AccessToken::new(token).map_err(|_| Error::Session)?)
        .timeout(Duration::from_secs(8));
    if let Some(url) = url {
        builder = builder.base_url(url);
    }
    builder.build().map_err(sdk_error)
}

fn sdk_error(error: kiteconnect::Error) -> Error {
    if error.is_session_expired()
        || matches!(error, kiteconnect::Error::Api(ref api) if api.status == 401)
        || matches!(error, kiteconnect::Error::Http { status: 401, .. })
    {
        Error::Session
    } else {
        Error::Unavailable
    }
}

pub(crate) async fn read<T: DeserializeOwned>(
    client: &KiteConnect,
    path: &str,
) -> Result<T, Error> {
    let data = client
        .call(Request::get(path))
        .raw()
        .await
        .map_err(sdk_error)?;
    if data.is_null() {
        return Err(Error::Unavailable);
    }
    serde_json::from_value(data).map_err(|_| Error::Unavailable)
}

pub(crate) async fn instrument(broker: Option<&Zerodha>, symbol: &str) -> anyhow::Result<u32> {
    resolve(&session(broker).await?.0, symbol).await
}

async fn resolve(client: &KiteConnect, symbol: &str) -> anyhow::Result<u32> {
    anyhow::ensure!(crate::providers::symbol_valid(symbol), "Invalid NSE symbol");
    let instruments = client
        .instruments_by_exchange("NSE")
        .await
        .map_err(sdk_error)?;
    let mut exact = instruments.into_iter().filter(|row| {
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
    broker: Option<&Zerodha>,
    token: u32,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<Vec<Vec<serde_json::Value>>, Error> {
    let (client, _) = session(broker).await?;
    static NEXT: Mutex<Option<Instant>> = Mutex::const_new(None);
    {
        let mut next = NEXT.lock().await;
        if let Some(at) = *next {
            tokio::time::sleep_until(at).await;
        }
        *next = Some(Instant::now() + Duration::from_millis(350));
    }
    candles(&client, token, from, to).await
}

async fn candles(
    client: &KiteConnect,
    token: u32,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<Vec<Vec<serde_json::Value>>, Error> {
    #[derive(serde::Deserialize)]
    struct History {
        candles: Vec<(String, f64, f64, f64, f64, f64)>,
    }

    // Match Kite's historical command: token and interval belong only in the path.
    let request = Request::get(format!("/instruments/historical/{token}/minute")).query([
        ("from", from.format("%Y-%m-%d %H:%M:%S").to_string()),
        ("to", to.format("%Y-%m-%d %H:%M:%S").to_string()),
        ("continuous", "0".into()),
        ("oi", "0".into()),
    ]);
    let data = client
        .call(request)
        .raw()
        .await
        .map_err(|error| match error {
            kiteconnect::Error::Api(api)
                if api.status == 403 && api.kind == kiteconnect::error::ErrorKind::Permission =>
            {
                Error::HistoryDenied
            }
            other => sdk_error(other),
        })?;
    let history: History = serde_json::from_value(data).map_err(|_| Error::Unavailable)?;
    history
        .candles
        .into_iter()
        .map(|(date, open, high, low, close, volume)| {
            let time = chrono::DateTime::parse_from_str(&date, "%Y-%m-%dT%H:%M:%S%.f%#z")
                .map_err(|_| Error::Unavailable)?;
            if volume < 0.0 || volume.fract() != 0.0 || volume >= u64::MAX as f64 {
                return Err(Error::Unavailable);
            }
            Ok(vec![
                time.timestamp().into(),
                open.into(),
                high.into(),
                low.into(),
                close.into(),
                (volume as u64).into(),
            ])
        })
        .collect()
}

type Quotes = BTreeMap<u32, (Instant, Tick)>;

pub(crate) struct QuoteStream {
    tokens: BTreeSet<u32>,
    latest: watch::Receiver<Quotes>,
    _task: JoinSet<()>,
}

impl QuoteStream {
    pub(crate) fn new(broker: Option<std::sync::Arc<Zerodha>>, tokens: BTreeSet<u32>) -> Self {
        Self::start(tokens, async move {
            let url = crate::auth::setting("KITE_TICKER_URL").map_err(|_| Error::Unavailable)?;
            let (client, ended) = session(broker.as_deref()).await?;
            Ok((ticker(&client, url.as_deref())?, ended))
        })
    }

    fn start(
        tokens: BTreeSet<u32>,
        setup: impl Future<Output = Result<(TickerBuilder, Option<watch::Receiver<()>>), Error>>
        + Send
        + 'static,
    ) -> Self {
        let (send, latest) = watch::channel(BTreeMap::new());
        let mut task = JoinSet::new();
        task.spawn(stream(tokens.clone(), send, setup));
        Self {
            tokens,
            latest,
            _task: task,
        }
    }

    pub(crate) fn matches(&self, tokens: &BTreeSet<u32>) -> bool {
        self.tokens == *tokens && self.latest.has_changed().is_ok()
    }

    pub(crate) fn quotes(&self) -> BTreeMap<u32, Tick> {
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
                        && quote
                            .exchange_time
                            .is_some_and(|time| i64::from(time) >= oldest)
                        && quote.depth.is_some()
                })
        });
        match tokio::time::timeout(wait, ready).await {
            Ok(Err(_)) => Err(Error::Unavailable),
            _ => Ok(()),
        }
    }
}

fn ticker(client: &KiteConnect, url: Option<&str>) -> Result<TickerBuilder, Error> {
    // The SDK and the existing REST client enable different rustls providers.
    static TLS: OnceLock<()> = OnceLock::new();
    TLS.get_or_init(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
    let ticker = client.ticker();
    match url {
        Some(url) => Ok(ticker.url(url.parse().map_err(|_| Error::Unavailable)?)),
        None => Ok(ticker),
    }
}

async fn stream(
    tokens: BTreeSet<u32>,
    latest: watch::Sender<Quotes>,
    setup: impl Future<Output = Result<(TickerBuilder, Option<watch::Receiver<()>>), Error>>,
) {
    let Ok((builder, mut ended)) = setup.await else {
        return;
    };
    let Ok((ticker, mut events)) = builder.spawn() else {
        return;
    };
    let subscription = tokens.iter().copied().collect::<Vec<_>>();
    if ticker.subscribe(&subscription, Mode::Full).is_err() {
        return;
    }
    let session_ended = async {
        match &mut ended {
            Some(ended) => {
                let _ = ended.changed().await;
            }
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(session_ended);
    while let Some(event) = tokio::select! {
        biased;
        _ = &mut session_ended => None,
        event = events.recv() => event,
    } {
        match event {
            TickerEvent::Ticks(rows) => latest.send_modify(|quotes| {
                let received = Instant::now();
                for tick in rows {
                    if tokens.contains(&tick.instrument_token) {
                        quotes.insert(tick.instrument_token, (received, tick));
                    }
                }
            }),
            TickerEvent::Reconnecting { .. } => latest.send_modify(BTreeMap::clear),
            TickerEvent::Closed(_) => break,
            _ => {}
        }
    }
    latest.send_modify(BTreeMap::clear);
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, extract::Request, http::StatusCode, response::IntoResponse};
    use serde_json::{Value, json};

    async fn fixture(router: Router) -> KiteConnect {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        build_client("fixture".into(), "test-token".into(), Some(url)).unwrap()
    }

    #[tokio::test]
    async fn broker_reads_preserve_payload_and_distinguish_expired_sessions() {
        let client = fixture(Router::new().fallback(|request: Request| async move {
            assert_eq!(request.method(), "GET");
            assert_eq!(
                request.headers()["authorization"],
                "token fixture:test-token"
            );
            assert_eq!(request.headers()["x-kite-version"], "3");
            match request.uri().path() {
                "/user/profile" => {
                    axum::Json(json!({"status":"success", "data":{"user_id":"TEST"}}))
                        .into_response()
                }
                "/portfolio/holdings" | "/mf/holdings" | "/orders" | "/trades" => {
                    axum::Json(json!({"status":"success","data":[]})).into_response()
                }
                "/expired" => (
                    StatusCode::FORBIDDEN,
                    axum::Json(json!({
                        "status":"error", "error_type":"TokenException", "message":"Expired"
                    })),
                )
                    .into_response(),
                _ => StatusCode::BAD_GATEWAY.into_response(),
            }
        }))
        .await;
        assert_eq!(
            read::<Value>(&client, "/user/profile").await.unwrap()["user_id"],
            "TEST"
        );
        for path in ["/portfolio/holdings", "/mf/holdings", "/orders", "/trades"] {
            assert!(read::<Vec<Value>>(&client, path).await.unwrap().is_empty());
        }
        assert_eq!(
            read::<Value>(&client, "/expired").await,
            Err(Error::Session)
        );
        assert_eq!(
            read::<Value>(&client, "/unavailable").await,
            Err(Error::Unavailable)
        );
    }

    #[tokio::test]
    async fn history_permission_denial_is_not_an_expired_login() {
        let client = fixture(Router::new().fallback(|| async {
            (StatusCode::FORBIDDEN, axum::Json(json!({
                "status":"error", "error_type":"PermissionException", "message":"Insufficient permission for that call."
            })))
        })).await;
        let start = "2026-12-04T00:00:00".parse().unwrap();
        assert_eq!(
            candles(&client, 3329, start, start).await,
            Err(Error::HistoryDenied)
        );
    }

    #[tokio::test]
    async fn history_resolves_exact_nse_equity_and_normalizes_minute_candles() {
        let client = fixture(Router::new().fallback(|request: Request| async move {
            match request.uri().path() {
                "/instruments/NSE" => {
                    assert!(!request.headers().contains_key("authorization"));
                    concat!(
                    "instrument_token,exchange_token,tradingsymbol,name,last_price,expiry,strike,tick_size,lot_size,instrument_type,segment,exchange\n",
                    "90,1,INFY,Infosys,0,,0,0.05,1,EQ,BSE,BSE\n",
                    "91,2,INFY,Infosys,0,,0,0.05,1,EQ,NSE,NSE\n",
                    "92,3,INFY,Infosys,0,2026-12-31,0,0.05,1,FUT,NFO-FUT,NFO\n",
                    "93,4,INFYBE,Infosys,0,,0,0.05,1,EQ,NSE,NSE\n",
                    ).into_response()
                }
                "/instruments/historical/91/minute" => {
                    assert_eq!(request.headers()["authorization"], "token fixture:test-token");
                    let uri = reqwest::Url::parse(&format!("http://localhost{}", request.uri())).unwrap();
                    let params = uri.query_pairs().collect::<std::collections::HashMap<_, _>>();
                    assert_eq!(params.len(), 4);
                    assert_eq!(params["continuous"], "0");
                    assert_eq!(params["oi"], "0");
                    assert_eq!(params["from"], "2026-12-24 09:15:00");
                    assert_eq!(params["to"], "2026-12-24 09:15:59");
                    axum::Json(json!({"status":"success","data":{"candles":[
                        ["2026-12-24T09:15:00+0530", 100, 103, 99, 101, 1000]
                    ]}})).into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        })).await;
        assert!(resolve(&client, "MISSING").await.is_err());
        let token = resolve(&client, "INFY").await.unwrap();
        let rows = candles(
            &client,
            token,
            "2026-12-24T09:15:00".parse().unwrap(),
            "2026-12-24T09:15:59".parse().unwrap(),
        )
        .await
        .unwrap();
        let expected = chrono::DateTime::parse_from_rfc3339("2026-12-24T03:45:00Z").unwrap();
        assert_eq!(
            json!(rows),
            json!([[expected.timestamp(), 100.0, 103.0, 99.0, 101.0, 1000]])
        );
    }

    #[tokio::test]
    async fn ticker_subscribes_in_full_mode_and_discards_old_depth_when_disconnected() {
        use axum::extract::ws::{Message, WebSocketUpgrade};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (close, closed) = tokio::sync::oneshot::channel();
        let closed = std::sync::Arc::new(Mutex::new(Some(closed)));
        let router = Router::new().route(
            "/",
            axum::routing::get(move |ws: WebSocketUpgrade| {
                let closed = closed.clone();
                async move {
                    ws.on_upgrade(move |mut socket| async move {
                        let Some(closed) = closed.lock().await.take() else {
                            return;
                        };
                        for command in [
                            json!({"a":"subscribe","v":[408065]}),
                            json!({"a":"mode","v":["full",[408065]]}),
                        ] {
                            let Some(Ok(Message::Text(message))) = socket.recv().await else {
                                panic!("missing subscription command");
                            };
                            assert_eq!(serde_json::from_str::<Value>(&message).unwrap(), command);
                        }
                        let mut frame = vec![0; 188];
                        frame[..4].copy_from_slice(&[0, 1, 0, 184]);
                        frame[4..8].copy_from_slice(&408065u32.to_be_bytes());
                        let timestamp = u32::try_from(chrono::Utc::now().timestamp()).unwrap();
                        frame[64..68].copy_from_slice(&timestamp.to_be_bytes());
                        frame[68..72].copy_from_slice(&150u32.to_be_bytes());
                        frame[72..76].copy_from_slice(&10400u32.to_be_bytes());
                        socket.send(Message::Binary(frame.into())).await.unwrap();
                        closed.await.unwrap();
                        socket.send(Message::Close(None)).await.unwrap();
                    })
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = build_client("fixture".into(), "test-token".into(), None).unwrap();
        let tokens = BTreeSet::from([408065]);
        let mut stream = QuoteStream::start(tokens.clone(), async move {
            Ok((ticker(&client, Some(&url))?, None))
        });
        stream
            .wait_for_quotes(Duration::from_secs(2))
            .await
            .unwrap();
        let quotes = stream.quotes();
        let depth = quotes[&408065].depth.as_ref().unwrap();
        assert_eq!(depth.buy[0].price, 104.0);
        assert_eq!(depth.buy[0].quantity, 150);
        assert!(stream.matches(&tokens));
        close.send(()).unwrap();
        tokio::time::timeout(
            Duration::from_secs(2),
            stream.latest.wait_for(BTreeMap::is_empty),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(stream.quotes().is_empty());
    }
}
