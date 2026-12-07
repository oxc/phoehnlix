//! Database access. The schema is the one the Kotlin version (Exposed) created, so both
//! versions can run against the same database during the switch-over.

use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteRow};
use sqlx::{Row, SqliteConnection};

use crate::bia::{self, ActivityLevel, BiaResults, ProfileData, Sex};
use crate::protocol::MeasurementData;

/// How a new measurement is assigned to a profile: it must be within this many kg of the
/// average of the profile's last [`MATCH_WINDOW`] measurements, and no other profile on the
/// same scale may match.
const MATCH_MAX_DELTA_KG: f64 = 5.0;
const MATCH_WINDOW: i64 = 5;

#[derive(Clone)]
pub struct Db {
    pool: SqlitePool,
    /// Time zone for computing ages from birthdays, see [`bia::age`].
    zone: FixedOffset,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted {
        id: i64,
        profile_id: Option<i64>,
    },
    /// The bridge re-sent a measurement we already have (same scale, timestamp and weight).
    Duplicate,
}

/// A row of `Profiles`. Its id is the id of the user it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub sex: Sex,
    pub birthday: NaiveDate,
    /// cm
    pub height: i64,
    pub activity_level: ActivityLevel,
    pub target_weight: Option<f64>,
}

impl Profile {
    pub fn from_row(row: &SqliteRow) -> Result<Self> {
        let id: i64 = row.try_get("user_id")?;
        let birthday: String = row.try_get("birthday")?;
        Ok(Profile {
            id,
            name: row.try_get("name")?,
            sex: Sex::from_ordinal(row.try_get("sex")?)
                .with_context(|| format!("invalid sex of profile {id}"))?,
            birthday: NaiveDate::parse_from_str(&birthday, "%Y-%m-%d")
                .with_context(|| format!("invalid birthday {birthday:?} of profile {id}"))?,
            height: row.try_get("height")?,
            activity_level: ActivityLevel::from_ordinal(row.try_get("activity_level")?)
                .with_context(|| format!("invalid activity level of profile {id}"))?,
            target_weight: row.try_get("target_weight")?,
        })
    }

    /// The profile as it was at `at`, for storing with a measurement.
    pub fn data_at(&self, at: DateTime<Utc>, zone: FixedOffset) -> ProfileData {
        ProfileData {
            height: self.height,
            age: bia::age(self.birthday, at, zone),
            sex: self.sex,
            activity_level: self.activity_level,
        }
    }
}

/// What a measurement stores about the profile it is assigned to: a snapshot of the profile
/// data at the time of the measurement, and the BIA results calculated from it.
struct Assignment {
    profile_id: i64,
    profile: ProfileData,
    bia: Option<BiaResults>,
}

impl Assignment {
    fn new(
        profile: &Profile,
        timestamp: DateTime<Utc>,
        weight: f64,
        imp50: Option<f64>,
        imp5: Option<f64>,
        zone: FixedOffset,
    ) -> Self {
        let data = profile.data_at(timestamp, zone);
        let bia = match (imp50, imp5) {
            (Some(imp50), Some(imp5)) => Some(bia::calculate(imp50, imp5, weight, &data)),
            _ => None,
        };
        Assignment {
            profile_id: profile.id,
            profile: data,
            bia,
        }
    }
}

impl Db {
    /// Opens (or creates) the database and creates missing tables.
    pub async fn connect(url: &str, zone: FixedOffset) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(url)
            .with_context(|| format!("invalid database URL {url}"))?
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .with_context(|| format!("cannot open database {url}"))?;
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&pool)
            .await
            .context("cannot create schema")?;
        add_deleted_at(&pool).await?;
        Ok(Db { pool, zone })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn load_profile(&self, id: i64) -> Result<Option<Profile>> {
        let row = sqlx::query(
            "SELECT user_id, name, sex, birthday, height, activity_level, target_weight \
             FROM Profiles WHERE user_id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(Profile::from_row).transpose()
    }

    /// Creates or replaces the profile of user `profile.id`.
    pub async fn save_profile(&self, profile: &Profile) -> Result<()> {
        sqlx::query(
            "INSERT INTO Profiles (user_id, name, sex, birthday, height, activity_level, \
             target_weight) VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (user_id) DO UPDATE SET name = excluded.name, sex = excluded.sex, \
             birthday = excluded.birthday, height = excluded.height, \
             activity_level = excluded.activity_level, target_weight = excluded.target_weight",
        )
        .bind(profile.id)
        .bind(&profile.name)
        .bind(profile.sex as i64)
        .bind(profile.birthday.format("%Y-%m-%d").to_string())
        .bind(profile.height)
        .bind(profile.activity_level as i64)
        .bind(profile.target_weight)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn insert_measurement(&self, data: &MeasurementData) -> Result<InsertOutcome> {
        let mut tx = self.pool.begin().await?;
        let scale_id = find_or_create_scale(&mut tx, &data.sender.0).await?;
        let assignment = find_matching_profile(&mut tx, scale_id, data)
            .await?
            .map(|profile| {
                Assignment::new(
                    &profile,
                    data.timestamp,
                    data.weight,
                    data.imp50,
                    data.imp5,
                    self.zone,
                )
            });

        let result = sqlx::query(
            "INSERT INTO Measurements (scale_id, \"timestamp\", weight, imp50, imp5) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(scale_id)
        .bind(format_timestamp(data.timestamp))
        .bind(data.weight)
        .bind(data.imp50)
        .bind(data.imp5)
        .execute(&mut *tx)
        .await;

        let id = match result {
            Ok(done) => done.last_insert_rowid(),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                return Ok(InsertOutcome::Duplicate);
            }
            Err(e) => return Err(e.into()),
        };
        if let Some(assignment) = &assignment {
            store_assignment(&mut tx, id, Some(assignment)).await?;
        }
        tx.commit().await?;
        Ok(InsertOutcome::Inserted {
            id,
            profile_id: assignment.map(|a| a.profile_id),
        })
    }

    /// Assigns an unassigned measurement to `profile`, calculating its BIA results.
    /// Returns false if the measurement does not exist or already belongs to a profile.
    pub async fn assign_measurement(&self, id: i64, profile: &Profile) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT \"timestamp\", weight, imp50, imp5 FROM Measurements \
             WHERE id = ? AND profile_id IS NULL AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else { return Ok(false) };
        let assignment = Assignment::new(
            profile,
            parse_timestamp(row.try_get("timestamp")?)?,
            row.try_get("weight")?,
            row.try_get("imp50")?,
            row.try_get("imp5")?,
            self.zone,
        );
        store_assignment(&mut tx, id, Some(&assignment)).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Removes a measurement from profile `profile_id`, e.g. because it was someone else.
    /// Returns false if the measurement does not exist or belongs to another profile.
    pub async fn unassign_measurement(&self, id: i64, profile_id: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let owned: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM Measurements WHERE id = ? AND profile_id = ? AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(profile_id)
        .fetch_optional(&mut *tx)
        .await?;
        if owned.is_none() {
            return Ok(false);
        }
        store_assignment(&mut tx, id, None).await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// Sets or clears the profile snapshot and BIA results of measurement `id`.
async fn store_assignment(
    conn: &mut SqliteConnection,
    id: i64,
    assignment: Option<&Assignment>,
) -> Result<()> {
    let bia = assignment.and_then(|a| a.bia);
    let profile = assignment.map(|a| a.profile);
    sqlx::query(
        "UPDATE Measurements SET profile_id = ?, sex = ?, age = ?, height = ?, \
         activity_level = ?, body_fat = ?, body_water = ?, muscle_mass = ?, bmi = ?, \
         metabolic_rate = ? WHERE id = ?",
    )
    .bind(assignment.map(|a| a.profile_id))
    .bind(profile.map(|p| p.sex as i64))
    .bind(profile.map(|p| p.age))
    .bind(profile.map(|p| p.height))
    .bind(profile.map(|p| p.activity_level as i64))
    .bind(bia.map(|b| b.body_fat_percent))
    .bind(bia.map(|b| b.body_water_percent))
    .bind(bia.map(|b| b.muscle_mass_percent))
    .bind(bia.map(|b| b.body_mass_index))
    .bind(bia.map(|b| b.metabolic_rate))
    .bind(id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Readings are deleted by setting `deleted_at` (same format as `timestamp`), so they can be
/// restored and a resent reading still counts as a duplicate. The Kotlin version's Exposed
/// schema lacks the column; it ignores it.
async fn add_deleted_at(pool: &SqlitePool) -> Result<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT count(*) > 0 FROM pragma_table_info('Measurements') WHERE name = 'deleted_at'",
    )
    .fetch_one(pool)
    .await?;
    if !exists {
        sqlx::query("ALTER TABLE Measurements ADD COLUMN deleted_at TEXT NULL")
            .execute(pool)
            .await
            .context("cannot add Measurements.deleted_at")?;
    }
    Ok(())
}

async fn find_or_create_scale(conn: &mut SqliteConnection, serial: &[u8]) -> Result<i64> {
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM Scales WHERE serial = ?")
        .bind(serial)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = sqlx::query_scalar("INSERT INTO Scales (serial) VALUES (?) RETURNING id")
        .bind(serial)
        .fetch_one(&mut *conn)
        .await?;
    tracing::info!(scale_id = id, serial = %crate::protocol::hex_encode(serial), "new scale");
    Ok(id)
}

/// The single profile connected to the scale whose recent weight is close to this reading.
async fn find_matching_profile(
    conn: &mut SqliteConnection,
    scale_id: i64,
    data: &MeasurementData,
) -> Result<Option<Profile>> {
    let rows = sqlx::query(
        "SELECT p.user_id, p.name, p.sex, p.birthday, p.height, p.activity_level, \
         p.target_weight FROM Profiles p JOIN ProfileScales ps ON ps.profile_id = p.user_id \
         WHERE ps.scale_id = ?",
    )
    .bind(scale_id)
    .fetch_all(&mut *conn)
    .await?;

    let timestamp = format_timestamp(data.timestamp);
    let mut matches = Vec::new();
    for row in &rows {
        let profile = Profile::from_row(row)?;
        let weights: Vec<f64> = sqlx::query_scalar(
            "SELECT weight FROM Measurements WHERE profile_id = ? AND \"timestamp\" <= ? \
             AND deleted_at IS NULL ORDER BY \"timestamp\" DESC LIMIT ?",
        )
        .bind(profile.id)
        .bind(&timestamp)
        .bind(MATCH_WINDOW)
        .fetch_all(&mut *conn)
        .await?;
        if weights.is_empty() {
            continue;
        }
        let average = weights.iter().sum::<f64>() / weights.len() as f64;
        let delta = (average - data.weight).abs();
        tracing::debug!(
            profile_id = profile.id,
            average,
            delta,
            "profile weight distance"
        );
        if delta < MATCH_MAX_DELTA_KG {
            matches.push(profile);
        }
    }

    if matches.len() > 1 {
        let ids: Vec<i64> = matches.iter().map(|p| p.id).collect();
        tracing::info!(weight = data.weight, ?ids, "several matching profiles");
        return Ok(None);
    }
    if matches.is_empty() {
        tracing::info!(weight = data.weight, "no matching profile");
    }
    Ok(matches.pop())
}

/// `Measurements.timestamp` is TEXT holding UTC time. Exposed wrote it as
/// `2022-09-25 13:51:15.000`; rows imported from the old PostgreSQL database lack the
/// milliseconds. New rows must use Exposed's format: the unique index on
/// (scale_id, timestamp, weight) compares the text, so another format would let duplicates in.
pub fn format_timestamp(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

pub fn parse_timestamp(s: &str) -> Result<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
        .with_context(|| format!("invalid timestamp {s:?}"))?;
    Ok(naive.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_formats() {
        let t = parse_timestamp("2022-09-25 13:51:15.000").unwrap();
        assert_eq!(parse_timestamp("2022-09-25 13:51:15").unwrap(), t);
        assert_eq!(format_timestamp(t), "2022-09-25 13:51:15.000");
    }
}
