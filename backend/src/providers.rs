use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, types::Json as DbJson};

use crate::snapshot_import::{ApiError, database_error};

#[derive(Clone, Copy, Default, Deserialize, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum History {
    #[default]
    Assigned,
    #[serde(alias = "zerodhaKiteCli")]
    Zerodha,
    #[serde(skip)]
    LegacyZerodhaHistory,
    Upstox,
    Yfinance,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Live {
    #[default]
    None,
    Upstox,
    #[serde(alias = "zerodhaKiteCli")]
    Zerodha,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Broker {
    None,
    #[default]
    #[serde(alias = "zerodhaKiteCli")]
    Zerodha,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Settings {
    pub(crate) live: Live,
    pub(crate) historical: History,
    pub(crate) yfinance_fallback: bool,
    broker: Broker,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            live: Live::None,
            historical: History::Assigned,
            yfinance_fallback: true,
            broker: Broker::Zerodha,
        }
    }
}

pub(crate) async fn settings(connection: &mut PgConnection) -> Result<Settings, ApiError> {
    Ok(sqlx::query_scalar::<_, DbJson<Settings>>(
        "SELECT settings FROM workspace_provider_settings",
    )
    .fetch_optional(connection)
    .await
    .map_err(database_error)?
    .map_or_else(Settings::default, |row| row.0))
}

pub(crate) async fn read(State(pool): State<PgPool>) -> Result<Json<Settings>, ApiError> {
    Ok(Json(
        settings(&mut *pool.acquire().await.map_err(database_error)?).await?,
    ))
}

pub(crate) async fn save(
    State(pool): State<PgPool>,
    Json(input): Json<Settings>,
) -> Result<Json<Settings>, ApiError> {
    sqlx::query("INSERT INTO workspace_provider_settings (settings) VALUES ($1) ON CONFLICT (singleton) DO UPDATE SET settings = EXCLUDED.settings")
        .bind(DbJson(input)).execute(&pool).await.map_err(database_error)?;
    Ok(Json(input))
}

pub(crate) fn symbol_valid(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol.len() <= 32
        && symbol.bytes().all(|byte| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'&')
        })
}

pub(crate) async fn upstox<T: serde::de::DeserializeOwned>(
    path: &str,
    query: &[(&str, &str)],
) -> anyhow::Result<T> {
    use anyhow::Context;
    let token = crate::auth::setting("UPSTOX_ACCESS_TOKEN")?
        .context("Upstox access token is not configured")?;
    upstox_request(
        &format!("https://api.upstox.com/{path}"),
        query,
        Some(&token),
    )
    .await
}

async fn upstox_request<T: serde::de::DeserializeOwned>(
    url: &str,
    query: &[(&str, &str)],
    token: Option<&str>,
) -> anyhow::Result<T> {
    use anyhow::{Context, ensure};
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Trend-Buddy/1.0")
            .timeout(std::time::Duration::from_secs(8))
            .build()
            .expect("Upstox client")
    });
    #[derive(Deserialize)]
    struct Response<T> {
        status: String,
        data: T,
    }
    let request = client
        .get(url)
        .header("Accept", "application/json")
        .query(query);
    let request = match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    };
    let response = request
        .send()
        .await
        .context("Upstox connection unavailable")?;
    ensure!(
        response.status().is_success(),
        "Upstox returned HTTP {}",
        response.status()
    );
    let response: Response<T> = response.json().await.context("Invalid Upstox response")?;
    ensure!(
        response.status == "success",
        "Upstox request did not succeed"
    );
    Ok(response.data)
}

pub(crate) async fn upstox_key(symbol: &str) -> anyhow::Result<String> {
    use anyhow::{Context, ensure};
    #[derive(Deserialize)]
    struct Instrument {
        instrument_key: String,
        trading_symbol: String,
        segment: String,
    }
    ensure!(symbol_valid(symbol), "Invalid NSE symbol");
    let matches: Vec<Instrument> = upstox(
        "v2/instruments/search",
        &[
            ("query", symbol),
            ("exchanges", "NSE"),
            ("segments", "EQ"),
            ("records", "50"),
        ],
    )
    .await?;
    let mut exact = matches.into_iter().filter(|item| {
        item.trading_symbol == symbol
            && item.segment == "NSE_EQ"
            && item
                .instrument_key
                .strip_prefix("NSE_EQ|")
                .is_some_and(|key| key.len() == 12 && symbol_valid(key))
    });
    let key = exact
        .next()
        .with_context(|| format!("{symbol}: no matching NSE equity in Upstox"))?;
    ensure!(exact.next().is_none(), "{symbol}: ambiguous Upstox symbol");
    Ok(key.instrument_key)
}

pub(crate) async fn nse_windows(
    date: chrono::NaiveDate,
) -> anyhow::Result<Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>> {
    use anyhow::{Context, ensure};
    use chrono::{DateTime, TimeDelta, Utc};
    let day = |time: DateTime<Utc>| (time + TimeDelta::minutes(330)).date_naive();
    #[derive(Deserialize)]
    struct Timing {
        exchange: String,
        start_time: i64,
        end_time: i64,
    }
    // The public schedule can be supplied by a local service without redirecting authenticated calls.
    let origin = match std::env::var("NSE_SCHEDULE_LOCAL_PORT") {
        Ok(port) => format!(
            "http://127.0.0.1:{}",
            port.parse::<u16>().context("Invalid NSE schedule port")?
        ),
        Err(std::env::VarError::NotPresent) => "https://api.upstox.com".into(),
        Err(error) => return Err(error.into()),
    };
    let timings: Vec<Timing> =
        upstox_request(&format!("{origin}/v2/market/timings/{date}"), &[], None).await?;
    let mut windows = Vec::new();
    for row in timings.into_iter().filter(|row| row.exchange == "NSE") {
        let start =
            DateTime::from_timestamp_millis(row.start_time).context("Bad NSE opening timestamp")?;
        let end =
            DateTime::from_timestamp_millis(row.end_time).context("Bad NSE closing timestamp")?;
        ensure!(
            day(start) == date && day(end) == date && start < end,
            "Invalid NSE session window"
        );
        windows.push((start, end));
    }
    windows.sort_unstable();
    Ok(windows)
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::{Value, json};
    use sqlx::PgPool;
    use tower::ServiceExt;

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn settings_round_trip_without_enabling_replay(pool: PgPool) -> anyhow::Result<()> {
        let router = crate::app(pool, crate::auth::Auth::Local);
        let call = |method, path, body: Value| {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(path)
                            .header("Host", "127.0.0.1:8080")
                            .header("Content-Type", "application/json")
                            .body(Body::from(body.to_string()))?,
                    )
                    .await?;
                let status = response.status();
                let value: Value =
                    serde_json::from_slice(&to_bytes(response.into_body(), 32768).await?)?;
                anyhow::Ok((status, value))
            }
        };
        let path = "/api/settings/providers";
        let (_, defaults) = call("GET", path, Value::Null).await?;
        assert_eq!(defaults["live"], "none");
        let choice = json!({ "live": "none", "historical": "zerodha",
            "yfinanceFallback": true, "broker": "none" });
        assert_eq!(
            call("PUT", path, choice.clone()).await?,
            (StatusCode::OK, choice.clone())
        );
        assert_eq!(
            call("GET", path, Value::Null).await?,
            (StatusCode::OK, choice)
        );

        let (status, review) = call("POST", "/api/paper-runs/review", json!({
            "strategy": "infosys-sma-cross-v1", "version": 1,
            "symbols": ["ABB", "THERMAX", "VBL"], "parameters": {"fastPeriod": 2, "slowPeriod": 5}
        })).await?;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            review["error"]
                .as_str()
                .unwrap()
                .contains("No eligible live paper data connection")
        );
        assert!(!review["error"].as_str().unwrap().contains("ABB"));
        Ok(())
    }
}

#[cfg(test)]
mod settings_tests {
    #[test]
    fn old_zerodha_settings_read_and_write_as_one_provider() {
        let legacy = serde_json::json!({
            "live": "zerodhaKiteCli",
            "historical": "zerodhaKiteCli",
            "broker": "zerodhaKiteCli",
            "yfinanceFallback": false
        });
        let settings: super::Settings = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            serde_json::json!({
                "live": "zerodha",
                "historical": "zerodha",
                "broker": "zerodha",
                "yfinanceFallback": false
            })
        );
    }
}
