mod amd;

use std::{env, net::Ipv4Addr, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use serde::Serialize;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::net::TcpListener;
use tower_http::services::ServeDir;

#[derive(Serialize)]
struct Health {
    database: &'static str,
}

async fn health(State(pool): State<PgPool>) -> (StatusCode, Json<Health>) {
    match sqlx::query("SELECT 1").execute(&pool).await {
        Ok(_) => (StatusCode::OK, Json(Health { database: "ready" })),
        Err(error) => {
            eprintln!("Database health check failed: {error}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(Health {
                    database: "unavailable",
                }),
            )
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port: u16 = env::var("PORT").unwrap_or_else(|_| "8080".into()).parse()?;
    let pool = PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(2))
        .connect_lazy(&env::var("DATABASE_URL")?)?;

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/backtests/amd", post(amd::replay))
        .fallback_service(ServeDir::new("public"))
        .with_state(pool);

    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
