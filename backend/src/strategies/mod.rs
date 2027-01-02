//! Point-in-time research decisions, separate from order execution.
use std::{path::Path, process::Stdio, time::Duration};

use axum::{
    Json, Router,
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use tokio::{io::AsyncWriteExt, process::Command};
use trend_buddy_strategy_core::settings::{CATALOG, Definition};

mod discovered;
pub(crate) mod recorded_entry;
pub(crate) use discovered::{CLOSE_BUILDS, HISTORICAL};

pub(crate) const SMA: &str = "infosys-sma-cross-v1";

pub(crate) fn scheduled_backtests()
-> impl Iterator<Item = &'static trend_buddy_strategy_core::scheduled_close::CloseBacktest> {
    CLOSE_BUILDS.iter().map(|&(_, strategy)| strategy)
}

fn catalog() -> impl Iterator<Item = &'static Definition> {
    scheduled_backtests()
        .map(|strategy| &strategy.definition)
        .chain(HISTORICAL.iter().map(|item| item.definition))
        .chain(CATALOG)
        .chain(recorded_entry::DEFINITIONS)
}

pub(crate) fn definition(id: &str, version: u32) -> Option<&'static Definition> {
    catalog().find(|item| item.id == id && item.version == version)
}

pub(crate) fn validate_catalog() -> anyhow::Result<()> {
    let mut versions = std::collections::BTreeSet::new();
    for item in catalog() {
        anyhow::ensure!(
            versions.insert((item.id, item.version)),
            "Duplicate strategy {} version {}",
            item.id,
            item.version,
        );
    }
    Ok(())
}

#[derive(Deserialize)]
struct Request {
    strategy: String,
    input: Box<RawValue>,
}

type ApiError = (StatusCode, Json<Value>);

fn error(status: StatusCode, message: &'static str) -> ApiError {
    (status, Json(serde_json::json!({ "error": message })))
}

async fn evaluate(Json(request): Json<Request>) -> Result<Json<Value>, ApiError> {
    let (id, args): (&str, &[&str]) = if request.strategy == "intraday_exit" {
        ("opening_range_breakout", &["--exit"])
    } else {
        let definition = catalog()
            .find(|definition| definition.research && definition.id == request.strategy)
            .ok_or_else(|| {
                error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Unknown research strategy",
                )
            })?;
        (definition.id, &[])
    };
    let executable = std::env::current_exe().map_err(|_| unavailable())?;
    let binary = executable.with_file_name(id.replace('_', "-"));
    run_strategy(&binary, args, request.input.get())
        .await
        .map(Json)
}

fn unavailable() -> ApiError {
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Research strategy executable unavailable",
    )
}

async fn run_strategy(binary: &Path, args: &[&str], input: &str) -> Result<Value, ApiError> {
    let mut child = Command::new(binary)
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| unavailable())?;
    let mut stdin = child.stdin.take().expect("configured piped strategy stdin");
    tokio::time::timeout(Duration::from_secs(5), async {
        // Drain stdout while feeding stdin so neither pipe can stall the other.
        let (written, output) = tokio::join!(
            async {
                let result = stdin.write_all(input.as_bytes()).await;
                drop(stdin);
                result
            },
            child.wait_with_output()
        );
        let output = output.map_err(|_| unavailable())?;
        if output.status.code() == Some(1) {
            return Err(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Invalid strategy input",
            ));
        }
        if !output.status.success() || written.is_err() {
            return Err(unavailable());
        }
        serde_json::from_slice(&output.stdout).map_err(|_| unavailable())
    })
    .await
    .map_err(|_| error(StatusCode::GATEWAY_TIMEOUT, "Research strategy timed out"))?
}

pub fn routes() -> Router {
    Router::new()
        .route("/strategies/catalog", get(|| async {
            Json(serde_json::json!({ "strategies": catalog().collect::<Vec<_>>(), "defaultPreset": trend_buddy_strategy_core::settings::DEFAULT_PRESET }))
        }))
        .route("/strategies/research", get(|| async {
            Json(catalog().filter(|item| item.research).map(|item| {
                serde_json::json!({ "id": item.id, "version": item.version, "requires": item.requires })
            }).collect::<Vec<_>>())
        }))
        .route("/strategies/research/evaluate", post(evaluate))
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    #[tokio::test]
    async fn research_catalog_and_unknown_strategy_use_the_api_router() -> anyhow::Result<()> {
        super::validate_catalog()?;
        let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
        pool.close().await;
        let router = crate::app(pool, crate::auth::Auth::Local);
        let response = router
            .clone()
            .oneshot(
                Request::get("/api/strategies/research")
                    .header("Host", "127.0.0.1:8080")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let catalog: Value = serde_json::from_slice(&to_bytes(response.into_body(), 8192).await?)?;
        assert_eq!(catalog.as_array().unwrap().len(), 10);
        let response = router
            .clone()
            .oneshot(
                Request::get("/api/strategies/catalog")
                    .header("Host", "127.0.0.1:8080")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let catalog: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 128 * 1024).await?)?;
        let versions = catalog["strategies"].as_array().unwrap();
        assert!(
            versions
                .iter()
                .all(|item| item["metadata"]["tags"].is_array())
        );
        let sma = versions
            .iter()
            .find(|item| item["id"] == super::SMA)
            .unwrap();
        assert!(sma["metadata"]["runTimeframes"].is_null());

        assert_eq!(
            versions
                .iter()
                .filter(|item| item["research"] == true
                    && !item["fields"].as_array().unwrap().is_empty())
                .count(),
            8
        );
        let response = router
            .clone()
            .oneshot(
                Request::get("/api/backtests/capabilities")
                    .header("Host", "127.0.0.1:8080")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let capabilities: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 8192).await?)?;
        let sma = capabilities["versions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["strategy"] == super::SMA)
            .unwrap();
        assert_eq!(
            sma["timeframes"],
            json!(["1m", "5m", "15m", "1h", "1d", "1w"])
        );
        for id in ["opening_range_breakout", "turn_of_the_month"] {
            assert!(
                versions
                    .iter()
                    .any(|item| item["id"] == id && item["version"] == 1)
            );
            let entry = capabilities["versions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["strategy"] == id && item["version"] == 1)
                .unwrap();
            assert_eq!(entry["observationFile"], true);
            assert!(
                entry["observationHelp"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty())
            );
        }
        let response = router
            .clone()
            .oneshot(
                Request::post("/api/backtests")
                    .header("Host", "127.0.0.1:8080")
                    .header("Content-Type", "application/json")
                    .body(Body::from(
                        json!({
                            "strategy": "opening_range_breakout", "version": 1, "parameters": {},
                            "timeframe": "1h", "stocks": [{"symbol": "INFY"}],
                            "from": "2025-12-29", "to": "2025-12-31", "startingCashPaise": 100000,
                            "costs": {"chargePaise": 0, "slippagePaise": 0}
                        })
                        .to_string(),
                    ))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let error: Value = serde_json::from_slice(&to_bytes(response.into_body(), 8192).await?)?;
        assert_eq!(
            error["error"],
            "This strategy version does not support the requested timeframe"
        );

        let input = json!({"strategy": "../not-a-strategy", "input": {}});
        let response = router
            .oneshot(
                Request::post("/api/strategies/research/evaluate")
                    .header("Host", "127.0.0.1:8080")
                    .header("Content-Type", "application/json")
                    .body(Body::from(input.to_string()))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        Ok(())
    }

    #[tokio::test]
    async fn worker_transport_drains_both_pipes_and_closes_stdin() {
        let input = json!({"value": "A".repeat(256 * 1024)});
        let output = super::run_strategy(std::path::Path::new("/bin/cat"), &[], &input.to_string())
            .await
            .unwrap();
        assert_eq!(output, input);
    }

    #[tokio::test]
    async fn missing_strategy_executable_is_unavailable() {
        let directory = std::env::current_exe().unwrap();
        let binary = directory.with_file_name("nonexistent-research-strategy");
        assert_eq!(
            super::run_strategy(&binary, &[], "{}").await.unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
}
