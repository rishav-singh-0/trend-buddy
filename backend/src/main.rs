use std::env;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use axum::{Extension, Router};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tower_http::services::{ServeDir, ServeFile};

mod auth;
mod backtests;
mod broker;
mod kite_cli;
mod paper_matcher;
mod paper_runs;
mod providers;
mod snapshot_import;
mod strategies;
mod strategy_presets;

fn app(pool: PgPool, auth: auth::Auth) -> Router {
    let api = Router::new()
        .route(
            "/settings/providers",
            get(providers::read).put(providers::save),
        )
        .route(
            "/market-data/snapshots",
            get(snapshot_import::catalog)
                .post(snapshot_import::publish)
                .layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route(
            "/market-data/snapshots/{revision}",
            get(snapshot_import::get),
        )
        .route(
            "/market-data/snapshots/{revision}/publish-calendar",
            axum::routing::post(snapshot_import::publish_archive),
        )
        .fallback(|| async { StatusCode::NOT_FOUND })
        .with_state(pool.clone())
        .merge(strategy_presets::routes(pool.clone()))
        .merge(backtests::routes(pool.clone()))
        .merge(paper_runs::routes(pool.clone()))
        .merge(broker::routes(pool.clone()))
        .merge(strategies::routes())
        .layer(from_fn_with_state(auth.clone(), auth::require_session));

    Router::new()
        .route("/health/live", get(|| async { StatusCode::OK }))
        .route("/health/ready", get(database_readiness).with_state(pool))
        .nest("/api", api)
        .merge(auth.routes())
        .route_service("/strategies", ServeFile::new("public/index.html"))
        .route_service("/strategies/{slug}", ServeFile::new("public/index.html"))
        .route_service("/portfolio", ServeFile::new("public/index.html"))
        .route_service("/backtests/stats", ServeFile::new("public/index.html"))
        .route_service("/deploy", ServeFile::new("public/index.html"))
        .route_service("/deploy/start", ServeFile::new("public/index.html"))
        .route_service("/deploy/runs/{id}", ServeFile::new("public/index.html"))
        .route_service(
            "/deploy/runs/{id}/close",
            ServeFile::new("public/index.html"),
        )
        .route_service("/backtests", ServeFile::new("public/index.html"))
        .route_service("/backtests/setup", ServeFile::new("public/index.html"))
        .route_service("/market-data", ServeFile::new("public/index.html"))
        .route_service("/paper", ServeFile::new("public/index.html"))
        .route_service("/paper/start", ServeFile::new("public/index.html"))
        .route_service("/paper/runs/{id}", ServeFile::new("public/index.html"))
        .route_service(
            "/paper/runs/{id}/close",
            ServeFile::new("public/index.html"),
        )
        .fallback_service(ServeDir::new("public"))
}

async fn database_readiness(State(pool): State<PgPool>) -> StatusCode {
    let query = sqlx::query("SELECT 1");
    match tokio::time::timeout(Duration::from_secs(2), query.execute(&pool)).await {
        Ok(Ok(_)) => StatusCode::OK,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let database_url = env::var("DATABASE_URL").context("DATABASE_URL is required")?;
    let port: u16 = env::var("PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse()
        .context("PORT must be a valid port number")?;
    let bind_host = env::var("BIND_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let auth = auth::Auth::from_env()?;
    let broker = broker::Zerodha::from_env()?;
    let classifications = broker::InstrumentClassifications::from_env()?;
    let pool = PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(5))
        .connect(&database_url)
        .await
        .context("Could not connect to the market data database")?;
    sqlx::migrate!()
        .run(&pool)
        .await
        .context("Could not migrate the market data database")?;
    paper_runs::configure_recording()?;
    paper_runs::start_worker(pool.clone()).await?;
    backtests::start_worker(pool.clone()).await?;

    let listener = TcpListener::bind((bind_host.as_str(), port))
        .await
        .context("Could not bind the HTTP listener")?;
    let mut router = app(pool, auth).layer(Extension(classifications));
    if let Some(broker) = broker {
        router = router.layer(Extension(broker));
    }
    axum::serve(listener, router).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
