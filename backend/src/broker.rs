mod portfolio;
mod session_store;

#[cfg(test)]
use std::time::SystemTime;
use std::time::{Duration, Instant};
use std::{path::PathBuf, sync::Arc};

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
use sqlx::PgPool;
use tokio::sync::Mutex;

use crate::auth::{SessionLease, private, random_secret, setting};
use crate::kite;
use portfolio::{finish_holdings, saved_holdings};
#[cfg(test)]
use portfolio::{holdings_response, save_holdings};

const ZERODHA: (&str, &str) = ("zerodha", "Zerodha");
const KITE: (&str, &str) = (kite::ID, kite::LABEL);

pub(crate) struct Zerodha {
    key: String,
    secret: String,
    client: Client,
    api: Url,
    session_file: PathBuf,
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

#[derive(Deserialize, Serialize)]
struct Token {
    access_token: String,
    user_id: String,
    #[serde(skip)]
    sdk: Option<(kiteconnect::KiteConnect, tokio::sync::watch::Sender<()>)>,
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
    account_id: Option<String>,
    saved_dates: Vec<chrono::NaiveDate>,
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
                session_file: session_store::path()?,
                connection: Mutex::default(),
            }))),
            _ => bail!("Zerodha requires both ZERODHA_API_KEY and ZERODHA_API_SECRET"),
        }
    }

    pub(crate) async fn restore_session(&self) {
        let mut connection = self.connection.lock().await;
        let restored = session_store::load(&self.session_file, &self.key).await;
        let mut token = match restored {
            Ok(Some(token)) => token,
            Ok(None) => return,
            Err(_) => {
                eprintln!("Could not read the saved Zerodha session");
                return;
            }
        };
        match self.check_session(&token).await {
            Ok(()) => match self.attach_sdk(&mut token) {
                Ok(()) => connection.token = Some(token),
                Err(_) => eprintln!("Could not initialize the saved Zerodha session"),
            },
            Err(StatusCode::CONFLICT) => self.clear_expired_session().await,
            Err(_) => eprintln!("Could not verify the saved Zerodha session; it was retained"),
        }
    }

    async fn check_session(&self, token: &Token) -> Result<(), StatusCode> {
        let profile: Profile = kite_data(self.authenticated_get(token, "user/profile")).await?;
        if profile.user_id != token.user_id {
            return Err(StatusCode::CONFLICT);
        }
        Ok(())
    }

    fn attach_sdk(&self, token: &mut Token) -> Result<(), StatusCode> {
        let client = kite::build_client(
            self.key.clone(),
            token.access_token.clone(),
            Some(self.api.to_string()),
        )
        .map_err(kite_status_code)?;
        token.sdk = Some((client, tokio::sync::watch::Sender::new(())));
        Ok(())
    }

    async fn clear_expired_session(&self) {
        if session_store::clear(&self.session_file).await.is_err() {
            eprintln!("Could not remove the expired Zerodha session");
        }
    }

    fn authenticated_get(&self, token: &Token, path: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, path).header(
            "Authorization",
            format!("token {}:{}", self.key, token.access_token),
        )
    }

    pub(crate) async fn kite_session(
        &self,
    ) -> Result<(kiteconnect::KiteConnect, tokio::sync::watch::Receiver<()>), kite::Error> {
        let connection = self.connection.lock().await;
        let (client, ended) = connection
            .token
            .as_ref()
            .and_then(|token| token.sdk.as_ref())
            .ok_or(kite::Error::Session)?;
        Ok((client.clone(), ended.subscribe()))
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
        .route("/broker/zerodha/orders", get(kite_orders))
        .route("/broker/zerodha/trades", get(kite_trades))
        // Keep the existing read routes for clients using the old provider ID.
        .route("/broker/zerodha-kite-cli", get(kite_status))
        .route("/broker/zerodha-kite-cli/holdings", get(kite_holdings))
        .route("/broker/zerodha-kite-cli/orders", get(kite_orders))
        .route("/broker/zerodha-kite-cli/trades", get(kite_trades))
        .route(
            "/broker/portfolio/snapshots/{date}",
            get(portfolio::snapshot),
        )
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
    let mut token: Token = kite_data(broker.request(reqwest::Method::POST, "session/token").form(
        &[
            ("api_key", broker.key.as_str()),
            ("request_token", &request_token),
            ("checksum", &checksum),
        ],
    ))
    .await
    .map_err(|_| StatusCode::BAD_GATEWAY)?;
    if !matches_lease(&pending, &lease) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    broker.attach_sdk(&mut token)?;
    session_store::save(&broker.session_file, &broker.key, &token)
        .await
        .map_err(|_| {
            eprintln!("Could not save the Zerodha session");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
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
    let result = kite_data(broker.authenticated_get(token, path)).await;
    if matches!(result, Err(StatusCode::CONFLICT)) {
        connection.token = None;
        broker.clear_expired_session().await;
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

async fn kite_status(broker: Broker) -> Result<Json<Status>, StatusCode> {
    let (status, account_id) = match kite_profile(broker).await {
        Ok(profile) => ("connected", Some(profile.user_id)),
        Err(kite::Error::Missing) => ("unconfigured", None),
        Err(kite::Error::Session) => ("disconnected", None),
        Err(error) => return Err(kite_status_code(error)),
    };
    Ok(Json(Status {
        broker: kite::LABEL,
        status,
        account_id,
    }))
}

async fn kite_profile(broker: Broker) -> Result<Profile, kite::Error> {
    let (client, _) = kite::session(broker.as_deref().map(Arc::as_ref)).await?;
    kite::read(&client, "/user/profile").await
}

fn kite_status_code(error: kite::Error) -> StatusCode {
    match error {
        kite::Error::Missing => StatusCode::SERVICE_UNAVAILABLE,
        kite::Error::Session => StatusCode::CONFLICT,
        kite::Error::HistoryDenied => StatusCode::FORBIDDEN,
        kite::Error::Unavailable => StatusCode::BAD_GATEWAY,
    }
}

async fn kite_holdings(
    State(pool): State<PgPool>,
    broker: Broker,
) -> Result<Json<Holdings>, StatusCode> {
    let (client, _) = match kite::session(broker.as_deref().map(Arc::as_ref)).await {
        Ok(session) => session,
        Err(error @ kite::Error::Unavailable) => return Err(kite_status_code(error)),
        Err(error) => return saved_holdings(&pool, None, kite_status_code(error)).await,
    };
    let account: Profile = match kite::read(&client, "/user/profile").await {
        Ok(account) => account,
        Err(error @ kite::Error::Unavailable) => return Err(kite_status_code(error)),
        Err(error) => return saved_holdings(&pool, None, kite_status_code(error)).await,
    };
    match kite::read(&client, "/portfolio/holdings").await {
        Ok(rows) => {
            let funds = kite::read(&client, "/mf/holdings")
                .await
                .map_err(kite_status_code);
            finish_holdings(&pool, KITE, &account.user_id, rows, funds).await
        }
        Err(error) => saved_holdings(&pool, Some(&account.user_id), kite_status_code(error)).await,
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

async fn kite_orders(broker: Broker) -> Result<Json<Vec<Order>>, StatusCode> {
    let (client, _) = kite::session(broker.as_deref().map(Arc::as_ref))
        .await
        .map_err(kite_status_code)?;
    kite::read(&client, "/orders")
        .await
        .map(Json)
        .map_err(kite_status_code)
}

async fn kite_trades(broker: Broker) -> Result<Json<Vec<Trade>>, StatusCode> {
    let (client, _) = kite::session(broker.as_deref().map(Arc::as_ref))
        .await
        .map_err(kite_status_code)?;
    kite::read(&client, "/trades")
        .await
        .map(Json)
        .map_err(kite_status_code)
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
    session_store::clear(&broker.session_file)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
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
                    ('zerodha', 'other', '2026-12-01T12:00:00Z', '[]'),
                    ('zerodha', 'other', '2026-12-03T12:00:00Z', '[]')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let merged = saved_holdings(&pool, Some("merged"), StatusCode::CONFLICT)
            .await
            .unwrap()
            .0;
        assert_eq!(merged.broker, KITE.1);
        assert_eq!(merged.saved_dates.len(), 1);
        let date = merged.saved_dates[0];
        assert_eq!(date.to_string(), "2026-12-01");
        assert_eq!(merged.account_id.as_deref(), Some("merged"));
        let historical = portfolio::read_snapshot(&pool, "merged", date)
            .await
            .unwrap();
        assert_eq!(
            historical.fetched_at.to_rfc3339(),
            "2026-12-01T18:29:59+00:00"
        );
        assert!(matches!(
            portfolio::read_snapshot(
                &pool,
                "other",
                chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()
            )
            .await,
            Err(StatusCode::NOT_FOUND)
        ));
        let disconnected = saved_holdings(&pool, None, StatusCode::CONFLICT)
            .await
            .unwrap()
            .0;
        assert_eq!(disconnected.broker, ZERODHA.1);
        assert_eq!(disconnected.account_id.as_deref(), Some("other"));
        assert_eq!(disconnected.saved_dates, [date]);

        let first = save_holdings(&pool, ZERODHA, "today", vec![])
            .await
            .unwrap()
            .0;
        assert_eq!(first.broker, ZERODHA.1);
        let cli = save_holdings(&pool, KITE, "today", vec![]).await.unwrap().0;
        assert_eq!(cli.broker, KITE.1);
        assert!(cli.saved_dates.is_empty());
    }

    async fn broker_flow(pool: Option<PgPool>) {
        let profile_mode = Arc::new(AtomicU8::new(0));
        let doctor_mode = profile_mode.clone();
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
            .route("/user/profile", get(move |headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "token key:session-token");
                    match doctor_mode.load(Ordering::SeqCst) {
                        1 => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                        2 => (StatusCode::FORBIDDEN, Json(json!({"status":"error", "error_type":"TokenException"}))).into_response(),
                        _ => Json(json!({"status":"success", "data": {"user_id":"account"}})).into_response(),
                    }
                }))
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
            session_file: std::env::temp_dir().join(format!(
                "trend-buddy-zerodha-test-{}.json",
                random_secret().unwrap()
            )),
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

        let sdk_status = kite_status(Some(Extension(broker.clone())))
            .await
            .unwrap()
            .0;
        assert_eq!(sdk_status.account_id.as_deref(), Some("account"));
        let restarted = Arc::new(Zerodha {
            key: broker.key.clone(),
            secret: broker.secret.clone(),
            client: broker.client.clone(),
            api: broker.api.clone(),
            session_file: broker.session_file.clone(),
            connection: Mutex::default(),
        });
        profile_mode.store(1, Ordering::SeqCst);
        restarted.restore_session().await;
        assert!(matches!(
            restarted.kite_session().await,
            Err(kite::Error::Session)
        ));
        assert!(broker.session_file.is_file());
        profile_mode.store(0, Ordering::SeqCst);
        restarted.restore_session().await;
        assert_eq!(
            kite_status(Some(Extension(restarted.clone())))
                .await
                .unwrap()
                .0
                .status,
            "connected"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&broker.session_file)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let (_, mut session_ended) = broker.kite_session().await.unwrap();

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
        assert!(session_ended.changed().await.is_err());
        assert_eq!(
            kite_status(Some(Extension(broker.clone())))
                .await
                .unwrap()
                .0
                .status,
            "disconnected"
        );
        assert!(!broker.session_file.exists());

        // Seed the previously saved session to simulate a restart after expiry.
        let mut restarted_connection = restarted.connection.lock().await;
        let token = restarted_connection.token.take().unwrap();
        session_store::save(&broker.session_file, &broker.key, &token)
            .await
            .unwrap();
        drop(restarted_connection);
        profile_mode.store(2, Ordering::SeqCst);
        restarted.restore_session().await;
        assert!(matches!(
            restarted.kite_session().await,
            Err(kite::Error::Session)
        ));
        assert!(!broker.session_file.exists());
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
