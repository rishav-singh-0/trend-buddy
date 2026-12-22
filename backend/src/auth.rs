use std::collections::HashMap;
use std::env;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

const CALLBACK_PATH: &str = "/auth/github/callback";
const LOGIN_TTL: Duration = Duration::from_secs(10 * 60);
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_PENDING_LOGINS: usize = 1024;

#[derive(Clone)]
pub(crate) enum Auth {
    Local,
    Github(Arc<Github>),
}

pub(crate) struct Github {
    client: Client,
    client_id: String,
    client_secret: String,
    allowed_user_id: u64,
    public_origin: String,
    secure_cookies: bool,
    authorize_url: Url,
    token_url: Url,
    user_url: Url,
    logins: Mutex<HashMap<String, PendingLogin>>,
    sessions: Mutex<HashMap<String, Session>>,
}

struct PendingLogin {
    verifier: Option<String>,
    expires_at: Instant,
}

struct Session {
    user: User,
    expires_at: Instant,
    active: watch::Sender<()>,
    login_state: String,
}

#[derive(Clone)]
pub(crate) struct SessionLease {
    expires_at: Instant,
    active: watch::Receiver<()>,
}

impl SessionLease {
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.active.same_channel(&other.active)
            && self.expires_at > Instant::now()
            && self.active.has_changed().is_ok()
    }

    pub(crate) async fn invalidated(mut self) {
        tokio::select! {
            _ = tokio::time::sleep_until(self.expires_at.into()) => {}
            // Removing the session drops its only sender and wakes every open stream.
            _ = self.active.changed() => {}
        }
    }
}

#[derive(Clone, Serialize)]
struct User {
    login: String,
}

#[derive(Serialize)]
struct SessionInfo {
    mode: &'static str,
    user: Option<User>,
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<String>,
}

#[derive(Deserialize)]
struct GitHubToken {
    access_token: String,
}

#[derive(Deserialize)]
struct GitHubUser {
    id: u64,
    login: String,
}

impl Auth {
    pub(crate) fn from_env() -> Result<Self> {
        let client_id = setting("GITHUB_CLIENT_ID")?;
        let client_secret = setting("GITHUB_CLIENT_SECRET")?;
        let allowed_user_id = setting("GITHUB_ALLOWED_USER_ID")?;
        let public_origin = setting("APP_PUBLIC_ORIGIN")?;

        match (client_id, client_secret, allowed_user_id, public_origin) {
            (None, None, None, None) => Ok(Self::Local),
            (Some(client_id), Some(client_secret), Some(allowed_user_id), Some(public_origin)) => {
                Ok(Self::Github(Arc::new(Github::new(
                    client_id,
                    client_secret,
                    &allowed_user_id,
                    &public_origin,
                )?)))
            }
            _ => bail!(
                "GitHub sign-in requires GITHUB_CLIENT_ID, GITHUB_CLIENT_SECRET, GITHUB_ALLOWED_USER_ID, and APP_PUBLIC_ORIGIN"
            ),
        }
    }

    pub(crate) fn routes(&self) -> Router {
        let routes = Router::new()
            .route("/auth/session", get(get_session))
            .route("/auth/github", get(login))
            .route(CALLBACK_PATH, get(callback))
            .route("/auth/logout", post(logout))
            .with_state(self.clone());

        match self {
            Self::Local => routes.layer(axum::middleware::from_fn_with_state(
                Self::Local,
                require_session,
            )),
            Self::Github(_) => routes,
        }
    }
}

impl Github {
    fn new(
        client_id: String,
        client_secret: String,
        allowed_user_id: &str,
        public_origin: &str,
    ) -> Result<Self> {
        ensure!(
            !client_id.trim().is_empty() && !client_secret.trim().is_empty(),
            "GitHub client ID and secret must be nonempty"
        );
        ensure!(
            allowed_user_id.bytes().all(|byte| byte.is_ascii_digit()),
            "GITHUB_ALLOWED_USER_ID must be a positive numeric account ID"
        );
        let allowed_user_id: u64 = allowed_user_id
            .parse()
            .context("GITHUB_ALLOWED_USER_ID must be a positive numeric account ID")?;
        ensure!(
            allowed_user_id > 0,
            "GITHUB_ALLOWED_USER_ID must be a positive numeric account ID"
        );
        let origin =
            Url::parse(public_origin).context("APP_PUBLIC_ORIGIN must be a valid origin")?;
        let canonical_origin = origin.origin().ascii_serialization();
        ensure!(
            public_origin == canonical_origin
                || public_origin.strip_suffix('/') == Some(&canonical_origin),
            "APP_PUBLIC_ORIGIN must contain only a scheme, host, and optional port"
        );
        let secure_cookies = match origin.scheme() {
            "https" => true,
            "http" if is_loopback(&origin) => false,
            _ => bail!("APP_PUBLIC_ORIGIN must use HTTPS or HTTP loopback"),
        };

        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .user_agent("trend-buddy")
                .build()
                .context("Could not initialize the GitHub OAuth client")?,
            client_id,
            client_secret,
            allowed_user_id,
            public_origin: canonical_origin,
            secure_cookies,
            authorize_url: Url::parse("https://github.com/login/oauth/authorize")?,
            token_url: Url::parse("https://github.com/login/oauth/access_token")?,
            user_url: Url::parse("https://api.github.com/user")?,
            logins: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
        })
    }

    fn redirect_uri(&self) -> String {
        format!("{}{CALLBACK_PATH}", self.public_origin)
    }

    fn login_cookie_name(&self) -> &'static str {
        if self.secure_cookies {
            "__Host-trend_buddy_oauth"
        } else {
            "trend_buddy_oauth"
        }
    }

    fn session_cookie_name(&self) -> &'static str {
        if self.secure_cookies {
            "__Host-trend_buddy_session"
        } else {
            "trend_buddy_session"
        }
    }

    fn set_cookie(&self, response: &mut Response, name: &str, value: &str, ttl: Duration) {
        let secure = if self.secure_cookies { "; Secure" } else { "" };
        let cookie = format!(
            "{name}={value}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
            ttl.as_secs()
        );
        response.headers_mut().append(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).expect("cookie uses static attributes and base64url"),
        );
    }

    fn with_session<T>(&self, headers: &HeaderMap, read: impl FnOnce(&Session) -> T) -> Option<T> {
        let session_id = cookie(headers, self.session_cookie_name())?;
        let now = Instant::now();
        self.sessions
            .lock()
            .expect("session lock")
            .get(session_id)
            .filter(|session| session.expires_at > now)
            .map(read)
    }

    fn is_same_origin(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::ORIGIN)
            .is_some_and(|origin| origin.as_bytes() == self.public_origin.as_bytes())
    }

    async fn fetch_user(&self, code: &str, verifier: &str) -> Result<GitHubUser> {
        let token: GitHubToken = self
            .client
            .post(self.token_url.clone())
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("redirect_uri", self.redirect_uri().as_str()),
                ("code", code),
                ("code_verifier", verifier),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        Ok(self
            .client
            .get(self.user_url.clone())
            .header(header::ACCEPT, "application/vnd.github+json")
            .bearer_auth(token.access_token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}

pub(crate) fn setting(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => bail!("{name} must be valid Unicode"),
    }
}

fn is_loopback(origin: &Url) -> bool {
    origin.host_str().is_some_and(is_loopback_host)
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn is_safe_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn permits_local_request(request: &Request) -> bool {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = match hosts.next() {
        Some(host) => match host
            .to_str()
            .ok()
            .and_then(|host| host.parse::<Authority>().ok())
        {
            Some(host) if hosts.next().is_none() => Some(host),
            _ => return false,
        },
        None => None,
    };
    let uri_authority = request.uri().authority();
    let Some(authority) = uri_authority.or(host.as_ref()) else {
        return false;
    };
    if !is_loopback_host(authority.host())
        || authority.as_str().contains('@')
        || host.as_ref().is_some_and(|host| host != authority)
    {
        return false;
    }

    let mut origins = request.headers().get_all(header::ORIGIN).iter();
    if is_safe_method(request.method()) {
        return true;
    }
    let Some(origin) = origins.next() else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    let default_port = match url.scheme() {
        "http" => 80,
        "https" => 443,
        _ => return false,
    };
    origins.next().is_none()
        && origin == url.origin().ascii_serialization()
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(authority.host()))
        && url.port_or_known_default() == Some(authority.port_u16().unwrap_or(default_port))
}

pub(crate) fn random_secret() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("Could not generate a random secret"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
}

pub(crate) fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

async fn get_session(State(auth): State<Auth>, headers: HeaderMap) -> Response {
    let session = match auth {
        Auth::Local => SessionInfo {
            mode: "local",
            user: None,
        },
        Auth::Github(github) => SessionInfo {
            mode: "github",
            user: github.with_session(&headers, |session| session.user.clone()),
        },
    };
    private(Json(session).into_response())
}

pub(crate) async fn require_session(
    State(auth): State<Auth>,
    mut request: Request,
    next: Next,
) -> Response {
    let Auth::Github(github) = auth else {
        return if permits_local_request(&request) {
            next.run(request).await
        } else {
            private(StatusCode::FORBIDDEN.into_response())
        };
    };
    let Some(lease) = github.with_session(request.headers(), |session| SessionLease {
        expires_at: session.expires_at,
        active: session.active.subscribe(),
    }) else {
        return private(StatusCode::UNAUTHORIZED.into_response());
    };
    if !is_safe_method(request.method()) && !github.is_same_origin(request.headers()) {
        return private(StatusCode::FORBIDDEN.into_response());
    }

    request.extensions_mut().insert(lease);
    private(next.run(request).await)
}

async fn login(State(auth): State<Auth>, headers: HeaderMap) -> Response {
    let Auth::Github(github) = auth else {
        return private(StatusCode::NOT_FOUND.into_response());
    };
    let (Ok(state), Ok(verifier)) = (random_secret(), random_secret()) else {
        return private(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let mut target = github.authorize_url.clone();
    target.query_pairs_mut().extend_pairs([
        ("client_id", github.client_id.as_str()),
        ("redirect_uri", github.redirect_uri().as_str()),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]);

    let now = Instant::now();
    let mut logins = github.logins.lock().expect("pending login lock");
    logins.retain(|_, pending| pending.expires_at > now);
    if let Some(previous) = cookie(&headers, github.login_cookie_name()) {
        logins.remove(previous);
    }
    if logins.len() >= MAX_PENDING_LOGINS {
        return private(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    logins.insert(
        state.clone(),
        PendingLogin {
            verifier: Some(verifier),
            expires_at: now + LOGIN_TTL,
        },
    );

    let mut response = Redirect::to(target.as_str()).into_response();
    github.set_cookie(&mut response, github.login_cookie_name(), &state, LOGIN_TTL);
    private(response)
}

async fn callback(
    State(auth): State<Auth>,
    headers: HeaderMap,
    query: Result<Query<Callback>, QueryRejection>,
) -> Response {
    let Auth::Github(github) = auth else {
        return private(StatusCode::NOT_FOUND.into_response());
    };
    let Ok(Query(Callback { state, code })) = query else {
        return private(Redirect::to("/?auth_error=github").into_response());
    };
    if cookie(&headers, github.login_cookie_name()) != Some(&state) {
        return private(Redirect::to("/?auth_error=github").into_response());
    }

    let mut response = match finish_login(&github, &headers, &state, code).await {
        Ok(session_id) => {
            let mut response = Redirect::to("/").into_response();
            github.set_cookie(
                &mut response,
                github.session_cookie_name(),
                &session_id,
                SESSION_TTL,
            );
            response
        }
        Err(LoginError::Denied) => Redirect::to("/?auth_error=denied").into_response(),
        Err(LoginError::Failed) => Redirect::to("/?auth_error=github").into_response(),
    };
    github.set_cookie(
        &mut response,
        github.login_cookie_name(),
        "",
        Duration::ZERO,
    );
    private(response)
}

enum LoginError {
    Denied,
    Failed,
}

async fn finish_login(
    github: &Github,
    headers: &HeaderMap,
    state: &str,
    code: Option<String>,
) -> Result<String, LoginError> {
    let verifier = github
        .logins
        .lock()
        .expect("pending login lock")
        .get_mut(state)
        .filter(|pending| pending.expires_at > Instant::now())
        .and_then(|pending| pending.verifier.take())
        .ok_or(LoginError::Failed)?;
    let user = match code.filter(|code| !code.is_empty()) {
        Some(code) => github.fetch_user(&code, &verifier).await.ok(),
        None => None,
    };

    let mut logins = github.logins.lock().expect("pending login lock");
    let now = Instant::now();
    logins
        .remove(state)
        .filter(|pending| pending.expires_at > now)
        .ok_or(LoginError::Failed)?;
    let user = user.ok_or(LoginError::Failed)?;
    if user.id != github.allowed_user_id {
        return Err(LoginError::Denied);
    }

    let session_id = random_secret().map_err(|_| LoginError::Failed)?;
    let mut sessions = github.sessions.lock().expect("session lock");
    sessions.retain(|_, session| session.expires_at > now);
    if let Some(previous) = cookie(headers, github.session_cookie_name()) {
        sessions.remove(previous);
    }
    sessions.insert(
        session_id.clone(),
        Session {
            user: User { login: user.login },
            expires_at: now + SESSION_TTL,
            active: watch::channel(()).0,
            login_state: state.to_owned(),
        },
    );
    Ok(session_id)
}

async fn logout(State(auth): State<Auth>, headers: HeaderMap) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Auth::Github(github) = auth {
        if !github.is_same_origin(&headers) {
            return private(StatusCode::FORBIDDEN.into_response());
        }
        let mut logins = github.logins.lock().expect("pending login lock");
        let mut sessions = github.sessions.lock().expect("session lock");
        if let Some(session_id) = cookie(&headers, github.session_cookie_name()) {
            sessions.remove(session_id);
        }
        if let Some(state) = cookie(&headers, github.login_cookie_name()) {
            logins.remove(state);
            // A callback that just completed can still be sending its session cookie.
            sessions.retain(|_, session| session.login_state != state);
        }
        github.set_cookie(
            &mut response,
            github.session_cookie_name(),
            "",
            Duration::ZERO,
        );
        github.set_cookie(
            &mut response,
            github.login_cookie_name(),
            "",
            Duration::ZERO,
        );
    }
    private(response)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Form;
    use axum::body::{Body, to_bytes};
    use axum::extract::Extension;
    use axum::http::Request;
    use axum::middleware;
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;
    use tower::ServiceExt;

    use super::*;

    const ORIGIN: &str = "https://workspace.example.com";

    fn test_app(github: &Arc<Github>) -> Router {
        let auth = Auth::Github(github.clone());
        let market_data = Router::new()
            .route(
                "/api/market-data",
                get(|| async { StatusCode::OK }).post(|| async { StatusCode::CREATED }),
            )
            .route(
                "/api/lease",
                get(|Extension(lease): Extension<SessionLease>| async {
                    let mut response = StatusCode::OK.into_response();
                    response.extensions_mut().insert(lease);
                    response
                }),
            )
            .layer(middleware::from_fn_with_state(
                auth.clone(),
                require_session,
            ));
        auth.routes().merge(market_data)
    }

    async fn request(
        app: &Router,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        origin: Option<&str>,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        app.clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn find_set_cookie<'a>(response: &'a Response, name: &str) -> &'a str {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap())
            .find(|cookie| {
                cookie.starts_with(name) && cookie.as_bytes().get(name.len()) == Some(&b'=')
            })
            .unwrap()
    }

    async fn start(app: &Router, github: &Github) -> (String, String, String) {
        let response = request(app, Method::GET, "/auth/github", None, None).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let cookie = find_set_cookie(&response, github.login_cookie_name());
        assert!(cookie.ends_with("; HttpOnly; SameSite=Lax; Secure"));
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let target = Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        assert_eq!(target.host_str(), Some("github.com"));
        assert_eq!(target.path(), "/login/oauth/authorize");
        let query: HashMap<_, _> = target.query_pairs().into_owned().collect();
        assert_eq!(query["client_id"], "test-id");
        assert_eq!(query["redirect_uri"], format!("{ORIGIN}{CALLBACK_PATH}"));
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["state"].len(), 43);
        assert_eq!(cookie.split_once('=').unwrap().1, query["state"]);
        (
            cookie,
            query["state"].clone(),
            query["code_challenge"].clone(),
        )
    }

    async fn mock_github(
        token_gate: Option<(Arc<Notify>, Arc<Notify>)>,
    ) -> (Github, Arc<AtomicUsize>, Arc<Mutex<String>>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let challenge = Arc::new(Mutex::new(String::new()));
        let token_calls = calls.clone();
        let expected_challenge = challenge.clone();
        let provider = Router::new()
            .route(
                "/token",
                post(
                    move |headers: HeaderMap, Form(form): Form<HashMap<String, String>>| {
                        let token_calls = token_calls.clone();
                        let expected_challenge = expected_challenge.clone();
                        let token_gate = token_gate.clone();
                        async move {
                            token_calls.fetch_add(1, Ordering::SeqCst);
                            assert_eq!(headers[header::ACCEPT], "application/json");
                            assert_eq!(form["client_id"], "test-id");
                            assert_eq!(form["client_secret"], "test-secret");
                            assert_eq!(form["redirect_uri"], format!("{ORIGIN}{CALLBACK_PATH}"));
                            let challenge =
                                URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
                            assert_eq!(*expected_challenge.lock().unwrap(), challenge);
                            if let Some((started, continue_exchange)) = token_gate {
                                started.notify_one();
                                continue_exchange.notified().await;
                            }
                            Json(json!({ "access_token": form["code"] }))
                        }
                    },
                ),
            )
            .route(
                "/user",
                get(|headers: HeaderMap| async move {
                    let id = match headers[header::AUTHORIZATION].to_str().unwrap() {
                        "Bearer allowed" => 17,
                        "Bearer denied" => 18,
                        _ => panic!("Unexpected authorization header"),
                    };
                    Json(json!({ "id": id, "login": "workspace-owner" }))
                }),
            );
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut github = Github::new("test-id".into(), "test-secret".into(), "17", ORIGIN).unwrap();
        github.token_url = Url::parse(&format!("http://{address}/token")).unwrap();
        github.user_url = Url::parse(&format!("http://{address}/user")).unwrap();
        tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        (github, calls, challenge)
    }

    #[tokio::test]
    async fn allowed_github_account_can_use_private_api_until_logout() {
        let (github, calls, challenge) = mock_github(None).await;
        let github = Arc::new(github);
        let app = test_app(&github);

        let response = request(&app, Method::GET, "/api/market-data", None, None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        let (login_cookie, state, advertised_challenge) = start(&app, &github).await;
        *challenge.lock().unwrap() = advertised_challenge;
        let callback_path = format!("{CALLBACK_PATH}?code=allowed&state={state}");
        let response = request(&app, Method::GET, &callback_path, None, None).await;
        assert_eq!(response.headers()[header::LOCATION], "/?auth_error=github");
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let response = request(&app, Method::GET, &callback_path, Some(&login_cookie), None).await;
        assert_eq!(response.headers()[header::LOCATION], "/");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(find_set_cookie(&response, github.login_cookie_name()).contains("Max-Age=0"));
        let session_cookie = find_set_cookie(&response, github.session_cookie_name());
        assert!(session_cookie.ends_with("; HttpOnly; SameSite=Lax; Secure"));
        let session_cookie = Some(session_cookie.split(';').next().unwrap());

        let response = request(&app, Method::GET, &callback_path, Some(&login_cookie), None).await;
        assert_eq!(response.headers()[header::LOCATION], "/?auth_error=github");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let session = request(&app, Method::GET, "/auth/session", session_cookie, None).await;
        let body = to_bytes(session.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({ "mode": "github", "user": { "login": "workspace-owner" } })
        );

        let response = request(&app, Method::GET, "/api/market-data", session_cookie, None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");

        let response = request(&app, Method::POST, "/api/market-data", session_cookie, None).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = request(
            &app,
            Method::POST,
            "/api/market-data",
            session_cookie,
            Some(ORIGIN),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CREATED);

        let response = request(
            &app,
            Method::POST,
            "/auth/logout",
            session_cookie,
            Some("https://other.example.com"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let mut lease_response =
            request(&app, Method::GET, "/api/lease", session_cookie, None).await;
        let lease = lease_response
            .extensions_mut()
            .remove::<SessionLease>()
            .unwrap();

        let response = request(
            &app,
            Method::POST,
            "/auth/logout",
            session_cookie,
            Some(ORIGIN),
        )
        .await;
        tokio::time::timeout(Duration::from_millis(100), lease.invalidated())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(find_set_cookie(&response, github.session_cookie_name()).contains("Max-Age=0"));
        let response = request(&app, Method::GET, "/api/market-data", session_cookie, None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn unexpected_account_and_expired_state_cannot_create_sessions() {
        let (github, calls, challenge) = mock_github(None).await;
        let github = Arc::new(github);
        let app = test_app(&github);

        let (login_cookie, state, advertised_challenge) = start(&app, &github).await;
        *challenge.lock().unwrap() = advertised_challenge;
        let path = format!("{CALLBACK_PATH}?code=denied&state={state}");
        let response = request(&app, Method::GET, &path, Some(&login_cookie), None).await;
        assert_eq!(response.headers()[header::LOCATION], "/?auth_error=denied");
        assert_eq!(
            response
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .count(),
            1
        );
        assert!(github.sessions.lock().unwrap().is_empty());

        let (login_cookie, state, _) = start(&app, &github).await;
        github
            .logins
            .lock()
            .unwrap()
            .get_mut(&state)
            .unwrap()
            .expires_at = Instant::now();
        let path = format!("{CALLBACK_PATH}?code=allowed&state={state}");
        let response = request(&app, Method::GET, &path, Some(&login_cookie), None).await;
        assert_eq!(response.headers()[header::LOCATION], "/?auth_error=github");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn logout_cancels_a_callback_waiting_for_github() {
        let started = Arc::new(Notify::new());
        let continue_exchange = Arc::new(Notify::new());
        let (github, _, challenge) =
            mock_github(Some((started.clone(), continue_exchange.clone()))).await;
        let github = Arc::new(github);
        let app = test_app(&github);

        let (login_cookie, state, advertised_challenge) = start(&app, &github).await;
        *challenge.lock().unwrap() = advertised_challenge;
        let callback = tokio::spawn({
            let app = app.clone();
            let login_cookie = login_cookie.clone();
            async move {
                let path = format!("{CALLBACK_PATH}?code=allowed&state={state}");
                request(&app, Method::GET, &path, Some(&login_cookie), None).await
            }
        });

        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        let response = request(
            &app,
            Method::POST,
            "/auth/logout",
            Some(&login_cookie),
            Some(ORIGIN),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        continue_exchange.notify_one();
        let response = callback.await.unwrap();
        assert_eq!(response.headers()[header::LOCATION], "/?auth_error=github");
        assert!(github.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn session_lease_has_a_deadline_even_while_the_session_exists() {
        let (_active, receiver) = watch::channel(());
        let lease = SessionLease {
            expires_at: Instant::now() + Duration::from_millis(5),
            active: receiver,
        };
        tokio::time::timeout(Duration::from_millis(100), lease.invalidated())
            .await
            .unwrap();
    }

    #[test]
    fn local_api_checks_authority_and_optional_browser_origin() {
        let allowed = |authority, origin, method: Method| {
            let request = Request::builder().method(method).uri("/");
            let request = match authority {
                Some(value) => request.header(header::HOST, value),
                None => request,
            };
            let request = match origin {
                Some(value) => request.header(header::ORIGIN, value),
                None => request,
            };
            permits_local_request(&request.body(Body::empty()).unwrap())
        };
        assert!(allowed(Some("localhost:8080"), None, Method::GET));
        assert!(allowed(
            Some("[::1]:8080"),
            Some("http://[::1]:8080"),
            Method::POST
        ));
        assert!(allowed(Some("127.0.0.1:8080"), None, Method::POST));
        assert!(!allowed(None, None, Method::GET));
        assert!(!allowed(Some("attacker.example"), None, Method::GET));
        assert!(!allowed(
            Some("attacker.example@localhost"),
            None,
            Method::GET
        ));
        assert!(!allowed(
            Some("localhost:8080"),
            Some("http://attacker.example"),
            Method::POST
        ));
        assert!(!allowed(
            Some("localhost:8080"),
            Some("http://localhost:9000"),
            Method::POST
        ));

        let request = Request::get("http://127.0.0.1:8080/")
            .body(Body::empty())
            .unwrap();
        assert!(permits_local_request(&request));
    }

    #[test]
    fn validates_public_origin_and_numeric_owner() {
        let config =
            |owner: &str, origin: &str| Github::new("id".into(), "secret".into(), owner, origin);
        assert!(config("17", ORIGIN).unwrap().secure_cookies);
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            assert!(
                !config("17", &format!("http://{host}:8080"))
                    .unwrap()
                    .secure_cookies
            );
        }
        assert!(config("17", "http://workspace.example.com").is_err());
        assert!(config("17", "https://workspace.example.com/?query").is_err());
        for invalid in ["", "0", "+17", "17,18", "workspace-owner"] {
            assert!(config(invalid, ORIGIN).is_err());
        }
    }
}
