use std::time::Duration;

use anyhow::{Context, ensure};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tokio::process::Command;

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn saved_backtest_uses_its_own_series_revision_and_bounds(
    pool: PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
            VALUES (1, 'INFY', 'equity', 'INR', 0.05, 1);
         INSERT INTO data_sources (code) VALUES ('saved-fixture');
         INSERT INTO candle_series (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
            VALUES (1, 1, '1m', 'unadjusted', 2, 0);
         INSERT INTO snapshot_revisions (content_hash) VALUES (decode(repeat('a1', 32), 'hex'));
         INSERT INTO snapshot_series
            VALUES (1, 1, '2025-09-15T04:30:00Z', '2025-09-15T04:33:00Z');
         INSERT INTO historical_candles
            SELECT 1, 1, minute, 12500, 12500, 12500, 12500, 100
            FROM generate_series('2025-09-15T04:30:00Z'::timestamptz,
                                 '2025-09-15T04:32:00Z'::timestamptz, interval '1 minute') minute;
         INSERT INTO replay_runs (snapshot_revision_id, series_id, start_time, end_time, strategy,
                                  fast_period, slow_period, initial_cash_paise, charge_paise, slippage_paise, total_steps)
            VALUES (1, 1, '2025-09-15T04:30:00Z', '2025-09-15T04:33:00Z', 'infosys-sma-cross-v1',
                    1, 2, 1000000, 0, 0, 3);",
    )
    .execute(&pool)
    .await?;

    let (_app, client, base, history) = start_app(&pool).await?;
    let check_inputs = |run: &Value| {
        assert_eq!(run["revision"], "a1".repeat(32));
        assert_eq!(run["symbol"], "INFY");
        assert_eq!(run["sessionDate"], "2025-09-15");
        assert_eq!(run["startTime"], "2025-09-15T04:30:00Z");
        assert_eq!(run["endTime"], "2025-09-15T04:33:00Z");
    };
    check_inputs(&history[0]);
    assert!(history[0].get("engineVersion").is_none());
    let detail = format!("{base}/1");
    check_inputs(
        &client
            .get(&detail)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?,
    );
    let advance = |cursor| {
        client.post(format!("{detail}/advance")).json(&json!({
            "action": "step", "expectedCursor": cursor,
        }))
    };
    let first: Value = advance(0).send().await?.error_for_status()?.json().await?;
    assert_eq!(first["cursor"], 1);
    assert_eq!(first["frames"][0]["candle"]["openPaise"], 12500);
    let committed: Value = advance(1).send().await?.error_for_status()?.json().await?;
    assert_eq!(committed["cursor"], 2);
    assert_eq!(committed["frames"][0], first["frames"][0]);

    // Simulate an unfinished replay whose frames predate the execution identity migration.
    sqlx::query(
        "UPDATE replay_runs SET engine_version = NULL, candle_fingerprint = NULL WHERE id = 1",
    )
    .execute(&pool)
    .await?;
    sqlx::query("UPDATE historical_candles SET open_price = 12450, low_price = 12450 WHERE starts_at = '2025-09-15T04:30:00Z'")
        .execute(&pool)
        .await?;
    let conflict = advance(2).send().await?;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert!(
        conflict.json::<Value>().await?["error"]
            .as_str()
            .context("missing error")?
            .contains("committed")
    );
    let saved: Value = client
        .get(&detail)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(saved["frames"], committed["frames"]);
    assert_eq!(saved["cursor"], 2);

    sqlx::query("UPDATE replay_runs SET strategy = 'fixture-engine-v0' WHERE id = 1")
        .execute(&pool)
        .await?;
    let incompatible: Value = client
        .get(&detail)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(
        incompatible["resumeIssue"]
            .as_str()
            .context("missing resume issue")?
            .contains("compatible")
    );
    assert_eq!(incompatible["frames"], committed["frames"]);
    let blocked = advance(2).send().await?;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    assert_eq!(
        blocked.json::<Value>().await?["error"],
        incompatible["resumeIssue"]
    );

    sqlx::query("UPDATE replay_runs SET strategy = 'infosys-sma-cross-v1' WHERE id = 1")
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM historical_candles")
        .execute(&pool)
        .await?;
    let missing: Value = client
        .get(&detail)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(
        missing["resumeIssue"]
            .as_str()
            .context("missing resume issue")?
            .contains("Restore")
    );
    assert_eq!(missing["frames"], committed["frames"]);
    check_inputs(&missing);
    let blocked = advance(2).send().await?;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    assert_eq!(
        blocked.json::<Value>().await?["error"],
        missing["resumeIssue"]
    );
    let history: Value = client
        .get(format!("{base}/history"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    check_inputs(&history[0]);
    assert_eq!(history[0]["cursor"], 2);
    assert_eq!(history[0]["resumeIssue"], missing["resumeIssue"]);

    sqlx::query(
        "INSERT INTO historical_candles
         SELECT 1, 1, minute, 12500, 12500, 12500, 12500, 100
         FROM generate_series('2025-09-15T04:30:00Z'::timestamptz,
                              '2025-09-15T04:32:00Z'::timestamptz, interval '1 minute') minute",
    )
    .execute(&pool)
    .await?;
    let completed: Value = advance(2).send().await?.error_for_status()?.json().await?;
    assert_eq!(completed["status"], "completed");
    let reopened: Value = client
        .get(&detail)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reopened["engineVersion"], 1);
    assert_eq!(
        &completed["frames"].as_array().context("missing frames")?[..2],
        committed["frames"]
            .as_array()
            .context("missing committed frames")?
    );
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn saved_backtest_rejects_changes_after_a_committed_prefix(
    pool: PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
            VALUES (1, 'INFY', 'equity', 'INR', 0.05, 1);
         INSERT INTO data_sources (code) VALUES ('saved-fixture');
         INSERT INTO candle_series (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
            VALUES (1, 1, '1m', 'unadjusted', 6, 0);
         INSERT INTO snapshot_revisions (content_hash) VALUES (decode(repeat('a1', 32), 'hex'));
         INSERT INTO snapshot_series
            VALUES (1, 1, '2025-09-15T03:45:00Z', '2025-09-15T10:00:00Z');
         INSERT INTO historical_candles
            VALUES (1, 1, '2025-09-15T03:45:00Z', 125000000, 125000000, 125000000, 125000000, 100),
                   (1, 1, '2025-09-15T03:47:00Z', 125000000, 125000000, 125000000, 125000000, 100);",
    )
    .execute(&pool)
    .await?;

    let (_app, client, base, _) = start_app(&pool).await?;
    let ready: Value = client
        .post(&base)
        .json(&json!({
            "fastPeriod": 1, "slowPeriod": 2,
            "selection": { "symbol": "INFY", "sessionDate": "2025-09-15", "revision": "a1".repeat(32) }
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let detail = format!("{base}/{}", ready["id"]);
    let advance = |cursor| {
        client.post(format!("{detail}/advance")).json(&json!({
            "action": "step", "expectedCursor": cursor,
        }))
    };
    assert!(ready.get("resumeIssue").is_none());
    sqlx::query("UPDATE replay_runs SET engine_version = engine_version + 1")
        .execute(&pool)
        .await?;
    let incompatible: Value = client
        .get(&detail)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(incompatible["cursor"], 0);
    assert_eq!(incompatible["strategy"], ready["strategy"]);
    assert!(
        incompatible["resumeIssue"]
            .as_str()
            .context("missing runtime compatibility message")?
            .contains("compatible")
    );
    let blocked = advance(0).send().await?;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    assert_eq!(
        blocked.json::<Value>().await?["error"],
        incompatible["resumeIssue"]
    );
    sqlx::query("UPDATE replay_runs SET engine_version = engine_version - 1")
        .execute(&pool)
        .await?;
    let first: Value = advance(0).send().await?.error_for_status()?.json().await?;
    let gap: Value = advance(1).send().await?.error_for_status()?.json().await?;
    assert_eq!(gap["cursor"], 2);
    assert_eq!(gap["frames"][0], first["frames"][0]);
    assert!(gap["frames"][1]["candle"].is_null());

    for (change, restore) in [
        // The change is smaller than the replay engine's paise precision.
        (
            "UPDATE historical_candles SET high_price = high_price + 1 WHERE starts_at = '2025-09-15T03:47:00Z'",
            "UPDATE historical_candles SET high_price = high_price - 1 WHERE starts_at = '2025-09-15T03:47:00Z'",
        ),
        (
            "DELETE FROM historical_candles WHERE starts_at = '2025-09-15T03:47:00Z'",
            "INSERT INTO historical_candles VALUES
                (1, 1, '2025-09-15T03:47:00Z', 125000000, 125000000, 125000000, 125000000, 100)",
        ),
    ] {
        sqlx::query(change).execute(&pool).await?;
        let saved: Value = client
            .get(&detail)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert!(saved["resumeIssue"].as_str().is_some());
        assert_eq!(saved["cursor"], 2);
        assert_eq!(saved["frames"], gap["frames"]);
        let blocked = advance(2).send().await?;
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        assert_eq!(
            blocked.json::<Value>().await?["error"],
            saved["resumeIssue"]
        );
        sqlx::query(restore).execute(&pool).await?;
        let saved: Value = client
            .get(&base)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert!(saved.get("resumeIssue").is_none());
    }
    let restored: Value = advance(2).send().await?.error_for_status()?.json().await?;
    assert_eq!(restored["cursor"], 3);
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn saved_replay_waits_for_the_first_observed_open_across_a_weekend(
    pool: PgPool,
) -> anyhow::Result<()> {
    let (app, client, base, _) = start_app(&pool).await?;
    let candle = |iso: &str, open: i64, close: i64| {
        let time = chrono::DateTime::parse_from_rfc3339(iso)
            .unwrap()
            .timestamp();
        json!({"time": time, "open": open, "close": close, "high": open.max(close),
               "low": open.min(close), "volume": 100})
    };
    let upload: Value = client
        .post(format!(
            "{}/market-data/snapshots",
            base.trim_end_matches("/replays")
        ))
        .json(&json!({
            "symbol": "INFY", "venue": "NSE", "interval": "1m", "source": "range-fixture",
            "adjustmentPolicy": "raw", "sessionKind": "regular",
            "instrument": {"tickSize": 0.05, "lotSize": 1},
            "sessions": [
                {"sessionDate": "2026-11-23", "candles": []},
                {"sessionDate": "2026-11-25", "candles": []},
                {"sessionDate": "2026-11-26", "candles": []},
                {"sessionDate": "2026-11-27", "candles": [
                    candle("2026-11-27T09:15:00+05:30", 100, 100),
                    candle("2026-11-27T09:16:00+05:30", 100, 90),
                    candle("2026-11-27T09:17:00+05:30", 100, 110),
                    candle("2026-11-27T15:27:00+05:30", 100, 100),
                    candle("2026-11-27T15:28:00+05:30", 100, 90),
                    candle("2026-11-27T15:29:00+05:30", 100, 110)
                ]},
                {"sessionDate": "2026-11-30", "candles": [
                    candle("2026-11-30T09:16:00+05:30", 150, 180)
                ]}
            ]
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let selection = json!({
        "symbol": "INFY", "revision": upload["revision"],
        "sessionDate": "2026-11-23", "endSessionDate": "2026-11-30"
    });
    let payload = json!({"fastPeriod": 1, "slowPeriod": 2, "selection": selection});
    let response = client.post(&base).json(&payload).send().await?;
    let status = response.status();
    let started: Value = response.json().await?;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["totalSteps"], 1875);
    assert_eq!(started["endSessionDate"], "2026-11-30");
    assert_eq!(started["calendarId"], "nse-cm-2026-11-23-to-30-v1");
    assert_eq!(started["observedCount"], 7);
    let id = started["id"].as_i64().context("missing run ID")?;
    let first: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "step", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["cursor"], 1);
    for (change, restore) in [
        (
            "UPDATE replay_runs SET calendar_id = 'different-calendar'",
            "UPDATE replay_runs SET calendar_id = 'nse-cm-2026-11-23-to-30-v1'",
        ),
        (
            "UPDATE replay_runs SET session_windows = jsonb_set(session_windows, '{0,end}', '1795427940')",
            "UPDATE replay_runs SET session_windows = jsonb_set(session_windows, '{0,end}', '1795428000')",
        ),
    ] {
        sqlx::query(change).execute(&pool).await?;
        let rejected = client
            .post(format!("{base}/{id}/advance"))
            .json(&json!({"action": "finish", "expectedCursor": 1}))
            .send()
            .await?;
        assert_eq!(rejected.status(), StatusCode::CONFLICT);
        sqlx::query(restore).execute(&pool).await?;
    }
    drop(app);
    let (_app, client, base, _) = start_app(&pool).await?;
    let completed: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 1}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let frames = completed["frames"]
        .as_array()
        .context("missing replay frames")?;
    assert_eq!(frames.len(), 1875);
    assert_eq!(frames[0], first["frames"][0]);
    assert_eq!(frames[374]["time"], 1795428000); // Monday 23 Nov, 15:30 IST
    assert_eq!(frames[375]["time"], 1795578360); // Wednesday 25 Nov, 09:16 IST
    assert_eq!(frames[1127]["events"][1]["status"], "missingOpen");
    assert_eq!(frames[1499]["time"], 1795773600); // Friday 15:30 IST
    assert_eq!(frames[1499]["events"][1]["status"], "queued");
    assert_eq!(frames[1499]["spendableCashPaise"], 989000);
    assert_eq!(frames[1500]["time"], 1796010360); // Monday 09:16 IST
    assert!(frames[1500]["candle"].is_null());
    assert_eq!(frames[1500]["events"][1]["type"], "openingMissed");
    assert_eq!(
        frames[1501]["events"][1]["type"], "fill",
        "{}",
        frames[1501]
    );
    assert_eq!(frames[1501]["events"][1]["executionCandleTime"], 1796010360);
    assert_eq!(frames[1501]["events"][1]["pricePaise"], 15000);
    assert_eq!(frames[1501]["shares"], 1);
    assert_eq!(frames[1874]["shares"], 0);
    assert_eq!(frames[1874]["equityPaise"], 1003000);
    let reopened: Value = client
        .get(format!("{base}/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reopened, completed);
    let equivalent: Value = client
        .post(&base)
        .json(&payload)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let equivalent_id = equivalent["id"].as_i64().context("missing second run ID")?;
    let equivalent: Value = client
        .post(format!("{base}/{equivalent_id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(equivalent["frames"], completed["frames"]);
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn costed_stock_pool_reopens_with_pending_orders_and_matches_uninterrupted_finish(
    pool: PgPool,
) -> anyhow::Result<()> {
    let (app, client, base, _) = start_app(&pool).await?;
    let upload_url = format!(
        "{}/market-data/snapshots",
        base.trim_end_matches("/replays")
    );
    let candle = |iso: &str, open: i64, close: i64| {
        let time = chrono::DateTime::parse_from_rfc3339(iso)
            .unwrap()
            .timestamp();
        json!({"time": time, "open": open, "close": close, "high": open.max(close),
               "low": open.min(close), "volume": 100})
    };
    let mut stocks = Vec::new();
    for (symbol, prices, opening, marks) in [
        ("TCS", [4900, 4800, 5000], "09:15", [5000, 5300]),
        ("INFY", [4800, 4700, 4900], "09:16", [6500, 6200]),
    ] {
        let upload: Value = client
            .post(&upload_url)
            .json(&json!({
                "symbol": symbol, "venue": "NSE", "interval": "1m", "source": "pool-fixture",
                "adjustmentPolicy": "raw", "sessionKind": "regular",
                "instrument": {"tickSize": 0.05, "lotSize": 1},
                "sessions": [
                    {"sessionDate": "2026-11-27", "candles": [
                        candle("2026-11-27T15:27:00+05:30", prices[0], prices[0]),
                        candle("2026-11-27T15:28:00+05:30", prices[0], prices[1]),
                        candle("2026-11-27T15:29:00+05:30", prices[1], prices[2])
                    ]},
                    {"sessionDate": "2026-11-30", "candles": [
                        candle(&format!("2026-11-30T{opening}:00+05:30"), marks[0], marks[1])
                    ]}
                ]
            }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        stocks.push(json!({"symbol": symbol, "revision": upload["revision"]}));
    }
    let cost_profile: Value = client
        .post(format!("{base}/cost-profiles"))
        .json(&json!({"name": "Overnight pool fixture", "chargePaise": 16, "slippagePaise": 5}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let zero_cost_payload = json!({"fastPeriod": 1, "slowPeriod": 2, "pool": {
        "sessionDate": "2026-11-27", "endSessionDate": "2026-11-30", "stocks": stocks
    }});
    let mut payload = zero_cost_payload.clone();
    payload["costProfileId"] = cost_profile["id"].clone();
    let reference: Value = client
        .post(&base)
        .json(&payload)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let reference_id = reference["id"]
        .as_i64()
        .context("missing reference run ID")?;
    let uninterrupted: Value = client
        .post(format!("{base}/{reference_id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let response = client.post(&base).json(&payload).send().await?;
    let status = response.status();
    let started: Value = response.json().await?;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["totalSteps"], 750);
    assert_eq!(started["costProfile"], cost_profile);
    for i in 0..2 {
        assert_eq!(started["stockPool"][i]["symbol"], stocks[i]["symbol"]);
        assert_eq!(started["stockPool"][i]["revision"], stocks[i]["revision"]);
        assert_eq!(started["stockPool"][i]["observedCount"], 4);
    }
    let id = started["id"].as_i64().context("missing run ID")?;
    let engine_version: i16 =
        sqlx::query_scalar("SELECT engine_version FROM replay_runs WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(engine_version, 5);
    let first: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "step", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["cursor"], 1);

    let change_second_stock = |operator| {
        format!(
            "UPDATE historical_candles candle SET volume = volume {operator} 1
         FROM snapshot_revisions revision
         WHERE candle.snapshot_revision_id = revision.id
           AND revision.content_hash = decode($1, 'hex')
           AND candle.starts_at = '2026-11-30 03:46:00+00'"
        )
    };
    let second_revision = stocks[1]["revision"]
        .as_str()
        .context("missing second revision")?;
    let changed = sqlx::query(&change_second_stock('+'))
        .bind(second_revision)
        .execute(&pool)
        .await?;
    assert_eq!(changed.rows_affected(), 1);
    let blocked: Value = client
        .get(format!("{base}/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(blocked["frames"], first["frames"]);
    assert!(
        blocked["resumeIssue"]
            .as_str()
            .unwrap_or_default()
            .contains("changed")
    );
    let refused = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 1}))
        .send()
        .await?;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    sqlx::query(&change_second_stock('-'))
        .bind(second_revision)
        .execute(&pool)
        .await?;

    // Seed the uneventful prefix from the uninterrupted run. Step the Friday close
    // through the API so the worker checks that prefix and commits both intents.
    let mut transaction = pool.begin().await?;
    sqlx::query(
        "INSERT INTO replay_steps (run_id, step_number, frame)
         SELECT $1, step_number, frame FROM replay_steps
         WHERE run_id = $2 AND step_number BETWEEN 2 AND 374",
    )
    .bind(id)
    .bind(reference_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("UPDATE replay_runs SET cursor = 374 WHERE id = $1")
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    let overnight: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "step", "expectedCursor": 374}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(overnight["cursor"], 375);
    // Two buy intents reserve ₹5,000 and ₹4,900, each with 5 paise of slippage and 16 paise of charges.
    assert_eq!(overnight["cashPaise"], 1_000_000);
    assert_eq!(overnight["spendableCashPaise"], 9_958);
    let queued = overnight["frames"][374]["stockPool"]["events"]
        .as_array()
        .context("missing overnight pool events")?;
    let pending_order_id = |symbol| -> anyhow::Result<&str> {
        queued
            .iter()
            .find(|event| event["symbol"] == symbol && event["status"] == "queued")
            .and_then(|event| event["orderId"].as_str())
            .context("missing queued buy order ID")
    };
    let tcs_order_id = pending_order_id("TCS")?;
    let infy_order_id = pending_order_id("INFY")?;
    assert_ne!(tcs_order_id, infy_order_id);

    drop(app);
    let (_app, client, base, _) = start_app(&pool).await?;
    let reopened: Value = client
        .get(format!("{base}/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reopened, overnight);
    let opened: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "step", "expectedCursor": 375}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(opened["cursor"], 376);
    let opening_prefix = opened["frames"]
        .as_array()
        .context("missing opening frames")?;
    assert_eq!(
        opening_prefix[..375],
        overnight["frames"].as_array().unwrap()[..]
    );
    let open = &opening_prefix[375];
    assert_eq!(open["stockPool"]["stocks"][0]["shares"], 1);
    assert_eq!(open["cashPaise"], 499_979);
    assert_eq!(open["spendableCashPaise"], 499_979);
    assert_eq!(open["stockPool"]["stocks"][1]["shares"], 0);
    let opening_events = open["stockPool"]["events"].as_array().unwrap();
    assert!(opening_events.iter().any(|event| event["symbol"] == "TCS"
        && event["type"] == "fill"
        && event["orderId"] == tcs_order_id
        && event["pricePaise"] == 500_005
        && event["chargesPaise"] == 16));
    assert!(opening_events.iter().any(|event| event["symbol"] == "INFY"
        && event["type"] == "openingMissed"
        && event["orderId"] == infy_order_id));
    assert!(opening_events.iter().any(|event| event["symbol"] == "INFY"
        && event["status"] == "insufficientCash"
        && event["orderId"] == infy_order_id));
    let finished: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 376}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        finished["frames"].as_array().unwrap()[..376],
        opening_prefix[..]
    );
    assert!(
        finished["frames"][749]["stockPool"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["symbol"] == "TCS"
                && event["cutoff"] == true
                && event["pricePaise"] == 529_995
                && event["chargesPaise"] == 16)
    );
    assert_eq!(finished["cashPaise"], 1_029_958);
    assert_eq!(finished["spendableCashPaise"], 1_029_958);
    assert_eq!(finished["equityPaise"], 1_029_958);
    let completed: Value = client
        .get(format!("{base}/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(completed, finished);

    assert_eq!(uninterrupted["frames"], finished["frames"]);
    for field in [
        "cashPaise",
        "spendableCashPaise",
        "equityPaise",
        "shares",
        "costProfile",
    ] {
        assert_eq!(uninterrupted[field], finished[field], "{field}");
    }

    let legacy: Value = client
        .post(&base)
        .json(&zero_cost_payload)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let legacy_id = legacy["id"].as_i64().context("missing legacy run ID")?;
    sqlx::query("UPDATE replay_runs SET engine_version = 3 WHERE id = $1")
        .bind(legacy_id)
        .execute(&pool)
        .await?;
    let legacy_finished: Value = client
        .post(format!("{base}/{legacy_id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(
        legacy_finished["frames"][376]["stockPool"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["symbol"] == "INFY" && event["status"] == "insufficientCash")
    );
    assert_eq!(legacy_finished["equityPaise"], 1_030_000);
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn stock_pool_replays_the_shared_sessions_of_differently_bounded_calendars(
    pool: PgPool,
) -> anyhow::Result<()> {
    let (app, client, base, _) = start_app(&pool).await?;
    let upload_url = format!(
        "{}/market-data/snapshots",
        base.trim_end_matches("/replays")
    );
    let friday = json!({"sessionDate": "2026-11-27", "candles": [
        {"time": 1795751100, "open": 100, "high": 100, "low": 100, "close": 100, "volume": 100}
    ]});
    let monday = json!({"sessionDate": "2026-11-30", "candles": [
        {"time": 1796010300, "open": 110, "high": 110, "low": 110, "close": 110, "volume": 100}
    ]});
    let mut stocks = Vec::new();
    for (symbol, source, extra_session) in [
        ("INFY", "calendar-a", Some(("2026-11-26", false))),
        ("TCS", "calendar-b", None),
        ("TCS", "calendar-c", Some(("2026-11-28", true))),
    ] {
        let mut days = vec![
            json!({"sessionDate": "2026-11-27", "kind": "regular"}),
            json!({"sessionDate": "2026-11-28", "kind": "closed"}),
            json!({"sessionDate": "2026-11-29", "kind": "closed"}),
            json!({"sessionDate": "2026-11-30", "kind": "regular"}),
        ];
        let mut sessions = vec![friday.clone(), monday.clone()];
        if let Some((date, inside_range)) = extra_session {
            let index = usize::from(inside_range);
            sessions.insert(index, json!({"sessionDate": date, "candles": []}));
            if inside_range {
                days[index]["kind"] = json!("regular");
            } else {
                days.insert(index, json!({"sessionDate": date, "kind": "regular"}));
            }
        }
        let response = client
            .post(&upload_url)
            .json(&json!({
                "symbol": symbol, "venue": "NSE", "interval": "1m", "source": "pool-fixture",
                "adjustmentPolicy": "raw", "sessionKind": "regular",
                "instrument": {"tickSize": 0.05, "lotSize": 1},
                "sessions": sessions, "calendar": {"source": source, "days": days}
            }))
            .send()
            .await?;
        let status = response.status();
        let uploaded: Value = response.json().await?;
        assert_eq!(status, StatusCode::CREATED, "{uploaded}");
        stocks.push(json!({"symbol": symbol, "revision": uploaded["revision"]}));
    }
    let mismatch = client
        .post(&base)
        .json(&json!({"fastPeriod": 1, "slowPeriod": 2, "pool": {
            "sessionDate": "2026-11-27", "endSessionDate": "2026-11-30",
            "stocks": [stocks[0], stocks[2]]
        }}))
        .send()
        .await?;
    assert_eq!(mismatch.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mismatch: Value = mismatch.json().await?;
    assert!(
        mismatch["error"]
            .as_str()
            .unwrap_or_default()
            .contains("session windows")
    );

    let payload = json!({"fastPeriod": 1, "slowPeriod": 2, "pool": {
        "sessionDate": "2026-11-27", "endSessionDate": "2026-11-30", "stocks": stocks[..2]
    }});
    let response = client.post(&base).json(&payload).send().await?;
    let status = response.status();
    let started: Value = response.json().await?;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["totalSteps"], 750);
    let id = started["id"].as_i64().context("missing run ID")?;

    let change_calendar_id = "UPDATE snapshot_ranges ranges SET calendar_id = $2
        FROM snapshot_revisions revision
        WHERE ranges.snapshot_revision_id = revision.id
          AND revision.content_hash = decode($1, 'hex')";
    let secondary_revision = stocks[1]["revision"]
        .as_str()
        .context("missing TCS revision")?;
    let secondary_calendar_id: String = sqlx::query_scalar(
        "SELECT ranges.calendar_id FROM snapshot_ranges ranges
         JOIN snapshot_revisions revision ON ranges.snapshot_revision_id = revision.id
         WHERE revision.content_hash = decode($1, 'hex')",
    )
    .bind(secondary_revision)
    .fetch_one(&pool)
    .await?;
    sqlx::query(change_calendar_id)
        .bind(secondary_revision)
        .bind("changed-calendar")
        .execute(&pool)
        .await?;
    let refused = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 0}))
        .send()
        .await?;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    sqlx::query(change_calendar_id)
        .bind(secondary_revision)
        .bind(secondary_calendar_id)
        .execute(&pool)
        .await?;

    drop(app);
    let (_app, client, base, _) = start_app(&pool).await?;
    let reopened: Value = client
        .get(format!("{base}/{id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(reopened, started);
    let completed: Value = client
        .post(format!("{base}/{id}/advance"))
        .json(&json!({"action": "finish", "expectedCursor": 0}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(completed["cursor"], 750);
    assert_eq!(
        completed["frames"][0]["stockPool"]["stocks"][1]["candle"]["closePaise"],
        10_000
    );
    assert_eq!(
        completed["frames"][375]["stockPool"]["stocks"][1]["candle"]["closePaise"],
        11_000
    );
    let regular: Value = client
        .post(format!(
            "{}/market-data/snapshots",
            base.trim_end_matches("/replays")
        ))
        .json(&json!({
            "symbol": "TCS", "venue": "NSE", "interval": "1m", "source": "pool-fixture",
            "adjustmentPolicy": "raw", "sessionKind": "regular",
            "instrument": {"tickSize": 0.05, "lotSize": 1},
            "sessionDate": "2026-11-27", "candles": friday["candles"]
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let single_session: Value = client
        .post(&base)
        .json(&json!({"fastPeriod": 1, "slowPeriod": 2, "pool": {
            "sessionDate": "2026-11-27",
            "stocks": [{"symbol": "TCS", "revision": regular["revision"]}, stocks[0]]
        }}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(single_session["totalSteps"], 375);
    assert!(single_session["resumeIssue"].is_null());
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn saved_replay_pins_the_selected_cost_profile_and_commits_costed_fills(
    pool: PgPool,
) -> anyhow::Result<()> {
    seed_cost_profile_candles(&pool).await?;

    let (_app, client, base, _) = start_app(&pool).await?;
    let profiles = format!("{base}/cost-profiles");
    let profile = |name, charge| {
        client.post(&profiles).json(&json!({
            "name": name, "chargePaise": charge, "slippagePaise": 5,
        }))
    };
    let original: Value = profile("Small order", 16)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut draft = json!({
        "fastPeriod": 1, "slowPeriod": 2, "costProfileId": 9999,
        "selection": { "symbol": "INFY", "sessionDate": "2025-09-15", "revision": "a1".repeat(32) }
    });
    assert_eq!(
        client.post(&base).json(&draft).send().await?.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let incompatible: Value = profile("Too expensive", 1_000_000)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    draft["costProfileId"] = incompatible["id"].clone();
    let rejected = client.post(&base).json(&draft).send().await?;
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        rejected.json::<Value>().await?["error"]
            .as_str()
            .unwrap()
            .contains("sale proceeds")
    );

    draft["costProfileId"] = original["id"].clone();
    let ready: Value = client
        .post(&base)
        .json(&draft)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(ready["costProfile"], original);
    let endpoint = format!("{base}/{}/advance", ready["id"]);
    let advance = |action, cursor| {
        client.post(&endpoint).json(&json!({
            "action": action, "expectedCursor": cursor,
        }))
    };
    let step: Value = advance("step", 0)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let replacement: Value = profile("Higher charge", 40)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    draft["costProfileId"] = replacement["id"].clone();
    assert_eq!(
        client.post(&base).json(&draft).send().await?.status(),
        StatusCode::CONFLICT
    );
    let result: Value = advance("finish", 1)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(result["costProfile"], original);
    assert_eq!(result["frames"][0], step["frames"][0]);
    assert_eq!(result["cashPaise"], 1_001_958);
    let fills: Vec<_> = result["frames"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|frame| {
            frame["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|event| event["type"] == "fill")
        })
        .collect();
    assert_eq!(fills.len(), 2);
    assert_eq!(fills[0]["pricePaise"], 12_005);
    assert_eq!(fills[1]["pricePaise"], 13_995);
    assert!(
        fills
            .iter()
            .all(|fill| fill["chargesPaise"] == 16 && fill["slippagePaise"] == 5)
    );
    let history: Value = client
        .get(format!("{base}/history"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(history[0]["costProfile"], original);
    let listed: Vec<Value> = client
        .get(&profiles)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(listed.contains(&original) && listed.contains(&replacement));
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn broker_profiles_are_available_and_pinned_on_saved_replays(
    pool: PgPool,
) -> anyhow::Result<()> {
    seed_cost_profile_candles(&pool).await?;
    let (_app, client, base, _) = start_app(&pool).await?;
    let profiles = format!("{base}/cost-profiles");
    let listed: Vec<Value> = client
        .get(&profiles)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut draft = json!({
        "fastPeriod": 1, "slowPeriod": 2,
        "selection": { "symbol": "INFY", "sessionDate": "2025-09-15", "revision": "a1".repeat(32) }
    });
    let zerodha = listed
        .iter()
        .find(|profile| profile["model"] == "zerodha-nse-cash-v1")
        .context("Zerodha must be available without creating a profile")?;
    assert_eq!(zerodha["id"], -1);
    assert_eq!(zerodha["broker"]["type"], "zerodhaNseCashV1");
    let groww = listed
        .iter()
        .find(|profile| profile["model"] == "groww-nse-cash-v1")
        .context("Groww must be available without creating a profile")?;
    assert_eq!(groww["id"], -2);
    assert_eq!(groww["broker"]["type"], "growwNseCashV1");

    let custom: Value = client
        .post(&profiles)
        .json(&json!({
            "name": "Side-specific", "buyChargePaise": 20, "sellChargePaise": 50,
            "slippagePaise": 5
        }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(custom["model"], "custom-side-charge-v1");
    assert_eq!(
        custom["broker"],
        json!({
            "type": "custom", "buyChargePaise": 20, "sellChargePaise": 50
        })
    );
    for invalid in [
        json!({"name": "Mixed", "chargePaise": 10, "buyChargePaise": 20, "sellChargePaise": 50, "slippagePaise": 5}),
        json!({"name": "Missing sell", "buyChargePaise": 20, "slippagePaise": 5}),
        json!({"name": "All zero", "buyChargePaise": 0, "sellChargePaise": 0, "slippagePaise": 0}),
        json!({"name": "Too high", "buyChargePaise": 0, "sellChargePaise": 1_000_001, "slippagePaise": 0}),
    ] {
        assert_eq!(
            client.post(&profiles).json(&invalid).send().await?.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    for (profile, expected_cash) in [
        (&custom, 1_001_920),
        (zerodha, 1_001_989),
        (groww, 1_001_232),
    ] {
        draft["costProfileId"] = profile["id"].clone();
        let run: Value = client
            .post(&base)
            .json(&draft)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(run["costProfile"], *profile);
        assert_eq!(run["engineVersion"], 6);
        let endpoint = format!("{base}/{}/advance", run["id"]);
        let step: Value = client
            .post(&endpoint)
            .json(&json!({"action": "step", "expectedCursor": 0}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(step["costProfile"], *profile);
        if profile == &custom {
            // Simulate removing a saved profile. The committed run owns its broker parameters.
            sqlx::query("DELETE FROM replay_cost_profiles WHERE id = $1")
                .bind(profile["id"].as_i64().context("missing saved profile ID")?)
                .execute(&pool)
                .await?;
            let resumed: Value = client
                .post(&base)
                .json(&draft)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(resumed["id"], run["id"]);
            assert_eq!(resumed["costProfile"], *profile);
        }
        let finished: Value = client
            .post(&endpoint)
            .json(&json!({"action": "finish", "expectedCursor": 1}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(finished["costProfile"], *profile);
        assert_eq!(finished["frames"][0], step["frames"][0]);
        assert_eq!(finished["cashPaise"], expected_cash);
        if profile == groww {
            let fills = finished["frames"]
                .as_array()
                .context("missing frames")?
                .iter()
                .filter_map(|frame| frame["events"].as_array())
                .flatten()
                .filter(|event| event["type"] == "fill")
                .collect::<Vec<_>>();
            assert_eq!(fills.len(), 2);
            assert_eq!(fills[0]["chargeBreakdown"]["brokeragePaise"], 300);
            assert_eq!(fills[1]["chargeBreakdown"]["brokeragePaise"], 350);
            assert_eq!(fills[1]["chargeBreakdown"]["ipftPaise"], 0);
            assert_eq!(fills[1]["chargeBreakdown"]["dpPaise"], 0);
        }
    }
    Ok(())
}

async fn seed_cost_profile_candles(pool: &PgPool) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
            VALUES (1, 'INFY', 'equity', 'INR', 0.05, 1);
         INSERT INTO data_sources (code) VALUES ('saved-fixture');
         INSERT INTO candle_series (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
            VALUES (1, 1, '1m', 'unadjusted', 2, 0);
         INSERT INTO snapshot_revisions (content_hash) VALUES (decode(repeat('a1', 32), 'hex'));
         INSERT INTO snapshot_series
            VALUES (1, 1, '2025-09-15T03:45:00Z', '2025-09-15T10:00:00Z');
         INSERT INTO historical_candles VALUES
            (1, 1, '2025-09-15T03:45:00Z', 10000, 10000, 10000, 10000, 100),
            (1, 1, '2025-09-15T03:46:00Z', 10000, 10000, 9000, 9000, 100),
            (1, 1, '2025-09-15T03:47:00Z', 9000, 11000, 9000, 11000, 100),
            (1, 1, '2025-09-15T03:48:00Z', 12000, 14000, 12000, 14000, 100);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[sqlx::test]
#[ignore = "requires DATABASE_URL for a disposable TimescaleDB instance"]
async fn replay_preserves_committed_frames_when_its_selected_worker_is_unavailable(
    pool: PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO venues (code) VALUES ('NSE');
         INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
            VALUES (1, 'INFY', 'equity', 'INR', 0.05, 1);
         INSERT INTO data_sources (code) VALUES ('saved-fixture');
         INSERT INTO candle_series (instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale)
            VALUES (1, 1, '1m', 'unadjusted', 6, 0);
         INSERT INTO snapshot_revisions (content_hash) VALUES (decode(repeat('a1', 32), 'hex'));
         INSERT INTO snapshot_series
            VALUES (1, 1, '2025-09-15T03:45:00Z', '2025-09-15T10:00:00Z');
         INSERT INTO historical_candles
            VALUES (1, 1, '2025-09-15T03:45:00Z', 125000000, 125000000, 125000000, 125000000, 100),
                   (1, 1, '2025-09-15T03:47:00Z', 125000000, 125000000, 125000000, 125000000, 100);",
    )
    .execute(&pool)
    .await?;

    let (mut app, client, base, _) = start_app(&pool).await?;
    let builds: Vec<Value> = client
        .get(format!("{base}/compiled-builds"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let build = &builds[0];
    assert_eq!(build["strategyVersion"], "infosys-sma-cross-v1");
    assert_eq!(build["runtime"], "nautilus-0.69.0");
    assert_eq!(build["protocol"], 1);
    assert!(build["target"].is_string());
    assert!(
        build["toolchain"]
            .as_str()
            .is_some_and(|s| s.starts_with("rustc "))
    );
    let checksum = build["workerChecksum"]
        .as_str()
        .context("worker checksum")?;
    assert_eq!(checksum.len(), 64);
    let mut draft = json!({
        "fastPeriod": 1, "slowPeriod": 2, "strategyVersion": build["strategyVersion"],
        "workerChecksum": "0".repeat(64),
        "selection": { "symbol": "INFY", "sessionDate": "2025-09-15", "revision": "a1".repeat(32) }
    });
    assert_eq!(
        client.post(&base).json(&draft).send().await?.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    draft["workerChecksum"] = json!(checksum);
    let ready: Value = client
        .post(&base)
        .json(&draft)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(&ready["compiledBuild"], build);
    let detail = format!("{base}/{}", ready["id"]);
    let advance = |cursor| {
        client.post(format!("{detail}/advance")).json(&json!({
            "action": "step", "expectedCursor": cursor,
        }))
    };
    let committed: Value = advance(0).send().await?.error_for_status()?.json().await?;
    assert_eq!(committed["cursor"], 1);
    app.kill().await?;
    let directory =
        std::env::temp_dir().join(format!("trend-buddy-worker-fixture-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let fixture = Fixture(directory);
    let replacement = fixture.0.join("trend-buddy");
    std::fs::copy(env!("CARGO_BIN_EXE_trend-buddy"), &replacement)?;
    {
        use std::io::Write;
        // A deployment with a distinguishable checksum and identical replay behavior.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&replacement)?
            .write_all(b"ticket 19 replacement deployment")?;
    }
    let (_app, client, base, history) = start_app_from(&pool, &replacement).await?;
    let builds: Vec<Value> = client
        .get(format!("{base}/compiled-builds"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_ne!(builds[0]["workerChecksum"], checksum);
    assert_eq!(history[0]["compiledBuild"], *build);
    let detail = format!("{base}/{}", ready["id"]);
    let advance = |cursor| {
        client.post(format!("{detail}/advance")).json(&json!({
            "action": "step", "expectedCursor": cursor,
        }))
    };
    let recovered: Value = advance(1).send().await?.error_for_status()?.json().await?;
    assert_eq!(recovered["cursor"], 2);
    assert_eq!(recovered["frames"][0], committed["frames"][0]);
    assert_eq!(recovered["compiledBuild"], *build);
    sqlx::query(
        "UPDATE replay_runs SET compiled_build = jsonb_set(compiled_build, '{protocol}', '9')",
    )
    .execute(&pool)
    .await?;
    let blocked = advance(2).send().await?;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    assert!(
        blocked.json::<Value>().await?["error"]
            .as_str()
            .context("compatibility issue")?
            .contains("incompatible")
    );
    sqlx::query(
        "UPDATE replay_runs SET compiled_build = jsonb_set(compiled_build, '{protocol}', '1')",
    )
    .execute(&pool)
    .await?;
    for (mutation, message) in [
        (
            "UPDATE replay_worker_artifacts SET executable = set_byte(executable, 0, 0) WHERE checksum = $1",
            "checksum",
        ),
        (
            "DELETE FROM replay_worker_artifacts WHERE checksum = $1",
            "missing",
        ),
    ] {
        sqlx::query(mutation).bind(checksum).execute(&pool).await?;
        let saved: Value = client
            .get(&detail)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(saved["frames"], recovered["frames"]);
        assert_eq!(saved["compiledBuild"], ready["compiledBuild"]);
        assert!(
            saved["resumeIssue"]
                .as_str()
                .context("resume issue")?
                .contains(message)
        );
        let blocked = advance(2).send().await?;
        assert_eq!(blocked.status(), StatusCode::CONFLICT);
        assert_eq!(
            blocked.json::<Value>().await?["error"],
            saved["resumeIssue"]
        );
    }
    Ok(())
}

async fn start_app(
    pool: &PgPool,
) -> anyhow::Result<(tokio::process::Child, Client, String, Value)> {
    start_app_from(
        pool,
        std::path::Path::new(env!("CARGO_BIN_EXE_trend-buddy")),
    )
    .await
}

async fn start_app_from(
    pool: &PgPool,
    executable: &std::path::Path,
) -> anyhow::Result<(tokio::process::Child, Client, String, Value)> {
    let reservation = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = reservation.local_addr()?.port();
    drop(reservation);
    let mut app = Command::new(executable)
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .env("PORT", port.to_string())
        .env("BIND_HOST", "127.0.0.1")
        .env_remove("APP_PUBLIC_ORIGIN")
        .env_remove("GITHUB_CLIENT_ID")
        .env_remove("GITHUB_CLIENT_SECRET")
        .env_remove("GITHUB_ALLOWED_USER_ID")
        .kill_on_drop(true)
        .spawn()?;
    let client = Client::builder().timeout(Duration::from_secs(15)).build()?;
    let base = format!("http://127.0.0.1:{port}/api/replays");
    let history: Value = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            ensure!(app.try_wait()?.is_none(), "Replay server exited");
            if let Ok(response) = client.get(format!("{base}/history")).send().await {
                return Ok::<Value, anyhow::Error>(response.error_for_status()?.json().await?);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await??;
    Ok((app, client, base, history))
}
