use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};

use crate::snapshot_import::REGULAR_MINUTES;

const STRATEGY: &str = "infosys-sma-cross-v1";
const DEFAULT_NAME: &str = "Defaults";

#[derive(Deserialize, FromRow, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preset {
    name: String,
    fast_period: i16,
    slow_period: i16,
}

#[derive(Serialize)]
struct Presets {
    strategy: &'static str,
    presets: Vec<Preset>,
}

#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

type ApiError = (StatusCode, Json<ErrorBody>);

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/strategies/sma/presets", get(list).post(create))
        .with_state(pool)
}

async fn list(State(pool): State<PgPool>) -> Result<Json<Presets>, ApiError> {
    let mut presets = vec![Preset {
        name: DEFAULT_NAME.into(),
        fast_period: 2,
        slow_period: 5,
    }];
    presets.extend(
        sqlx::query_as::<_, Preset>(
            "SELECT name, fast_period, slow_period FROM strategy_presets
             WHERE strategy = $1 ORDER BY lower(name)",
        )
        .bind(STRATEGY)
        .fetch_all(&pool)
        .await
        .map_err(database_error)?,
    );
    Ok(Json(Presets {
        strategy: STRATEGY,
        presets,
    }))
}

async fn create(
    State(pool): State<PgPool>,
    Json(preset): Json<Preset>,
) -> Result<(StatusCode, Json<Preset>), ApiError> {
    let name = preset.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Enter a preset name of 1 to 80 characters",
        ));
    }
    if name.eq_ignore_ascii_case(DEFAULT_NAME) {
        return Err(duplicate());
    }

    if preset.fast_period < 1
        || preset.fast_period >= preset.slow_period
        || preset.slow_period as usize > REGULAR_MINUTES
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Lookbacks must satisfy 0 < fast < slow ≤ 375 minutes",
        ));
    }

    let saved = sqlx::query_as::<_, Preset>(
        "INSERT INTO strategy_presets (strategy, name, fast_period, slow_period)
         VALUES ($1, $2, $3, $4) ON CONFLICT (strategy, lower(name)) DO NOTHING
         RETURNING name, fast_period, slow_period",
    )
    .bind(STRATEGY)
    .bind(name)
    .bind(preset.fast_period)
    .bind(preset.slow_period)
    .fetch_optional(&pool)
    .await
    .map_err(database_error)?
    .ok_or_else(duplicate)?;

    Ok((StatusCode::CREATED, Json(saved)))
}

fn duplicate() -> ApiError {
    error(
        StatusCode::CONFLICT,
        "A preset with that name already exists",
    )
}

fn database_error(failure: sqlx::Error) -> ApiError {
    eprintln!("Strategy preset database error: {failure:#}");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not access strategy presets",
    )
}

fn error(status: StatusCode, message: &'static str) -> ApiError {
    (status, Json(ErrorBody { error: message }))
}
