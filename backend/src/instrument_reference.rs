use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Serialize, sqlx::FromRow)]
struct Listing {
    exchange: String,
    symbol: String,
    isin: Option<String>,
}

#[derive(Deserialize, Serialize, sqlx::FromRow)]
struct Classification {
    asset: Option<String>,
    cap: Option<String>,
    sector: Option<String>,
}

#[derive(Deserialize)]
struct Resolution {
    isin: Option<String>,
    #[serde(flatten)]
    classification: Classification,
}

#[derive(Serialize)]
pub(crate) struct Classifications {
    instruments: BTreeMap<String, Classification>,
    symbols: BTreeMap<String, String>,
}

pub(crate) async fn classifications(
    State(pool): State<PgPool>,
) -> Result<Json<Classifications>, StatusCode> {
    let instruments = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<String>)>(
        "SELECT isin, asset, cap, sector FROM instrument_classifications WHERE asset IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let symbols = sqlx::query_as::<_, (String, String)>(
        "SELECT exchange || ':' || symbol, isin FROM instrument_symbols WHERE isin IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(Classifications {
        instruments: instruments
            .into_iter()
            .map(|(isin, asset, cap, sector)| (isin, Classification { asset, cap, sector }))
            .collect(),
        symbols: symbols.into_iter().collect(),
    }))
}

pub(crate) fn start(pool: PgPool) {
    tokio::spawn(async move {
        loop {
            if let Err(error) = refresh(&pool).await {
                eprintln!("Instrument classification refresh failed: {error:#}");
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

async fn refresh(pool: &PgPool) -> Result<()> {
    // Lease a batch so concurrent workers do not perform the same lookup.
    let pending = sqlx::query_as::<_, Listing>(
        "WITH pending AS (
             SELECT exchange, symbol FROM instrument_symbols
             WHERE next_lookup_at <= now()
               AND NOT EXISTS (
                   SELECT 1 FROM instrument_classifications AS known
                   WHERE known.isin = instrument_symbols.isin
                     AND (known.asset IN ('fund', 'debt', 'cash')
                          OR (known.cap IS NOT NULL AND known.sector IS NOT NULL))
               )
             ORDER BY next_lookup_at, exchange, symbol LIMIT 100 FOR UPDATE SKIP LOCKED
         )
         UPDATE instrument_symbols AS listing
         SET next_lookup_at = now() + interval '15 minutes'
         FROM pending
         WHERE listing.exchange = pending.exchange AND listing.symbol = pending.symbol
         RETURNING listing.exchange, listing.symbol, listing.isin",
    )
    .fetch_all(pool)
    .await?;
    if pending.is_empty() {
        return Ok(());
    }
    let resolved = tokio::time::timeout(Duration::from_secs(155), fetch(&pending)).await??;
    ensure!(
        resolved.len() == pending.len(),
        "Invalid instrument reference response"
    );
    for (listing, resolution) in pending.into_iter().zip(resolved) {
        save(pool, listing, resolution).await?;
    }
    Ok(())
}

async fn fetch(pending: &[Listing]) -> Result<Vec<Resolution>> {
    let mut worker = Command::new("python3")
        .args(["-c", include_str!("instrument_reference.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Could not start instrument reference reader")?;
    worker
        .stdin
        .take()
        .context("Missing reference reader input")?
        .write_all(&serde_json::to_vec(pending)?)
        .await?;
    let output = worker.wait_with_output().await?;
    ensure!(
        output.status.success(),
        "Instrument reference reader failed"
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

async fn save(pool: &PgPool, listing: Listing, resolution: Resolution) -> Result<()> {
    let mut transaction = pool.begin().await?;
    if let Some(isin) = &resolution.isin {
        let accepted = sqlx::query(
            "UPDATE instrument_symbols SET isin = $4
             WHERE exchange = $1 AND symbol = $2 AND isin IS NOT DISTINCT FROM $3",
        )
        .bind(&listing.exchange)
        .bind(&listing.symbol)
        .bind(&listing.isin)
        .bind(isin)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if accepted == 0 {
            return Ok(());
        }
        let data = resolution.classification;
        sqlx::query(
            "INSERT INTO instrument_classifications (isin, asset, cap, sector)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (isin) DO UPDATE SET
                 asset = coalesce(EXCLUDED.asset, instrument_classifications.asset),
                 cap = coalesce(EXCLUDED.cap, instrument_classifications.cap),
                 sector = coalesce(EXCLUDED.sector, instrument_classifications.sector),
                 updated_at = now()
             WHERE EXCLUDED.asset IS NOT NULL OR EXCLUDED.cap IS NOT NULL OR EXCLUDED.sector IS NOT NULL",
        )
        .bind(isin).bind(data.asset).bind(data.cap).bind(data.sector)
        .execute(&mut *transaction).await?;
        sqlx::query(
            "UPDATE instrument_symbols SET next_lookup_at =
                CASE WHEN classification.asset IN ('fund', 'debt', 'cash')
                          OR (classification.cap IS NOT NULL AND classification.sector IS NOT NULL)
                     THEN 'infinity'::timestamptz ELSE now() + interval '1 day' END
             FROM instrument_classifications AS classification
             WHERE exchange = $1 AND symbol = $2 AND classification.isin = $3",
        )
        .bind(&listing.exchange)
        .bind(&listing.symbol)
        .bind(isin)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[sqlx::test]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn discovers_symbols_and_shares_classification_by_isin(pool: PgPool) {
        sqlx::raw_sql(
            "INSERT INTO venues (code) VALUES ('NSE');
             INSERT INTO instruments (venue_id, symbol, asset_class, currency, tick_size, lot_size)
             SELECT id, 'INFY', 'equity', 'INR', 0.05, 1 FROM venues WHERE code = 'NSE';
             INSERT INTO broker_portfolio_snapshots (broker, broker_account, fetched_at, holdings)
             VALUES ('zerodha', 'fixture', now(),
                     '[{\"exchange\":\"BSE\",\"symbol\":\"INFY\",\"isin\":\"INE009A01021\"}]');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let before = classifications(State(pool.clone())).await.unwrap().0;
        assert!(!before.symbols.contains_key("NSE:INFY"));
        assert_eq!(before.symbols["BSE:INFY"], "INE009A01021");

        let nse = sqlx::query_as::<_, Listing>(
            "SELECT exchange, symbol, isin FROM instrument_symbols WHERE exchange = 'NSE' AND symbol = 'INFY'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        save(
            &pool,
            nse,
            Resolution {
                isin: Some("INE009A01021".into()),
                classification: Classification {
                    asset: Some("equity".into()),
                    cap: Some("Large cap".into()),
                    sector: Some("Information Technology".into()),
                },
            },
        )
        .await
        .unwrap();

        let after = classifications(State(pool)).await.unwrap().0;
        assert_eq!(after.symbols["NSE:INFY"], after.symbols["BSE:INFY"]);
        assert_eq!(after.instruments.len(), 1);
        assert_eq!(
            after.instruments["INE009A01021"].cap.as_deref(),
            Some("Large cap")
        );
    }
}
