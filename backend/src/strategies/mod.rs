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
use trend_buddy_strategy_core::settings::CATALOG;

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
        let definition = CATALOG
            .iter()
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
            Json(serde_json::json!({ "strategies": CATALOG, "defaultPreset": trend_buddy_strategy_core::settings::DEFAULT_PRESET }))
        }))
        .route("/strategies/research", get(|| async {
            Json(CATALOG.iter().filter(|item| item.research).map(|item| {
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
        assert_eq!(
            versions
                .iter()
                .filter(|item| !item["fields"].as_array().unwrap().is_empty())
                .count(),
            9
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
