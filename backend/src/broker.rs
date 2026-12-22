use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, bail};
use axum::extract::{Query, Request};
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn};
use axum::response::Redirect;
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::auth::{SessionLease, private, random_secret, setting};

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
    token: Option<String>,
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
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
struct Holding {
    #[serde(rename(deserialize = "tradingsymbol"))]
    symbol: String,
    exchange: String,
    isin: String,
    quantity: i64,
    t1_quantity: i64,
    used_quantity: i64,
    average_price: f64,
    last_price: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Holdings {
    broker: &'static str,
    currency: &'static str,
    fetched_at: DateTime<Utc>,
    holdings: Vec<Holding>,
}

#[derive(Serialize)]
struct Connect {
    url: String,
}

#[derive(Serialize)]
struct Status {
    broker: &'static str,
    status: &'static str,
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

pub(crate) fn routes() -> Router {
    Router::new()
        .route("/broker/zerodha", get(status).delete(disconnect))
        .route("/broker/zerodha/connect", axum::routing::post(connect))
        .route(
            "/broker/zerodha/callback",
            get(callback).head(|| async { StatusCode::METHOD_NOT_ALLOWED }),
        )
        .route("/broker/zerodha/holdings", get(holdings))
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
    connection.token = Some(token.access_token);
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

async fn read<T: DeserializeOwned>(broker: &Zerodha, path: &str) -> Result<T, StatusCode> {
    let mut connection = broker.connection.lock().await;
    let token = connection.token.as_deref().ok_or(StatusCode::CONFLICT)?;
    let result = kite_data(
        broker
            .request(reqwest::Method::GET, path)
            .header("Authorization", format!("token {}:{token}", broker.key)),
    )
    .await;
    if matches!(result, Err(StatusCode::CONFLICT)) {
        connection.token = None;
    }
    result
}

async fn status(broker: Broker) -> Result<Json<Status>, StatusCode> {
    let status = match broker {
        None => "unconfigured",
        Some(Extension(broker)) => match read::<serde_json::Value>(&broker, "user/profile").await {
            Ok(_) => "connected",
            Err(StatusCode::CONFLICT) => "disconnected",
            Err(error) => return Err(error),
        },
    };
    Ok(Json(Status {
        broker: "Zerodha",
        status,
    }))
}

async fn holdings(broker: Broker) -> Result<Json<Holdings>, StatusCode> {
    let Extension(broker) = broker.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let holdings = read(&broker, "portfolio/holdings").await?;
    Ok(Json(Holdings {
        broker: "Zerodha",
        currency: "INR",
        fetched_at: SystemTime::now().into(),
        holdings,
    }))
}

async fn disconnect(broker: Broker) -> Result<StatusCode, StatusCode> {
    let Extension(broker) = broker.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut connection = broker.connection.lock().await;
    connection.pending = None;
    if let Some(token) = connection.token.as_deref() {
        let result = kite_data::<bool>(
            broker
                .request(reqwest::Method::DELETE, "session/token")
                .query(&[("api_key", broker.key.as_str()), ("access_token", token)]),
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
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn exchanges_only_matching_state_and_revokes_the_holdings_session() {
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
                    Json(json!({"data": {"access_token": "session-token"}}))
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
                "/portfolio/holdings",
                get(|headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "token key:session-token");
                    assert_eq!(headers["x-kite-version"], "3");
                    Json(json!({"data": [{
                        "tradingsymbol": "INFY", "exchange": "NSE", "isin": "INE009A01021",
                        "quantity": 2, "t1_quantity": 1, "used_quantity": 0,
                        "average_price": 1600.5, "last_price": 1650.75
                    }]}))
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

        let body: Value =
            serde_json::to_value(holdings(Some(Extension(broker.clone()))).await.unwrap().0)
                .unwrap();
        assert_eq!(body["holdings"][0]["symbol"], "INFY");
        assert_eq!(body["holdings"][0]["t1Quantity"], 1);
        assert!(!body.to_string().contains("session-token"));
        assert_eq!(
            disconnect(Some(Extension(broker.clone()))).await.unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            status(Some(Extension(broker))).await.unwrap().status,
            "disconnected"
        );
        server.abort();
    }
}
