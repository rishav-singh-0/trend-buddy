use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

use super::{app, auth::Auth};

#[tokio::test]
async fn infosys_reports_when_the_database_is_unavailable() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    pool.close().await;

    let response = app(pool, Auth::Local)
        .oneshot(
            Request::get("/api/market-data/infosys")
                .header("Host", "127.0.0.1:8080")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), 4096).await?;
    assert_eq!(
        serde_json::from_slice::<Value>(&body)?,
        json!({"error": "Market data database is unavailable"})
    );
    Ok(())
}
