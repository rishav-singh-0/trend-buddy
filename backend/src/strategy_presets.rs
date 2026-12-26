use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{FromRow, PgPool, types::Json as DbJson};
use trend_buddy_strategy_core::settings::{DEFAULT_PRESET, Definition};

use crate::strategies::{SMA, definition};

#[derive(Deserialize, FromRow, Serialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    name: String,
    parameters: DbJson<Map<String, Value>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SmaPreset {
    name: String,
    fast_period: i16,
    slow_period: i16,
}

impl From<Preset> for SmaPreset {
    fn from(preset: Preset) -> Self {
        Self {
            name: preset.name,
            fast_period: preset.parameters["fastPeriod"].as_f64().unwrap() as i16,
            slow_period: preset.parameters["slowPeriod"].as_f64().unwrap() as i16,
        }
    }
}

type ApiError = (StatusCode, Json<Value>);

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/strategies/sma/presets", get(list_sma).post(create_sma))
        .route(
            "/strategies/{id}/versions/{version}/presets",
            get(list).post(create),
        )
        .route(
            "/strategies/{id}/versions/{version}/presets/{name}",
            put(update).delete(delete),
        )
        .with_state(pool)
}

fn configurable(id: &str, version: u32) -> Result<&'static Definition, ApiError> {
    definition(id, version)
        .filter(|item| !item.fields.is_empty())
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "Configurable strategy version not found",
            )
        })
}

fn storage_id(item: &Definition) -> String {
    if item.id == SMA {
        SMA.to_owned() // Keep existing preset rows on their original version.
    } else {
        format!("{}:{}", item.id, item.version)
    }
}

async fn load(pool: &PgPool, item: &Definition) -> Result<Vec<Preset>, ApiError> {
    let mut presets = vec![Preset {
        name: DEFAULT_PRESET.into(),
        parameters: DbJson(item.resolve(Map::new()).expect("valid strategy defaults")),
    }];
    presets.extend(sqlx::query_as::<_, Preset>(
        "SELECT name, parameters FROM strategy_presets WHERE strategy = $1 ORDER BY lower(name)",
    )
    .bind(storage_id(item))
    .fetch_all(pool)
    .await
    .map_err(database_error)?);
    Ok(presets)
}

async fn list(
    State(pool): State<PgPool>,
    Path((id, version)): Path<(String, u32)>,
) -> Result<Json<Vec<Preset>>, ApiError> {
    Ok(Json(load(&pool, configurable(&id, version)?).await?))
}

async fn list_sma(State(pool): State<PgPool>) -> Result<Json<Value>, ApiError> {
    let presets: Vec<_> = load(&pool, definition(SMA, 1).unwrap())
        .await?
        .into_iter()
        .map(SmaPreset::from)
        .collect();
    Ok(Json(json!({ "strategy": SMA, "presets": presets })))
}

fn validate_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Enter a preset name of 1 to 80 characters",
        ));
    }
    if name.eq_ignore_ascii_case(DEFAULT_PRESET) {
        return Err(error(
            StatusCode::CONFLICT,
            "The default preset cannot be changed",
        ));
    }
    Ok(name)
}

fn parameters(
    item: &Definition,
    values: DbJson<Map<String, Value>>,
) -> Result<DbJson<Map<String, Value>>, ApiError> {
    item.resolve(values.0)
        .map(DbJson)
        .map_err(|message| error(StatusCode::BAD_REQUEST, message))
}

async fn insert(pool: &PgPool, item: &Definition, preset: Preset) -> Result<Preset, ApiError> {
    let name = validate_name(&preset.name)?;
    let values = parameters(item, preset.parameters)?;
    sqlx::query_as::<_, Preset>(
        "INSERT INTO strategy_presets (strategy, name, parameters)
         VALUES ($1, $2, $3) ON CONFLICT (strategy, lower(name)) DO NOTHING
         RETURNING name, parameters",
    )
    .bind(storage_id(item))
    .bind(name)
    .bind(values)
    .fetch_optional(pool)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        error(
            StatusCode::CONFLICT,
            "A preset with that name already exists",
        )
    })
}

async fn create(
    State(pool): State<PgPool>,
    Path((id, version)): Path<(String, u32)>,
    Json(preset): Json<Preset>,
) -> Result<(StatusCode, Json<Preset>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(insert(&pool, configurable(&id, version)?, preset).await?),
    ))
}

async fn create_sma(
    State(pool): State<PgPool>,
    Json(preset): Json<SmaPreset>,
) -> Result<(StatusCode, Json<SmaPreset>), ApiError> {
    let values = Map::from_iter([
        ("fastPeriod".into(), Value::from(preset.fast_period)),
        ("slowPeriod".into(), Value::from(preset.slow_period)),
    ]);
    let saved = insert(
        &pool,
        definition(SMA, 1).unwrap(),
        Preset {
            name: preset.name,
            parameters: DbJson(values),
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(saved.into())))
}

async fn update(
    State(pool): State<PgPool>,
    Path((id, version, name)): Path<(String, u32, String)>,
    Json(values): Json<Map<String, Value>>,
) -> Result<Json<Preset>, ApiError> {
    let item = configurable(&id, version)?;
    let name = validate_name(&name)?;
    let values = parameters(item, DbJson(values))?;
    sqlx::query_as::<_, Preset>(
        "UPDATE strategy_presets SET parameters = $3
         WHERE strategy = $1 AND lower(name) = lower($2) RETURNING name, parameters",
    )
    .bind(storage_id(item))
    .bind(name)
    .bind(values)
    .fetch_optional(&pool)
    .await
    .map_err(database_error)?
    .map(Json)
    .ok_or_else(not_found)
}

async fn delete(
    State(pool): State<PgPool>,
    Path((id, version, name)): Path<(String, u32, String)>,
) -> Result<StatusCode, ApiError> {
    let item = configurable(&id, version)?;
    let name = validate_name(&name)?;
    let result =
        sqlx::query("DELETE FROM strategy_presets WHERE strategy = $1 AND lower(name) = lower($2)")
            .bind(storage_id(item))
            .bind(name)
            .execute(&pool)
            .await
            .map_err(database_error)?;
    if result.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

fn not_found() -> ApiError {
    error(StatusCode::NOT_FOUND, "Preset not found")
}

fn database_error(failure: sqlx::Error) -> ApiError {
    eprintln!("Strategy preset database error: {failure:#}");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not access strategy presets",
    )
}

fn error(status: StatusCode, message: &'static str) -> ApiError {
    (status, Json(json!({ "error": message })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use sqlx::migrate::Migrator;
    use std::borrow::Cow;
    use tower::ServiceExt;

    #[sqlx::test(migrations = false)]
    #[ignore = "requires a TimescaleDB DATABASE_URL with permission to create test databases"]
    async fn migrates_sma_and_persists_parameters_by_strategy_version(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        let migrations = sqlx::migrate!();
        let previous = Migrator {
            migrations: Cow::Owned(
                migrations
                    .iter()
                    .filter(|step| step.version < 18)
                    .cloned()
                    .collect(),
            ),
            ..Migrator::DEFAULT
        };
        previous.run(&pool).await?;
        sqlx::query("INSERT INTO strategy_presets VALUES ($1, 'Old preset', 4, 12)")
            .bind(SMA)
            .execute(&pool)
            .await?;
        migrations.run(&pool).await?;

        let router = crate::app(pool, crate::auth::Auth::Local);
        let call = |method, path: String, body: Value| {
            let router = router.clone();
            async move {
                let response = router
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
                let body = to_bytes(response.into_body(), 128 * 1024).await?;
                anyhow::Ok((
                    status,
                    serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
                ))
            }
        };

        let (_, legacy) = call("GET", "/api/strategies/sma/presets".into(), Value::Null).await?;
        assert_eq!(
            legacy["presets"][1],
            json!({"name":"Old preset","fastPeriod":4,"slowPeriod":12})
        );
        let sma_path = format!("/api/strategies/{SMA}/versions/1/presets");
        let (_, sma) = call("GET", sma_path, Value::Null).await?;
        assert_eq!(
            sma[1]["parameters"],
            json!({"fastPeriod":4,"slowPeriod":12})
        );

        let path = "/api/strategies/market_breadth/versions/1/presets";
        let preset = json!({"name":"Fast breadth","parameters":{"lookback":50}});
        let (status, saved) = call("POST", path.into(), preset.clone()).await?;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(saved["parameters"]["lookback"], 50);
        assert_eq!(saved["parameters"]["entryBreadth"], 0.60);
        assert_eq!(
            call("POST", path.into(), preset.clone()).await?.0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            call("POST", path.replace("/1/", "/2/"), preset).await?.0,
            StatusCode::NOT_FOUND
        );
        let (_, other) = call(
            "GET",
            "/api/strategies/turn_of_the_month/versions/1/presets".into(),
            Value::Null,
        )
        .await?;
        assert_eq!(other.as_array().unwrap().len(), 1);

        let named = format!("{path}/Fast%20breadth");
        assert_eq!(
            call("PUT", named.clone(), json!({"exitBreadth":0.7}))
                .await?
                .0,
            StatusCode::BAD_REQUEST
        );
        let (status, saved) = call("PUT", named.clone(), json!({"lookback":45})).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["parameters"]["lookback"], 45);
        assert_eq!(
            call("DELETE", named, Value::Null).await?.0,
            StatusCode::NO_CONTENT
        );
        let (_, remaining) = call("GET", path.into(), Value::Null).await?;
        assert_eq!(remaining.as_array().unwrap().len(), 1);
        Ok(())
    }
}
