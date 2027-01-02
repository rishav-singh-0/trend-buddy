use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, bail};
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn};
use axum::response::Redirect;
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, types::Json as DbJson};
use tokio::sync::Mutex;

use crate::auth::{SessionLease, private, random_secret, setting};
use crate::kite_cli;

const ZERODHA: (&str, &str) = ("zerodha", "Zerodha");
const KITE_CLI: (&str, &str) = (kite_cli::ID, kite_cli::LABEL);

pub(crate) struct Zerodha {
    key: String,
    secret: String,
    client: Client,
    api: Url,
    connection: Mutex<Connection>,
}

#[derive(Default)]
struct Connection {
    pending: Option<Pending>,
    token: Option<Token>,
}

struct Pending {
    state: String,
    expires: Instant,
    lease: Option<SessionLease>,
}

#[derive(Deserialize)]
struct Callback {
    state: Option<String>,
    request_token: Option<String>,
}

#[derive(Deserialize)]
struct KiteResponse<T> {
    data: T,
}

#[derive(Deserialize)]
struct KiteError {
    error_type: String,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    user_id: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
struct Holding {
    #[serde(alias = "tradingsymbol")]
    symbol: String,
    exchange: String,
    isin: String,
    quantity: f64,
    #[serde(default, alias = "collateralQuantity")]
    collateral_quantity: f64,
    #[serde(default)]
    mtf: Option<MtfHolding>,
    #[serde(default, alias = "coinFund")]
    coin_fund: bool,
    #[serde(default, alias = "fundName")]
    fund_name: Option<String>,
    #[serde(alias = "t1Quantity")]
    t1_quantity: i64,
    #[serde(alias = "usedQuantity")]
    used_quantity: i64,
    #[serde(alias = "averagePrice")]
    average_price: f64,
    #[serde(alias = "lastPrice")]
    last_price: f64,
}

#[derive(Deserialize, Serialize)]
struct MtfHolding {
    quantity: i64,
    used_quantity: i64,
}

#[derive(Deserialize)]
struct CoinHolding {
    tradingsymbol: String,
    fund: Option<String>,
    quantity: f64,
    #[serde(default)]
    pledged_quantity: f64,
    average_price: f64,
    last_price: f64,
}

fn merge_holdings(mut holdings: Vec<Holding>, funds: Vec<CoinHolding>) -> Vec<Holding> {
    let fund_isins: std::collections::HashSet<_> = funds
        .iter()
        .map(|fund| fund.tradingsymbol.as_str())
        .collect();
    holdings.retain(|holding| !fund_isins.contains(holding.isin.as_str()));
    holdings.extend(funds.into_iter().map(|fund| Holding {
        symbol: fund.tradingsymbol.clone(),
        exchange: "MF".into(),
        isin: fund.tradingsymbol,
        quantity: fund.quantity,
        collateral_quantity: fund.pledged_quantity,
        mtf: None,
        coin_fund: true,
        fund_name: fund.fund,
        t1_quantity: 0,
        used_quantity: 0,
        average_price: fund.average_price,
        last_price: fund.last_price,
    }));
    holdings
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Holdings {
    broker: &'static str,
    currency: &'static str,
    fetched_at: DateTime<Utc>,
    cached: bool,
    funds_unavailable: bool,
    holdings: Vec<Holding>,
    history: Vec<DatedHoldings>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct DatedHoldings {
    date: chrono::NaiveDate,
    fetched_at: DateTime<Utc>,
    holdings: DbJson<Vec<Holding>>,
    #[serde(skip)]
    broker: String,
}

#[derive(Serialize)]
struct Connect {
    url: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    broker: &'static str,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<String>,
}

type Broker = Option<Extension<Arc<Zerodha>>>;
type Lease = Option<Extension<SessionLease>>;

impl Zerodha {
    pub(crate) fn from_env() -> Result<Option<Arc<Self>>> {
        match (setting("ZERODHA_API_KEY")?, setting("ZERODHA_API_SECRET")?) {
            (None, None) => Ok(None),
            (Some(key), Some(secret)) => Ok(Some(Arc::new(Self {
                key,
                secret,
                client: Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(8))
                    .build()?,
                api: Url::parse("https://api.kite.trade/")?,
                connection: Mutex::default(),
            }))),
            _ => bail!("Zerodha requires both ZERODHA_API_KEY and ZERODHA_API_SECRET"),
        }
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, self.api.join(path).expect("valid Kite endpoint"))
            .header("X-Kite-Version", "3")
    }
}

pub(crate) fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/broker/zerodha", get(status).delete(disconnect))
        .route("/broker/zerodha/connect", axum::routing::post(connect))
        .route(
            "/broker/zerodha/callback",
            get(callback).head(|| async { StatusCode::METHOD_NOT_ALLOWED }),
        )
        .route("/broker/zerodha/holdings", get(holdings))
        .route("/broker/zerodha-kite-cli", get(cli_status))
        .route("/broker/zerodha-kite-cli/holdings", get(cli_holdings))
        .route("/broker/zerodha-kite-cli/orders", get(cli_orders))
        .route("/broker/zerodha-kite-cli/trades", get(cli_trades))
        .route(
            "/broker/portfolio/classifications",
            get(crate::instrument_reference::classifications),
        )
        .with_state(pool)
        .layer(from_fn(|request: Request, next: Next| async move {
            private(next.run(request).await)
        }))
}

async fn connect(broker: Broker, lease: Lease) -> Result<Json<Connect>, StatusCode> {
    let Extension(broker) = broker.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let state = random_secret().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let params = format!("state={state}");
    let mut url = Url::parse("https://kite.zerodha.com/connect/login").expect("valid Kite URL");
    url.query_pairs_mut()
        .append_pair("v", "3")
        .append_pair("api_key", &broker.key)
        .append_pair("redirect_params", &params);
    broker.connection.lock().await.pending = Some(Pending {
        state,
        expires: Instant::now() + Duration::from_secs(600),
        lease: lease.map(|Extension(lease)| lease),
    });
    Ok(Json(Connect { url: url.into() }))
}

fn matches_lease(pending: &Pending, lease: &Lease) -> bool {
    match (&pending.lease, lease) {
        (Some(original), Some(Extension(current))) => original.matches(current),
        (None, None) => true,
        _ => false,
    }
}

async fn callback(
    broker: Broker,
    lease: Lease,
    Query(query): Query<Callback>,
) -> Result<Redirect, StatusCode> {
    let Extension(broker) = broker.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut connection = broker.connection.lock().await;
    if !connection.pending.as_ref().is_some_and(|pending| {
        pending.expires > Instant::now()
            && Some(pending.state.as_str()) == query.state.as_deref()
            && matches_lease(pending, &lease)
    }) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let pending = connection.pending.take().expect("matching pending login");
    let request_token = query
        .request_token
        .filter(|token| !token.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let mut digest = Sha256::new();
    digest.update(&broker.key);
    digest.update(&request_token);
    digest.update(&broker.secret);
    let checksum = format!("{:x}", digest.finalize());
    let token: Token = kite_data(
        broker
            .request(reqwest::Method::POST, "session/token")
            .form(&[
                ("api_key", broker.key.as_str()),
                ("request_token", &request_token),
                ("checksum", &checksum),
            ]),
    )
    .await
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !matches_lease(&pending, &lease) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    connection.token = Some(token);
    Ok(Redirect::to("/"))
}

async fn kite_data<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> Result<T, StatusCode> {
    let response = request.send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if response.status().is_success() {
        return response
            .json::<KiteResponse<T>>()
            .await
            .map(|body| body.data)
            .map_err(|_| StatusCode::BAD_GATEWAY);
    }
    if response.status() == StatusCode::UNAUTHORIZED
        || (response.status() == StatusCode::FORBIDDEN
            && response
                .json::<KiteError>()
                .await
                .is_ok_and(|body| body.error_type == "TokenException"))
    {
        return Err(StatusCode::CONFLICT);
    }
    Err(StatusCode::BAD_GATEWAY)
}

async fn read<T: DeserializeOwned>(
    broker: &Zerodha,
    connection: &mut Connection,
    path: &str,
) -> Result<T, StatusCode> {
    let token = connection.token.as_ref().ok_or(StatusCode::CONFLICT)?;
    let result = kite_data(broker.request(reqwest::Method::GET, path).header(
        "Authorization",
        format!("token {}:{}", broker.key, token.access_token),
    ))
    .await;
    if matches!(result, Err(StatusCode::CONFLICT)) {
        connection.token = None;
    }
    result
}

async fn status(broker: Broker) -> Result<Json<Status>, StatusCode> {
    let (status, account_id) = match broker {
        None => ("unconfigured", None),
        Some(Extension(broker)) => {
            let mut connection = broker.connection.lock().await;
            match read::<serde_json::Value>(&broker, &mut connection, "user/profile").await {
                Ok(_) => (
                    "connected",
                    connection.token.as_ref().map(|token| token.user_id.clone()),
                ),
                Err(StatusCode::CONFLICT) => ("disconnected", None),
                Err(error) => return Err(error),
            }
        }
    };
    Ok(Json(Status {
        broker: "Zerodha",
        status,
        account_id,
    }))
}

async fn holdings(
    State(pool): State<PgPool>,
    broker: Broker,
) -> Result<Json<Holdings>, StatusCode> {
    if let Some(Extension(broker)) = broker {
        let mut connection = broker.connection.lock().await;
        if let Some(account) = connection.token.as_ref().map(|token| token.user_id.clone()) {
            let error =
                match read::<Vec<Holding>>(&broker, &mut connection, "portfolio/holdings").await {
                    Ok(holdings) => {
                        let funds = read(&broker, &mut connection, "mf/holdings").await;
                        return finish_holdings(&pool, ZERODHA, &account, holdings, funds).await;
                    }
                    Err(error) => error,
                };
            return saved_holdings(&pool, Some(&account), error).await;
        }
        return saved_holdings(&pool, None, StatusCode::CONFLICT).await;
    }
    saved_holdings(&pool, None, StatusCode::SERVICE_UNAVAILABLE).await
}

#[derive(Deserialize)]
struct Profile {
    user_id: String,
}

async fn cli_status() -> Result<Json<Status>, StatusCode> {
    let (status, account_id) = match kite_cli::get::<Profile>("/user/profile", &[]).await {
        Ok(profile) => ("connected", Some(profile.user_id)),
        Err(kite_cli::Error::Missing) => ("unconfigured", None),
        Err(kite_cli::Error::Session) => ("disconnected", None),
        Err(error) => return Err(cli_status_code(error)),
    };
    Ok(Json(Status {
        broker: kite_cli::LABEL,
        status,
        account_id,
    }))
}

fn cli_status_code(error: kite_cli::Error) -> StatusCode {
    match error {
        kite_cli::Error::Missing => StatusCode::SERVICE_UNAVAILABLE,
        kite_cli::Error::Session => StatusCode::CONFLICT,
        kite_cli::Error::Unavailable => StatusCode::BAD_GATEWAY,
    }
}

async fn cli_holdings(State(pool): State<PgPool>) -> Result<Json<Holdings>, StatusCode> {
    let account: Profile = match kite_cli::get("/user/profile", &[]).await {
        Ok(account) => account,
        Err(error @ kite_cli::Error::Unavailable) => return Err(cli_status_code(error)),
        Err(error) => return saved_holdings(&pool, None, cli_status_code(error)).await,
    };
    match kite_cli::get("/portfolio/holdings", &[]).await {
        Ok(rows) => {
            let funds = kite_cli::get("/mf/holdings", &[])
                .await
                .map_err(cli_status_code);
            finish_holdings(&pool, KITE_CLI, &account.user_id, rows, funds).await
        }
        Err(error) => saved_holdings(&pool, Some(&account.user_id), cli_status_code(error)).await,
    }
}

#[derive(Deserialize, Serialize)]
struct Order {
    order_id: String,
    tradingsymbol: String,
    exchange: String,
    transaction_type: String,
    quantity: u64,
    filled_quantity: u64,
    status: String,
    average_price: f64,
}

#[derive(Deserialize, Serialize)]
struct Trade {
    trade_id: String,
    order_id: String,
    tradingsymbol: String,
    exchange: String,
    transaction_type: String,
    quantity: u64,
    average_price: f64,
}

async fn cli_orders() -> Result<Json<Vec<Order>>, StatusCode> {
    kite_cli::get("/orders", &[])
        .await
        .map(Json)
        .map_err(cli_status_code)
}

async fn cli_trades() -> Result<Json<Vec<Trade>>, StatusCode> {
    kite_cli::get("/trades", &[])
        .await
        .map(Json)
        .map_err(cli_status_code)
}

async fn finish_holdings(
    pool: &PgPool,
    broker: (&'static str, &'static str),
    account: &str,
    holdings: Vec<Holding>,
    funds: Result<Vec<CoinHolding>, StatusCode>,
) -> Result<Json<Holdings>, StatusCode> {
    match funds {
        Ok(funds) => save_holdings(pool, broker, account, merge_holdings(holdings, funds)).await,
        Err(error) => {
            // A partial sync must not replace a previously complete snapshot.
            let mut response = match saved_holdings(pool, Some(account), error).await {
                Ok(saved) => saved,
                Err(status) if status == error => {
                    holdings_response(broker.1, SystemTime::now().into(), false, holdings)
                }
                Err(status) => return Err(status),
            };
            response.funds_unavailable = true;
            Ok(response)
        }
    }
}

async fn save_holdings(
    pool: &PgPool,
    broker: (&'static str, &'static str),
    account: &str,
    holdings: Vec<Holding>,
) -> Result<Json<Holdings>, StatusCode> {
    let fetched_at: DateTime<Utc> = SystemTime::now().into();
    sqlx::query(
        "INSERT INTO broker_portfolio_snapshots (broker, broker_account, fetched_at, holdings)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (broker_account, snapshot_date) DO UPDATE SET
             broker = EXCLUDED.broker, fetched_at = EXCLUDED.fetched_at, holdings = EXCLUDED.holdings
         WHERE broker_portfolio_snapshots.fetched_at <= EXCLUDED.fetched_at",
    )
    .bind(broker.0)
    .bind(account)
    .bind(fetched_at)
    .bind(DbJson(holdings))
    .execute(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut response =
        saved_holdings(pool, Some(account), StatusCode::INTERNAL_SERVER_ERROR).await?;
    response.cached = false;
    Ok(response)
}

async fn saved_holdings(
    pool: &PgPool,
    account: Option<&str>,
    missing: StatusCode,
) -> Result<Json<Holdings>, StatusCode> {
    let mut snapshots = sqlx::query_as::<_, DatedHoldings>(
        "SELECT snapshot_date AS date, fetched_at, holdings, broker
         FROM broker_portfolio_snapshots
         WHERE broker_account = COALESCE($1, (
             SELECT broker_account FROM broker_portfolio_snapshots
             ORDER BY fetched_at DESC, broker_account LIMIT 1
         ))
         ORDER BY snapshot_date DESC",
    )
    .bind(account)
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .into_iter();
    let latest = snapshots.next().ok_or(missing)?;
    let broker = if latest.broker == KITE_CLI.0 {
        KITE_CLI.1
    } else {
        ZERODHA.1
    };
    let mut response = holdings_response(broker, latest.fetched_at, true, latest.holdings.0);
    response.history = snapshots.collect();
    Ok(response)
}

fn holdings_response(
    broker: &'static str,
    fetched_at: DateTime<Utc>,
    cached: bool,
    holdings: Vec<Holding>,
) -> Json<Holdings> {
    Json(Holdings {
        broker,
        currency: "INR",
        fetched_at,
        cached,
        funds_unavailable: false,
        holdings,
        history: Vec::new(),
    })
}

async fn disconnect(broker: Broker) -> Result<StatusCode, StatusCode> {
    let Extension(broker) = broker.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut connection = broker.connection.lock().await;
    connection.pending = None;
    if let Some(token) = connection.token.as_ref() {
        let result = kite_data::<bool>(
            broker
                .request(reqwest::Method::DELETE, "session/token")
                .query(&[
                    ("api_key", broker.key.as_str()),
                    ("access_token", token.access_token.as_str()),
                ]),
        )
        .await;
        if !matches!(result, Ok(true) | Err(StatusCode::CONFLICT)) {
            return Err(StatusCode::BAD_GATEWAY);
        }
        connection.token = None;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Form;
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    use axum::routing::post;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU8, Ordering};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn exchanges_only_matching_state_and_revokes_the_holdings_session() {
        broker_flow(None).await;
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn holds_last_successful_snapshot_when_broker_is_unavailable(pool: PgPool) {
        broker_flow(Some(pool)).await;
    }

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn reads_one_india_day_per_zerodha_account_across_connections(pool: PgPool) {
        sqlx::query(
            "INSERT INTO broker_portfolio_snapshots (broker, broker_account, fetched_at, holdings)
             VALUES ('zerodha', 'merged', '2026-12-01T18:29:59Z', '[]'),
                    ('zerodha-kite-cli', 'merged', '2026-12-01T18:30:00Z', '[]'),
                    ('zerodha', 'other', '2026-12-03T12:00:00Z', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let merged = saved_holdings(&pool, Some("merged"), StatusCode::CONFLICT)
            .await
            .unwrap()
            .0;
        assert_eq!(merged.broker, KITE_CLI.1);
        assert_eq!(merged.history.len(), 1);
        assert_eq!(merged.history[0].date.to_string(), "2026-12-01");
        let disconnected = saved_holdings(&pool, None, StatusCode::CONFLICT)
            .await
            .unwrap()
            .0;
        assert_eq!(disconnected.broker, ZERODHA.1);
        assert!(disconnected.history.is_empty());

        let first = save_holdings(&pool, ZERODHA, "today", vec![])
            .await
            .unwrap()
            .0;
        assert_eq!(first.broker, ZERODHA.1);
        let cli = save_holdings(&pool, KITE_CLI, "today", vec![])
            .await
            .unwrap()
            .0;
        assert_eq!(cli.broker, KITE_CLI.1);
        assert!(cli.history.is_empty());
    }

    async fn broker_flow(pool: Option<PgPool>) {
        let holdings_mode = Arc::new(AtomicU8::new(0));
        let mock_mode = holdings_mode.clone();
        let fund_mode = holdings_mode.clone();
        let kite = Router::new()
            .route(
                "/session/token",
                post(|Form(form): Form<HashMap<String, String>>| async move {
                    assert_eq!(form["api_key"], "key");
                    assert_eq!(form["request_token"], "request");
                    assert_eq!(
                        form["checksum"],
                        format!("{:x}", Sha256::digest(b"keyrequestsecret"))
                    );
                    Json(json!({"data": {"access_token": "session-token", "user_id": "account"}}))
                })
                .delete(
                    |Query(query): Query<HashMap<String, String>>| async move {
                        assert_eq!(query["api_key"], "key");
                        assert_eq!(query["access_token"], "session-token");
                        Json(json!({"data": true}))
                    },
                ),
            )
            .route("/user/profile", get(|| async { Json(json!({"data": {}})) }))
            .route(
                "/mf/holdings",
                get(move || async move {
                    let data = match fund_mode.load(Ordering::SeqCst) {
                        2 => json!([]),
                        3 => return StatusCode::BAD_GATEWAY.into_response(),
                        _ => json!([{
                            "tradingsymbol": "INF000000001", "quantity": 2.125,
                            "pledged_quantity": 0.5, "average_price": 12.0, "last_price": 14.0
                        }]),
                    };
                    Json(json!({"data": data})).into_response()
                }),
            )
            .route(
                "/portfolio/holdings",
                get(move |headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "token key:session-token");
                    assert_eq!(headers["x-kite-version"], "3");
                    match mock_mode.load(Ordering::SeqCst) {
                        1 => return StatusCode::BAD_GATEWAY.into_response(),
                        2 => return Json(json!({"data": []})).into_response(),
                        _ => {}
                    }
                    Json(json!({"data": [{
                        "tradingsymbol": "INFY", "exchange": "NSE", "isin": "INE009A01021",
                        "quantity": 2, "t1_quantity": 1, "used_quantity": 0, "collateral_quantity": 5,
                        "mtf": {"quantity": 4, "used_quantity": 1},
                        "average_price": 1600.5, "last_price": 1650.75
                    }]}))
                    .into_response()
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, kite).await.unwrap() });
        let broker = Arc::new(Zerodha {
            key: "key".into(),
            secret: "secret".into(),
            client: Client::new(),
            api,
            connection: Mutex::default(),
        });

        let login = connect(Some(Extension(broker.clone())), None)
            .await
            .unwrap();
        let url = Url::parse(&login.url).unwrap();
        let (_, redirect_params) = url
            .query_pairs()
            .find(|(key, _)| key == "redirect_params")
            .unwrap();
        let state = redirect_params.strip_prefix("state=").unwrap();
        let finish = |state: &str| {
            callback(
                Some(Extension(broker.clone())),
                None,
                Query(Callback {
                    state: Some(state.to_owned()),
                    request_token: Some("request".into()),
                }),
            )
        };
        assert_eq!(finish("wrong").await.unwrap_err(), StatusCode::BAD_REQUEST);
        let response = finish(state).await.unwrap().into_response();
        assert_eq!(response.headers()["location"], "/");
        assert_eq!(finish(state).await.unwrap_err(), StatusCode::BAD_REQUEST);
        assert_eq!(
            status(Some(Extension(broker.clone())))
                .await
                .unwrap()
                .status,
            "connected"
        );

        let mut connection = broker.connection.lock().await;
        let rows = read(&broker, &mut connection, "portfolio/holdings")
            .await
            .unwrap();
        let funds = read(&broker, &mut connection, "mf/holdings").await.unwrap();
        let rows = merge_holdings(rows, funds);
        drop(connection);
        let body: Value = serde_json::to_value(
            holdings_response(ZERODHA.1, SystemTime::now().into(), false, rows).0,
        )
        .unwrap();
        assert_eq!(body["holdings"][0]["symbol"], "INFY");
        assert_eq!(body["holdings"][0]["t1Quantity"], 1);
        assert_eq!(body["holdings"][0]["collateralQuantity"], 5.0);
        assert_eq!(body["holdings"][0]["mtf"]["quantity"], 4);
        assert_eq!(body["holdings"][1]["quantity"], 2.125);
        assert_eq!(body["holdings"][1]["coinFund"], true);
        assert!(!body.to_string().contains("session-token"));
        if let Some(pool) = &pool {
            let fetch = || holdings(State(pool.clone()), Some(Extension(broker.clone())));
            assert!(matches!(
                holdings(State(pool.clone()), None).await,
                Err(StatusCode::SERVICE_UNAVAILABLE)
            ));
            let live = fetch().await.unwrap().0;
            assert!(!live.cached);
            assert_eq!(live.holdings.len(), 2);
            holdings_mode.store(3, Ordering::SeqCst);
            let partial = fetch().await.unwrap().0;
            assert!(partial.cached);
            assert!(partial.funds_unavailable);
            assert_eq!(partial.holdings.len(), 2);
            holdings_mode.store(1, Ordering::SeqCst);
            let saved = fetch().await.unwrap().0;
            assert!(saved.cached);
            assert_eq!(
                saved.fetched_at.timestamp_micros(),
                live.fetched_at.timestamp_micros()
            );
            assert_eq!(saved.holdings[0].symbol, "INFY");
            assert!(matches!(
                saved_holdings(pool, Some("another-account"), StatusCode::BAD_GATEWAY).await,
                Err(StatusCode::BAD_GATEWAY)
            ));

            holdings_mode.store(2, Ordering::SeqCst);
            assert!(fetch().await.unwrap().0.holdings.is_empty());
            let saved = holdings(State(pool.clone()), None).await.unwrap().0;
            assert!(saved.cached);
            assert!(saved.holdings.is_empty());

            holdings_mode.store(0, Ordering::SeqCst);
            assert!(!fetch().await.unwrap().0.cached);
        }
        assert_eq!(
            disconnect(Some(Extension(broker.clone()))).await.unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            status(Some(Extension(broker.clone())))
                .await
                .unwrap()
                .status,
            "disconnected"
        );
        if let Some(pool) = pool {
            let saved = holdings(State(pool), Some(Extension(broker)))
                .await
                .unwrap()
                .0;
            assert!(saved.cached);
            assert_eq!(saved.holdings[0].symbol, "INFY");
        }
        server.abort();
    }
}

impl Zerodha {
    pub(crate) async fn history_token(&self, symbol: &str) -> anyhow::Result<u32> {
        use anyhow::{Context, ensure};
        let auth = self.history_authorization().await?;
        let response = self
            .request(reqwest::Method::GET, "instruments/NSE")
            .header("Authorization", auth)
            .send()
            .await
            .context("Kite instrument list unavailable")?;
        ensure!(
            response.status().is_success(),
            "Kite instrument list returned HTTP {}",
            response.status()
        );
        let list = response
            .text()
            .await
            .context("Kite instrument list could not be read")?;
        // The token and trading symbol precede the quoted company name. The EQ
        // marker and exchange are fixed fields after it.
        list.lines()
            .find_map(|line| {
                let mut fields = line.splitn(4, ',');
                let token = fields.next()?;
                fields.next()?;
                let trading_symbol = fields.next()?.trim_matches('"');
                let trailing = fields.next()?.trim_end();
                (trading_symbol == symbol && trailing.ends_with(",EQ,NSE,NSE"))
                    .then(|| token.parse().ok())
                    .flatten()
            })
            .with_context(|| format!("{symbol}: no matching NSE equity in Kite"))
    }

    async fn history_authorization(&self) -> anyhow::Result<String> {
        use anyhow::Context;
        let connection = self.connection.lock().await;
        let token = connection
            .token
            .as_ref()
            .context("Connect Zerodha in Settings")?;
        Ok(format!("token {}:{}", self.key, token.access_token))
    }

    pub(crate) async fn history(
        &self,
        instrument: u32,
        interval: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> anyhow::Result<Vec<Vec<serde_json::Value>>> {
        use anyhow::anyhow;
        #[derive(Deserialize)]
        struct Candles {
            candles: Vec<Vec<serde_json::Value>>,
        }
        let result: Candles = kite_data(
            self.request(
                reqwest::Method::GET,
                &format!("instruments/historical/{instrument}/{interval}"),
            )
            .header("Authorization", self.history_authorization().await?)
            .query(&[
                ("from", format!("{from} 00:00:00")),
                ("to", format!("{to} 23:59:59")),
            ]),
        )
        .await
        .map_err(|status| anyhow!("Kite historical data is unavailable ({status})"))?;
        Ok(result.candles)
    }
}
