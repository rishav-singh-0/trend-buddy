use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

use super::{app, auth::Auth};

#[tokio::test]
async fn liveness_is_available_without_the_database_or_a_session() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    pool.close().await;

    let response = app(pool, Auth::Local)
        .oneshot(Request::get("/health/live").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(to_bytes(response.into_body(), 4096).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn readiness_returns_unavailable_when_the_database_cannot_be_queried() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    pool.close().await;

    let response = app(pool, Auth::Local)
        .oneshot(Request::get("/health/ready").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(to_bytes(response.into_body(), 4096).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn snapshot_reports_when_the_database_is_unavailable() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    pool.close().await;

    let response = app(pool, Auth::Local)
        .oneshot(
            Request::get(format!("/api/market-data/snapshots/{}", "ab".repeat(32)))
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

#[tokio::test]
async fn retired_replay_routes_are_not_available() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    let router = app(pool, Auth::Local);

    for path in [
        "/replay",
        "/compare",
        "/api/replays",
        "/api/replays/compiled-builds",
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::get(path)
                    .header("Host", "127.0.0.1:8080")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    Ok(())
}

#[sqlx::test]
#[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
async fn reads_only_the_selected_archive_session_with_upload_coverage_semantics(
    pool: sqlx::PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        r#"
        INSERT INTO venues (code) VALUES ('NSE');
        INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
        SELECT id, 'INFY', 'equity', 'INR', 0.05, 1 FROM venues;
        INSERT INTO data_sources (code) VALUES ('ganeshbiyer/Nse_Historical_Data');
        INSERT INTO candle_series (instrument_id, data_source_id, interval_code,
                                   adjustment_policy, price_scale, quantity_scale)
        SELECT instruments.id, data_sources.id, '1m', 'archive-adjustment-unknown', 2, 0
        FROM instruments CROSS JOIN data_sources;
        "#,
    )
    .execute(&pool)
    .await?;
    let revision = "ab".repeat(32);
    sqlx::query("INSERT INTO snapshot_revisions (content_hash) VALUES (decode($1, 'hex'))")
        .bind(&revision)
        .execute(&pool)
        .await?;
    sqlx::raw_sql(
        r#"
        INSERT INTO snapshot_series (snapshot_revision_id, series_id, starts_at, ends_at)
        SELECT snapshot_revisions.id, candle_series.id, '2021-01-01 09:15+05:30',
               '2025-12-31 15:30+05:30'
        FROM snapshot_revisions CROSS JOIN candle_series;
        INSERT INTO historical_candles
            (snapshot_revision_id, series_id, starts_at, open_price, high_price,
             low_price, close_price, volume)
        SELECT snapshot_revision_id, series_id, candles.starts_at, 10000, 10100, 9900, 10000, 10
        FROM snapshot_series CROSS JOIN (VALUES ('2025-12-29 09:15+05:30'::timestamptz),
            ('2025-12-29 15:29+05:30'), ('2025-12-29 15:30+05:30'),
            ('2025-12-30 18:15+05:30'),
            ('2025-12-31 09:16+05:30'), ('2025-12-31 09:18+05:30'),
            ('2025-12-31 15:30+05:30')) AS candles(starts_at);
        "#,
    )
    .execute(&pool)
    .await?;
    let (_, candles, sessions, _) = crate::snapshot_import::backtest_range(
        &mut *pool.acquire().await?,
        &revision,
        "2025-12-29".parse()?,
        "2025-12-31".parse()?,
    )
    .await
    .map_err(|(_, body)| anyhow::anyhow!("{}", body.error))?;
    assert_eq!(
        sessions
            .iter()
            .map(|session| session.date.to_string())
            .collect::<Vec<_>>(),
        ["2025-12-29", "2025-12-31"],
    );
    assert_eq!(candles.len(), 4);
    assert_eq!(
        candles[1].starts_at.timestamp(),
        sessions[0].ends_at.timestamp() - 60
    );

    let router = app(pool, Auth::Local);
    let historical_path = format!("/api/market-data/snapshots/{revision}");
    let read = |path: String| async {
        let response = router
            .clone()
            .oneshot(
                Request::get(path)
                    .header("Host", "127.0.0.1:8080")
                    .body(Body::empty())?,
            )
            .await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        anyhow::Ok((status, serde_json::from_slice::<Value>(&body)?))
    };
    let (status, archive) = read(format!("{historical_path}?sessionDate=2025-12-31")).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archive["sessionDate"], "2025-12-31");
    assert_eq!(archive["revision"], revision);
    assert_eq!(archive["expectedCount"], 375);
    assert_eq!(archive["observedCount"], 2);
    let gaps = json!([
        {"first": 1767152700, "last": 1767152700, "count": 1},
        {"first": 1767152820, "last": 1767152820, "count": 1},
        {"first": 1767152940, "last": 1767175140, "count": 371}
    ]);
    assert_eq!(archive["gaps"], gaps);
    assert_eq!(
        read(historical_path.clone()).await?.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(format!("{historical_path}?sessionDate=2026-01-01"))
            .await?
            .0,
        StatusCode::NOT_FOUND
    );

    assert_eq!(
        read(format!("{historical_path}?sessionDate=2025-12-28"))
            .await?
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(format!("{historical_path}?sessionDate=2025-12-99"))
            .await?
            .0,
        StatusCode::BAD_REQUEST
    );

    let upload = router
        .clone()
        .oneshot(
            Request::post("/api/market-data/snapshots")
                .header("Host", "127.0.0.1:8080")
                .header("Content-Type", "application/json")
                .body(Body::from(
                    json!({
                        "symbol": "INFY", "venue": "NSE", "interval": "1m",
                        "source": "Test upload", "adjustmentPolicy": "raw",
                        "sessionKind": "regular", "sessionDate": "2025-12-31",
                        "candles": [
                            {"time": 1767152760, "open": 100, "high": 101, "low": 99,
                             "close": 100, "volume": 10},
                            {"time": 1767152880, "open": 100, "high": 101, "low": 99,
                             "close": 100, "volume": 10}
                        ]
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(upload.status(), StatusCode::CREATED);
    let uploaded: Value = serde_json::from_slice(&to_bytes(upload.into_body(), 64 * 1024).await?)?;
    let upload_revision = uploaded["revision"].as_str().unwrap();
    let upload_path = format!("/api/market-data/snapshots/{upload_revision}");
    let (status, snapshot) = read(upload_path.clone()).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["gaps"], gaps);
    assert_eq!(snapshot["candles"], archive["candles"]);
    assert_eq!(
        read(format!("{upload_path}?sessionDate=2025-12-31")).await?,
        (status, snapshot)
    );
    Ok(())
}
