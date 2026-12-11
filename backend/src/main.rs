mod amd;
mod storage;

use std::{env, net::Ipv4Addr};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use serde::Serialize;
use storage::Storage;
use tokio::net::TcpListener;
use tower_http::services::ServeDir;

#[derive(Serialize)]
struct Health {
    database: &'static str,
}

async fn health(State(storage): State<Storage>) -> (StatusCode, Json<Health>) {
    match storage.check_health().await {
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
    let storage = Storage::initialize(&env::var("DATABASE_URL")?).await?;

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/backtests/amd", post(amd::replay))
        .fallback_service(ServeDir::new("public"))
        .with_state(storage);

    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
