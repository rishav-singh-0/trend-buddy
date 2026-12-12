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
    let revision = crate::market_data::REVISION;
    sqlx::query("INSERT INTO snapshot_revisions (content_hash) VALUES (decode($1, 'hex'))")
        .bind(revision)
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
        FROM snapshot_series CROSS JOIN (VALUES ('2025-12-30 09:15+05:30'::timestamptz),
            ('2025-12-31 09:16+05:30'), ('2025-12-31 09:18+05:30'),
            ('2025-12-31 15:30+05:30')) AS candles(starts_at);
        "#,
    )
    .execute(&pool)
    .await?;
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
        read("/api/market-data/infosys".into()).await?,
        (status, archive.clone())
    );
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

#[sqlx::test]
#[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
async fn starts_and_saves_a_backtest_on_the_uploaded_equity(
    pool: sqlx::PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
         SELECT id, 'TCS', 'equity', 'INR', 0.05, 1 FROM venues;",
    )
    .execute(&pool)
    .await?;
    let router = app(pool, Auth::Local);
    let call = |method, path: &'static str, body: Value| {
        let router = router.clone();
        async move {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("Host", "127.0.0.1:8080");
            let body = if body.is_null() {
                Body::empty()
            } else {
                request = request.header("Content-Type", "application/json");
                Body::from(body.to_string())
            };
            let response = router.oneshot(request.body(body)?).await?;
            let status = response.status();
            let response = to_bytes(response.into_body(), 64 * 1024).await?;
            anyhow::Ok((status, String::from_utf8(response.to_vec())?))
        }
    };
    let (status, uploaded) = call("POST", "/api/market-data/snapshots", json!({
        "symbol": "TCS", "venue": "NSE", "interval": "1m", "sessionKind": "regular",
        "source": "Test upload", "adjustmentPolicy": "raw", "sessionDate": "2025-12-30",
        "candles": [
            {"time": 1767066300, "open": 3500, "high": 3501, "low": 3499, "close": 3500, "volume": 10}
        ]
    })).await?;
    assert_eq!(status, StatusCode::CREATED, "{uploaded}");
    let uploaded: Value = serde_json::from_str(&uploaded)?;
    let mut settings = json!({
        "fastPeriod": 2, "slowPeriod": 5,
        "selection": {"symbol": "INFY", "sessionDate": "2025-12-30", "revision": uploaded["revision"]}
    });
    let (status, problem) = call("POST", "/api/replays", settings.clone()).await?;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(problem.contains("symbol"), "{problem}");
    assert_eq!(
        call("GET", "/api/replays/history", Value::Null).await?.1,
        "[]"
    );

    settings["selection"]["symbol"] = json!("TCS");
    let mut wrong_date = settings.clone();
    wrong_date["selection"]["sessionDate"] = json!("2025-12-31");
    let mut wrong_revision = settings.clone();
    wrong_revision["selection"]["revision"] = json!("0".repeat(64));
    for unavailable in [wrong_date, wrong_revision] {
        let (status, problem) = call("POST", "/api/replays", unavailable).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
        assert!(
            problem.contains("Choose an available snapshot revision"),
            "{problem}"
        );
    }
    assert_eq!(
        call("GET", "/api/replays/history", Value::Null).await?.1,
        "[]"
    );

    let (status, run) = call("POST", "/api/replays", settings.clone()).await?;
    assert_eq!(status, StatusCode::OK, "{run}");
    let run: Value = serde_json::from_str(&run)?;
    assert_eq!(run["symbol"], "TCS");
    assert_eq!(run["sessionDate"], "2025-12-30");
    assert_eq!(run["revision"], uploaded["revision"]);
    assert_eq!(run["totalSteps"], 375);
    assert!(run.get("resumeIssue").is_none());
    let (_, existing) = call("POST", "/api/replays", settings.clone()).await?;
    assert_eq!(serde_json::from_str::<Value>(&existing)?["id"], run["id"]);
    let (_, existing) = call("POST", "/api/replays", Value::Null).await?;
    assert_eq!(serde_json::from_str::<Value>(&existing)?["id"], run["id"]);
    settings["fastPeriod"] = json!(3);
    let (status, _) = call("POST", "/api/replays", settings).await?;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        "POST",
        "/api/replays",
        json!({"fastPeriod": 2, "slowPeriod": 5}),
    )
    .await?;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, history) = call("GET", "/api/replays/history", Value::Null).await?;
    let history: Value = serde_json::from_str(&history)?;
    assert_eq!(history[0]["id"], run["id"]);
    assert_eq!(history[0]["symbol"], "TCS");
    assert_eq!(history[0]["revision"], uploaded["revision"]);
    Ok(())
}

#[sqlx::test]
#[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
async fn workspace_example_changes_without_rewriting_saved_backtest_inputs(
    pool: sqlx::PgPool,
) -> anyhow::Result<()> {
    async fn call(
        router: &axum::Router,
        method: &str,
        path: &str,
        body: Value,
        expected: StatusCode,
    ) -> anyhow::Result<Value> {
        let response = router
            .clone()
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
        let data = to_bytes(response.into_body(), 64 * 1024).await?;
        assert_eq!(status, expected, "{}", String::from_utf8_lossy(&data));
        Ok(serde_json::from_slice(&data)?)
    }

    let router = app(pool.clone(), Auth::Local);
    let ok = StatusCode::OK;
    let example = "/api/workspace/example";
    let snapshots = "/api/market-data/snapshots";
    let default = call(&router, "GET", example, Value::Null, ok).await?;
    assert_eq!(default["symbol"], "INFY");
    assert_eq!(default["sessionDate"], "2025-12-31");
    assert_eq!(default["strategy"], "infosys-sma-cross-v1");
    assert_eq!(
        call(&router, "GET", snapshots, Value::Null, ok).await?,
        json!([])
    );

    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
         SELECT id, symbol, 'equity', 'INR', 0.05, 1
         FROM venues CROSS JOIN (VALUES ('TCS'), ('INFY')) AS stocks(symbol);",
    )
    .execute(&pool)
    .await?;

    let upload = |symbol: &str| {
        json!({
            "symbol": symbol, "venue": "NSE", "interval": "1m", "sessionKind": "regular",
            "source": "Test upload", "adjustmentPolicy": "raw", "sessionDate": "2025-12-30",
            "candles": [
                {"time": 1767066300, "open": 3500, "high": 3501, "low": 3499, "close": 3500, "volume": 10}
            ]
        })
    };
    let tcs = call(
        &router,
        "POST",
        snapshots,
        upload("TCS"),
        StatusCode::CREATED,
    )
    .await?;
    let infy = call(
        &router,
        "POST",
        snapshots,
        upload("INFY"),
        StatusCode::CREATED,
    )
    .await?;
    let catalog = call(&router, "GET", snapshots, Value::Null, ok).await?;
    let tcs_entry = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["symbol"] == "TCS")
        .unwrap();
    assert_eq!(tcs_entry["revision"], tcs["revision"]);
    assert_eq!(tcs_entry["firstDate"], "2025-12-30");
    assert_eq!(tcs_entry["lastDate"], "2025-12-30");
    assert_eq!(tcs_entry["source"], "Test upload");

    let selection = json!({
        "symbol": "TCS", "revision": tcs["revision"], "sessionDate": "2025-12-30"
    });
    let mut preferred = selection.clone();
    preferred["strategy"] = default["strategy"].clone();
    for (key, value, status) in [
        ("symbol", "INFY", StatusCode::UNPROCESSABLE_ENTITY),
        ("strategy", "unknown", StatusCode::UNPROCESSABLE_ENTITY),
        ("sessionDate", "2025-12-31", StatusCode::NOT_FOUND),
    ] {
        let mut invalid = preferred.clone();
        invalid[key] = json!(value);
        call(&router, "PUT", example, invalid, status).await?;
    }
    assert_eq!(
        call(&router, "GET", example, Value::Null, ok).await?,
        default
    );
    assert_eq!(
        call(&router, "PUT", example, preferred.clone(), ok).await?,
        preferred
    );

    drop(router);
    let reopened = app(pool, Auth::Local);
    assert_eq!(
        call(&reopened, "GET", example, Value::Null, ok).await?,
        preferred
    );
    let run = call(
        &reopened,
        "POST",
        "/api/replays",
        json!({
            "fastPeriod": 2, "slowPeriod": 5, "selection": selection
        }),
        ok,
    )
    .await?;

    let mut replacement = preferred;
    replacement["symbol"] = json!("INFY");
    replacement["revision"] = infy["revision"].clone();
    call(&reopened, "PUT", example, replacement.clone(), ok).await?;
    assert_eq!(
        call(&reopened, "GET", example, Value::Null, ok).await?,
        replacement
    );
    let run_path = format!("/api/replays/{}", run["id"]);
    let saved = call(&reopened, "GET", &run_path, Value::Null, ok).await?;
    assert_eq!(saved["symbol"], "TCS");
    assert_eq!(saved["revision"], tcs["revision"]);
    assert_eq!(saved["sessionDate"], "2025-12-30");
    call(
        &reopened,
        "GET",
        "/api/market-data/infosys",
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await?;
    Ok(())
}
