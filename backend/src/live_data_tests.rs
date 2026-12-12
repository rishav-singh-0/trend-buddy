use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

use super::{MINUTE, OPENING, routes, save_closed_candle};

#[tokio::test]
async fn publishes_an_error_instead_of_candles_when_storage_is_unavailable() -> anyhow::Result<()> {
    let pool = PgPoolOptions::new().connect_lazy("postgres://localhost/trend_buddy")?;
    pool.close().await;
    let app = routes(pool);

    let (run_id, _) = start(&app).await?;
    let events = read_run(&app).await?;
    assert_eq!(capture(&app, run_id).await?.0, StatusCode::CONFLICT);

    assert_eq!(
        events,
        [json!({
            "runId": run_id, "sequence": 1, "type": "error",
            "message": "Recorded feed could not access live candle storage"
        })]
    );
    Ok(())
}

#[sqlx::test]
#[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
async fn streams_the_committed_recording_and_restarts_for_multiple_viewers(
    pool: PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        r#"
        INSERT INTO venues (code) VALUES ('NSE');
        INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
        SELECT id, 'INFY', 'equity', 'INR', 0.05, 1 FROM venues WHERE code = 'NSE';
        "#,
    )
    .execute(&pool)
    .await?;
    let app = routes(pool.clone()).merge(
        axum::Router::new()
            .route(
                "/market-data/snapshots/{revision}",
                axum::routing::get(crate::snapshot_import::get),
            )
            .with_state(pool.clone()),
    );

    assert_eq!(capture(&app, 0).await?.0, StatusCode::CONFLICT);
    let (run_id, status) = start(&app).await?;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(capture(&app, run_id).await?.0, StatusCode::CONFLICT);
    let (parallel_id, _) = start(&app).await?;
    assert_eq!(parallel_id, run_id);

    let events = read_run(&app).await?;
    let kinds: Vec<_> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "started", "candle", "candle", "candle", "stale", "gap", "candle", "candle", "complete"
        ]
    );
    assert_eq!(events[0]["source"], "recorded-demo");
    assert_eq!(events[1]["candle"]["close"], 1622.40);
    assert_eq!(events[3]["candle"]["time"], events[1]["candle"]["time"]);
    assert_eq!(events[3]["candle"]["close"], 1621.80);
    assert_eq!(events[3]["correction"], true);
    assert_eq!(
        events[5],
        json!({
            "runId": run_id, "sequence": 6, "type": "gap", "missingCount": 1,
            "firstMissingTime": 1767325620, "lastMissingTime": 1767325620
        })
    );

    // Reconnecting after the run receives the same events and order.
    assert_eq!(read_run(&app).await?, events);

    let stored: Vec<(i64, i64, bool)> = sqlx::query_as(
        r#"
        SELECT EXTRACT(epoch FROM starts_at)::bigint, close_price, is_closed
        FROM live_candles ORDER BY starts_at
        "#,
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        stored,
        [
            (1767325500, 162180, true),
            (1767325560, 162380, true),
            (1767325680, 162740, true),
            (1767325740, 162785, true),
        ]
    );

    // An incomplete candle in the gap and a closed candle outside the capture
    // window both remain in staging and neither belongs in the snapshot.
    sqlx::raw_sql(
        "INSERT INTO live_candles
         SELECT series_id, starts_at + interval '2 minutes', open_price, high_price,
           low_price, close_price, volume, false, received_at + interval '2 minutes'
         FROM live_candles WHERE starts_at = to_timestamp(1767325500);
         INSERT INTO live_candles
         SELECT series_id, starts_at + interval '5 minutes', open_price, high_price,
           low_price, close_price, volume, true, received_at + interval '5 minutes'
         FROM live_candles WHERE starts_at = to_timestamp(1767325500);",
    )
    .execute(&pool)
    .await?;
    let (status, frozen) = capture(&app, run_id).await?;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(frozen["source"], "recorded-demo");
    assert_eq!(frozen["adjustmentPolicy"], "synthetic");
    assert_eq!(frozen["expectedCount"], 5);
    assert_eq!(frozen["observedCount"], 4);
    assert_eq!(
        frozen["gaps"],
        json!([{"first": 1767325620, "last": 1767325620, "count": 1}])
    );
    assert_eq!(frozen["candles"][0]["close"], 1621.80);
    let revision = frozen["revision"].as_str().expect("snapshot revision");
    let (status, reused) = capture(&app, run_id).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reused["revision"], revision);

    let series_id: i64 = sqlx::query_scalar("SELECT id FROM candle_series")
        .fetch_one(&pool)
        .await?;
    let mut late_correction = OPENING;
    late_correction.received_at += 6 * MINUTE;
    late_correction.close_price = 162_250;
    assert_eq!(
        save_closed_candle(&pool, series_id, late_correction).await?,
        Some(true)
    );
    let (status, updated) = capture(&app, run_id).await?;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(updated["revision"], revision);
    assert_eq!(updated["candles"][0]["close"], 1622.50);

    let (next_id, _) = start(&app).await?;
    assert!(next_id > run_id);
    assert_eq!(capture(&app, run_id).await?.0, StatusCode::CONFLICT);
    let next = read_run(&app).await?;
    assert_eq!(next.len(), events.len());
    assert_eq!(next[1]["candle"], events[1]["candle"]);
    assert_eq!(next[3]["correction"], true);
    let session_date = frozen["sessionDate"].as_str().unwrap();
    for query in [String::new(), format!("?sessionDate={session_date}")] {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!("/market-data/snapshots/{revision}{query}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let persisted: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
        assert_eq!(persisted["expectedCount"], frozen["expectedCount"]);
        assert_eq!(persisted["candles"], frozen["candles"]);
        assert_eq!(persisted["gaps"], frozen["gaps"]);
    }
    Ok(())
}

async fn capture(app: &axum::Router, run_id: u64) -> anyhow::Result<(StatusCode, Value)> {
    let response = app
        .clone()
        .oneshot(
            Request::post("/live/recorded/capture")
                .header("Content-Type", "application/json")
                .body(Body::from(json!({"runId": run_id}).to_string()))?,
        )
        .await?;
    let status = response.status();
    let payload = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
    Ok((status, payload))
}

async fn start(app: &axum::Router) -> anyhow::Result<(u64, StatusCode)> {
    let response = app
        .clone()
        .oneshot(Request::post("/live/recorded/start").body(Body::empty())?)
        .await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), 4096).await?;
    let payload: Value = serde_json::from_slice(&body)?;
    Ok((payload["runId"].as_u64().expect("accepted run ID"), status))
}

async fn read_run(app: &axum::Router) -> anyhow::Result<Vec<Value>> {
    let response = app
        .clone()
        .oneshot(Request::get("/live/recorded/events").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);

    tokio::time::timeout(Duration::from_secs(8), async {
        let mut stream = response.into_body().into_data_stream();
        let mut events = Vec::new();
        while let Some(frame) = stream.next().await {
            let frame = frame?;
            let frame = std::str::from_utf8(&frame)?;
            assert!(frame.lines().any(|line| line == "event: feed"));
            let payload = frame
                .lines()
                .find_map(|line| line.strip_prefix("data: "))
                .expect("event payload");
            let payload: Value = serde_json::from_str(payload)?;
            assert_eq!(payload["sequence"], events.len() + 1);
            let terminal = matches!(payload["type"].as_str(), Some("complete" | "error"));
            events.push(payload);
            if terminal {
                return Ok(events);
            }
        }
        anyhow::bail!("feed disconnected before the recording ended")
    })
    .await?
}
