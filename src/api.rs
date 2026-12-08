//! The JSON API for the frontend: the logged-in user's profile and measurements.
//!
//! A user's profile has the user's id (as in the Kotlin version), so "my measurements" are
//! those with `profile_id` = user id.

use anyhow::Result;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use crate::app::AppState;
use crate::auth::CurrentUser;
use crate::bia::{self, ActivityLevel, Sex};
use crate::db::{Profile, format_timestamp, parse_timestamp};
use crate::error::{ApiError, ApiResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/profile", get(get_profile).put(put_profile))
        .route("/measurements", get(measurements))
        .route("/measurements/unassigned", get(unassigned_measurements))
        .route("/measurements/{id}/assign", post(assign))
        .route("/measurements/{id}/unassign", post(unassign))
        .route("/measurements/{id}", delete(delete_measurement))
        .route("/measurements/{id}/restore", post(restore_measurement))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileJson {
    pub name: String,
    pub sex: Sex,
    pub birthday: NaiveDate,
    /// cm
    pub height: i64,
    pub activity_level: ActivityLevel,
    /// kg
    pub target_weight: Option<f64>,
}

impl From<Profile> for ProfileJson {
    fn from(p: Profile) -> Self {
        ProfileJson {
            name: p.name,
            sex: p.sex,
            birthday: p.birthday,
            height: p.height,
            activity_level: p.activity_level,
            target_weight: p.target_weight,
        }
    }
}

/// 404 until the user has filled in their profile.
async fn get_profile(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<ProfileJson>> {
    let profile = state.db.load_profile(user.user_id).await?;
    Ok(Json(profile.ok_or(ApiError::NotFound)?.into()))
}

/// Changes apply to new measurements; stored ones keep the profile data they were made with.
async fn put_profile(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(input): Json<ProfileJson>,
) -> ApiResult<Json<ProfileJson>> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiError::BadRequest("name must not be empty".into()));
    }
    if !(50..=250).contains(&input.height) {
        return Err(ApiError::BadRequest(
            "height must be between 50 and 250 cm".into(),
        ));
    }
    let earliest = NaiveDate::from_ymd_opt(1900, 1, 1).expect("valid date");
    if input.birthday < earliest || input.birthday > Utc::now().date_naive() {
        return Err(ApiError::BadRequest("birthday is not plausible".into()));
    }
    if input
        .target_weight
        .is_some_and(|w| !(20.0..=300.0).contains(&w))
    {
        return Err(ApiError::BadRequest(
            "target weight must be between 20 and 300 kg".into(),
        ));
    }
    let profile = Profile {
        id: user.user_id,
        name: name.to_owned(),
        sex: input.sex,
        birthday: input.birthday,
        height: input.height,
        activity_level: input.activity_level,
        target_weight: input.target_weight,
    };
    state.db.save_profile(&profile).await?;
    Ok(Json(profile.into()))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementJson {
    pub id: i64,
    pub timestamp: DateTime<Utc>,
    /// kg
    pub weight: f64,
    pub body_fat_percent: Option<f64>,
    pub body_water_percent: Option<f64>,
    pub muscle_mass_percent: Option<f64>,
    pub body_mass_index: Option<f64>,
    /// kcal per day
    pub metabolic_rate: Option<f64>,
    /// The body composition (fat, water, muscle, kcal) is physically impossible, most likely
    /// from bad contact with the electrodes; the weight is still fine. See `bia::plausible`.
    pub implausible: bool,
}

pub(crate) const MEASUREMENT_COLUMNS: &str = "id, \"timestamp\", weight, body_fat, body_water, muscle_mass, bmi, metabolic_rate, imp50, imp5";

impl MeasurementJson {
    pub(crate) fn from_row(row: &SqliteRow) -> Result<Self> {
        let body_fat_percent = row.try_get("body_fat")?;
        let body_water_percent = row.try_get("body_water")?;
        Ok(MeasurementJson {
            id: row.try_get("id")?,
            timestamp: parse_timestamp(row.try_get("timestamp")?)?,
            weight: row.try_get("weight")?,
            body_fat_percent,
            body_water_percent,
            muscle_mass_percent: row.try_get("muscle_mass")?,
            body_mass_index: row.try_get("bmi")?,
            metabolic_rate: row.try_get("metabolic_rate")?,
            implausible: !bia::plausible(
                row.try_get("imp50")?,
                row.try_get("imp5")?,
                body_fat_percent,
                body_water_percent,
            ),
        })
    }
}

fn to_json(rows: Vec<SqliteRow>) -> ApiResult<Json<Vec<MeasurementJson>>> {
    let measurements = rows
        .iter()
        .map(MeasurementJson::from_row)
        .collect::<Result<_>>()?;
    Ok(Json(measurements))
}

#[derive(Deserialize)]
struct Range {
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
}

/// The user's measurements, oldest first, optionally limited to `from`..=`to` (RFC 3339).
async fn measurements(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(range): Query<Range>,
) -> ApiResult<Json<Vec<MeasurementJson>>> {
    // Timestamps are compared as text. Old rows lack milliseconds, so a row at exactly `to`
    // with milliseconds would be excluded; at one-second resolution this does not matter.
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {MEASUREMENT_COLUMNS} FROM Measurements WHERE profile_id = ? \
         AND deleted_at IS NULL AND \"timestamp\" >= ? AND \"timestamp\" <= ? ORDER BY \"timestamp\""
    )))
    .bind(user.user_id)
    .bind(range.from.map(format_timestamp).unwrap_or_default())
    .bind(
        range
            .to
            .map(format_timestamp)
            .unwrap_or_else(|| "9999".to_owned()),
    )
    .fetch_all(state.db.pool())
    .await?;
    to_json(rows)
}

/// Readings on the user's scales that no profile could be assigned to, newest first.
async fn unassigned_measurements(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<MeasurementJson>>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {MEASUREMENT_COLUMNS} FROM Measurements WHERE profile_id IS NULL \
         AND deleted_at IS NULL AND scale_id IN (SELECT scale_id FROM ProfileScales WHERE profile_id = ?) \
         ORDER BY \"timestamp\" DESC LIMIT 100"
    )))
    .bind(user.user_id)
    .fetch_all(state.db.pool())
    .await?;
    to_json(rows)
}

/// Claims an unassigned reading from one of the user's scales.
async fn assign(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let profile = state
        .db
        .load_profile(user.user_id)
        .await?
        .ok_or_else(|| ApiError::Conflict("fill in your profile first".into()))?;
    let on_my_scale: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM Measurements WHERE id = ? AND deleted_at IS NULL \
         AND scale_id IN (SELECT scale_id FROM ProfileScales WHERE profile_id = ?)",
    )
    .bind(id)
    .bind(user.user_id)
    .fetch_optional(state.db.pool())
    .await?;
    if on_my_scale.is_none() || !state.db.assign_measurement(id, &profile).await? {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Gives up one of the user's readings, e.g. because someone else stood on the scale.
async fn unassign(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !state.db.unassign_measurement(id, user.user_id).await? {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Readings the user may delete and restore: their own, and unassigned ones on their scales.
const DELETABLE: &str = "(profile_id = ? OR (profile_id IS NULL \
    AND scale_id IN (SELECT scale_id FROM ProfileScales WHERE profile_id = ?)))";

/// Marks a reading as deleted, e.g. a faulty one, or a bag that was weighed. It can be
/// restored; other people's readings stay untouched.
async fn delete_measurement(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let deleted = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE Measurements SET deleted_at = ? WHERE id = ? AND deleted_at IS NULL \
         AND {DELETABLE}"
    )))
    .bind(format_timestamp(Utc::now()))
    .bind(id)
    .bind(user.user_id)
    .bind(user.user_id)
    .execute(state.db.pool())
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(id, user_id = user.user_id, "deleted measurement");
    Ok(StatusCode::NO_CONTENT)
}

/// Undoes `delete_measurement`.
async fn restore_measurement(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let restored = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE Measurements SET deleted_at = NULL WHERE id = ? AND deleted_at IS NOT NULL \
         AND {DELETABLE}"
    )))
    .bind(id)
    .bind(user.user_id)
    .bind(user.user_id)
    .execute(state.db.pool())
    .await?;
    if restored.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(id, user_id = user.user_id, "restored measurement");
    Ok(StatusCode::NO_CONTENT)
}
