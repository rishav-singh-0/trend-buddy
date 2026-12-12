use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::DateTime;
use futures_util::{Stream, StreamExt, pin_mut, stream};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::sync::{Mutex, watch};

use crate::snapshot_import::{self, ApiError, PublishedSnapshot, RECORDED_POLICY, RECORDED_SOURCE};

const SYMBOL: &str = "INFY";
const INTERVAL: &str = "1m";
const STEP_DELAY: Duration = Duration::from_millis(350);
const MINUTE: i64 = 60;

#[derive(Clone)]
struct LiveFeed {
    pool: PgPool,
    run: watch::Sender<FeedRun>,
    start_or_capture: Arc<Mutex<()>>,
}

#[derive(Default)]
struct FeedRun {
    id: u64,
    running: bool,
    events: Vec<Update>,
    completed_series: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunAccepted {
    run_id: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CaptureRequest {
    run_id: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FeedEvent {
    run_id: u64,
    sequence: usize,
    #[serde(flatten)]
    update: Update,
}

#[derive(Clone, Copy, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Update {
    Started {
        symbol: &'static str,
        source: &'static str,
        interval: &'static str,
    },
    Candle {
        candle: ChartCandle,
        correction: bool,
    },
    Stale,
    Gap {
        first_missing_time: i64,
        last_missing_time: i64,
        missing_count: i64,
    },
    Complete,
    Error {
        message: &'static str,
    },
}

#[derive(Clone, Copy, Serialize)]
struct ChartCandle {
    time: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: i64,
}

// The adapter supplies completed candles with a source receipt timestamp and
// explicit stale notifications. Replay pacing is independent of candle time.
enum FeedInput {
    Closed(ClosedCandle),
    Stale,
}

#[derive(Clone, Copy)]
struct ClosedCandle {
    starts_at: i64,
    received_at: i64,
    open_price: i64,
    high_price: i64,
    low_price: i64,
    close_price: i64,
    volume: i64,
}

impl ClosedCandle {
    fn chart_candle(self) -> ChartCandle {
        ChartCandle {
            time: self.starts_at,
            open: self.open_price as f64 / 100.0,
            high: self.high_price as f64 / 100.0,
            low: self.low_price as f64 / 100.0,
            close: self.close_price as f64 / 100.0,
            volume: self.volume,
        }
    }
}

// Synthetic INFY minutes from 09:15 IST on 2 January 2026. The first minute is
// corrected, an older copy arrives late, and 09:17 is absent.
const FIRST_MINUTE: i64 = 1_767_325_500;
const RECORDING_END: i64 = FIRST_MINUTE + 5 * MINUTE;
const OPENING: ClosedCandle = ClosedCandle {
    starts_at: FIRST_MINUTE,
    received_at: FIRST_MINUTE + MINUTE,
    open_price: 162_000,
    high_price: 162_320,
    low_price: 161_975,
    close_price: 162_240,
    volume: 820,
};
const RECORDING: [FeedInput; 7] = [
    FeedInput::Closed(OPENING),
    FeedInput::Closed(ClosedCandle {
        starts_at: FIRST_MINUTE + MINUTE,
        received_at: FIRST_MINUTE + 2 * MINUTE,
        open_price: 162_240,
        high_price: 162_410,
        low_price: 162_210,
        close_price: 162_380,
        volume: 745,
    }),
    FeedInput::Closed(ClosedCandle {
        received_at: FIRST_MINUTE + 2 * MINUTE + 3,
        close_price: 162_180,
        volume: 870,
        ..OPENING
    }),
    FeedInput::Closed(OPENING),
    FeedInput::Stale,
    FeedInput::Closed(ClosedCandle {
        starts_at: FIRST_MINUTE + 3 * MINUTE,
        received_at: FIRST_MINUTE + 4 * MINUTE,
        open_price: 162_510,
        high_price: 162_775,
        low_price: 162_490,
        close_price: 162_740,
        volume: 1100,
    }),
    FeedInput::Closed(ClosedCandle {
        starts_at: FIRST_MINUTE + 4 * MINUTE,
        received_at: FIRST_MINUTE + 5 * MINUTE,
        open_price: 162_740,
        high_price: 162_890,
        low_price: 162_705,
        close_price: 162_785,
        volume: 920,
    }),
];

/// Routes relative to the API mount. The stream catches up on the latest run
/// and follows subsequent runs for as long as the subscriber stays connected.
pub fn routes(pool: PgPool) -> Router {
    let feed = LiveFeed {
        pool,
        run: watch::Sender::new(FeedRun::default()),
        start_or_capture: Default::default(),
    };
    Router::new()
        .route("/live/recorded/start", post(start))
        .route("/live/recorded/events", get(events))
        .route("/live/recorded/capture", post(capture))
        .with_state(feed)
}

async fn start(State(feed): State<LiveFeed>) -> (StatusCode, Json<RunAccepted>) {
    let _operation = feed.start_or_capture.lock().await;
    let mut run_id = 0;
    let started = feed.run.send_if_modified(|run| {
        if run.running {
            run_id = run.id;
            return false;
        }

        run_id = run.id + 1;
        *run = FeedRun {
            id: run_id,
            running: true,
            ..FeedRun::default()
        };
        true
    });
    if started {
        tokio::spawn(feed.clone().play());
    }
    (StatusCode::ACCEPTED, Json(RunAccepted { run_id }))
}

async fn capture(
    State(feed): State<LiveFeed>,
    Json(request): Json<CaptureRequest>,
) -> Result<(StatusCode, Json<PublishedSnapshot>), ApiError> {
    // Starting another replay would reset this staging series. Keep it intact
    // until all the candles selected here have been committed to the revision.
    let _operation = feed.start_or_capture.lock().await;
    let series_id = {
        let run = feed.run.borrow();
        if run.id == request.run_id {
            run.completed_series
        } else {
            None
        }
    }
    .ok_or_else(|| {
        snapshot_import::api_error(
            StatusCode::CONFLICT,
            "Finish the current recorded replay before capturing its candles",
        )
    })?;
    snapshot_import::publish_recorded_capture(
        &feed.pool,
        series_id,
        DateTime::from_timestamp(FIRST_MINUTE, 0).expect("valid recording start"),
        DateTime::from_timestamp(RECORDING_END, 0).expect("valid recording end"),
    )
    .await
}

async fn events(
    State(feed): State<LiveFeed>,
    lease: Option<Extension<crate::auth::SessionLease>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let events = stream::unfold(
        (feed.run.subscribe(), 0, 0),
        |(mut receiver, mut run_id, mut next)| async move {
            loop {
                let update = {
                    let run = receiver.borrow_and_update();
                    if run_id != run.id {
                        run_id = run.id;
                        next = 0;
                    }
                    run.events.get(next).copied()
                };

                if let Some(update) = update {
                    next += 1;
                    let event = Event::default()
                        .event("feed")
                        .json_data(FeedEvent {
                            run_id,
                            sequence: next,
                            update,
                        })
                        .expect("recorded feed event serializes as JSON");
                    return Some((Ok(event), (receiver, run_id, next)));
                }
                receiver.changed().await.ok()?;
            }
        },
    );

    let session_end = async move {
        if let Some(Extension(lease)) = lease {
            lease.invalidated().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    Sse::new(events.take_until(session_end)).keep_alive(KeepAlive::default())
}

impl LiveFeed {
    async fn play(self) {
        let result = self.play_recording().await;
        let (terminal, completed_series) = match result {
            Ok(series_id) => (Update::Complete, Some(series_id)),
            Err(error) => {
                eprintln!("Recorded feed stopped: {error:#}");
                (
                    Update::Error {
                        message: "Recorded feed could not access live candle storage",
                    },
                    None,
                )
            }
        };
        self.run.send_modify(|run| {
            run.events.push(terminal);
            run.completed_series = completed_series;
            run.running = false;
        });
    }

    async fn play_recording(&self) -> anyhow::Result<i64> {
        let series_id = prepare_recorded_series(&self.pool).await?;
        self.publish(Update::Started {
            symbol: SYMBOL,
            source: RECORDED_SOURCE,
            interval: INTERVAL,
        });
        let inputs = stream::iter(RECORDING).then(|input| async {
            tokio::time::sleep(STEP_DELAY).await;
            input
        });
        self.consume(series_id, inputs).await?;
        // Keep the last candle visible as a feed update before the demo ends.
        tokio::time::sleep(STEP_DELAY).await;
        Ok(series_id)
    }

    async fn consume(
        &self,
        series_id: i64,
        inputs: impl Stream<Item = FeedInput>,
    ) -> sqlx::Result<()> {
        pin_mut!(inputs);
        let mut latest_time: Option<i64> = None;

        while let Some(input) = inputs.next().await {
            let FeedInput::Closed(candle) = input else {
                self.publish(Update::Stale);
                continue;
            };
            let Some(correction) = save_closed_candle(&self.pool, series_id, candle).await? else {
                continue;
            };

            if let Some(previous) = latest_time
                && candle.starts_at > previous + MINUTE
            {
                self.publish(Update::Gap {
                    first_missing_time: previous + MINUTE,
                    last_missing_time: candle.starts_at - MINUTE,
                    missing_count: (candle.starts_at - previous) / MINUTE - 1,
                });
            }
            latest_time = Some(
                latest_time.map_or(candle.starts_at, |previous| previous.max(candle.starts_at)),
            );
            self.publish(Update::Candle {
                candle: candle.chart_candle(),
                correction,
            });
        }
        Ok(())
    }

    fn publish(&self, update: Update) {
        self.run.send_modify(|run| run.events.push(update));
    }
}

async fn prepare_recorded_series(pool: &PgPool) -> anyhow::Result<i64> {
    let mut transaction = pool.begin().await?;
    let source_id = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO data_sources (code) VALUES ($1)
        ON CONFLICT (code) DO UPDATE SET code = EXCLUDED.code
        RETURNING id
        "#,
    )
    .bind(RECORDED_SOURCE)
    .fetch_one(&mut *transaction)
    .await?;
    let series_id = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO candle_series (
            instrument_id, data_source_id, interval_code, adjustment_policy, price_scale, quantity_scale
        )
        SELECT instrument.id, $1, $2, $4, 2, 0
        FROM instruments instrument JOIN venues venue ON venue.id = instrument.venue_id
        WHERE venue.code = 'NSE' AND instrument.symbol = $3 AND instrument.asset_class = 'equity'
        ON CONFLICT (instrument_id, data_source_id, interval_code, adjustment_policy)
        DO UPDATE SET price_scale = EXCLUDED.price_scale, quantity_scale = EXCLUDED.quantity_scale
        RETURNING id
        "#,
    )
    .bind(source_id)
    .bind(INTERVAL)
    .bind(SYMBOL)
    .bind(RECORDED_POLICY)
    .fetch_one(&mut *transaction)
    .await?;
    // Every run plays the same fixture from its opening minute. This series
    // is reserved for the demo and independently keyed from other sources.
    sqlx::query("DELETE FROM live_candles WHERE series_id = $1")
        .bind(series_id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(series_id)
}

async fn save_closed_candle(
    pool: &PgPool,
    series_id: i64,
    candle: ClosedCandle,
) -> sqlx::Result<Option<bool>> {
    // A single writer processes this feed. Publish only after the upsert
    // commits and reject duplicates or older versions of the same minute.
    sqlx::query_scalar(
        r#"
        WITH previous AS (
            SELECT 1 FROM live_candles WHERE series_id = $1 AND starts_at = $2
        )
        INSERT INTO live_candles (
            series_id, starts_at, open_price, high_price, low_price, close_price, volume, is_closed,
            received_at
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, true, $8)
        ON CONFLICT (series_id, starts_at) DO UPDATE SET
            open_price = EXCLUDED.open_price, high_price = EXCLUDED.high_price,
            low_price = EXCLUDED.low_price, close_price = EXCLUDED.close_price,
            volume = EXCLUDED.volume, is_closed = EXCLUDED.is_closed,
            received_at = EXCLUDED.received_at
        WHERE live_candles.received_at < EXCLUDED.received_at
        RETURNING EXISTS (SELECT 1 FROM previous)
        "#,
    )
    .bind(series_id)
    .bind(DateTime::from_timestamp(candle.starts_at, 0).expect("valid candle time"))
    .bind(candle.open_price)
    .bind(candle.high_price)
    .bind(candle.low_price)
    .bind(candle.close_price)
    .bind(candle.volume)
    .bind(DateTime::from_timestamp(candle.received_at, 0).expect("valid receipt time"))
    .fetch_optional(pool)
    .await
}

#[cfg(test)]
#[path = "live_data_tests.rs"]
mod tests;
