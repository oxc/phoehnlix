//! Recomputes stored values with the Rust code and compares them with what the Kotlin
//! version wrote. Needs a copy of a real database:
//!
//!     PHOEHNLIX_TEST_DB=../phoehnlix.sqlite cargo test --test golden -- --nocapture
//!
//! The database is opened read-only. Without the variable the tests do nothing.

use std::str::FromStr;

use chrono::{FixedOffset, NaiveDate};
use phoehnlix::bia::{self, ActivityLevel, ProfileData, Sex};
use phoehnlix::db::parse_timestamp;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};

async fn open() -> Option<SqlitePool> {
    let path = std::env::var("PHOEHNLIX_TEST_DB").ok()?;
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{path}"))
        .unwrap()
        .read_only(true);
    Some(SqlitePool::connect_with(options).await.unwrap())
}

#[tokio::test]
async fn bia_matches_stored_values() {
    let Some(pool) = open().await else { return };
    let rows = sqlx::query(
        "SELECT id, weight, imp50, imp5, sex, age, height, activity_level, \
         body_fat, body_water, muscle_mass, bmi, metabolic_rate FROM Measurements \
         WHERE imp50 IS NOT NULL AND imp5 IS NOT NULL AND body_fat IS NOT NULL \
         AND sex IS NOT NULL AND age IS NOT NULL AND height IS NOT NULL \
         AND activity_level IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(!rows.is_empty(), "no measurements with stored BIA values");

    let mut mismatches = Vec::new();
    for row in &rows {
        let profile = ProfileData {
            height: row.get("height"),
            age: row.get("age"),
            sex: Sex::from_ordinal(row.get("sex")).unwrap(),
            activity_level: ActivityLevel::from_ordinal(row.get("activity_level")).unwrap(),
        };
        let computed = bia::calculate(
            row.get("imp50"),
            row.get("imp5"),
            row.get("weight"),
            &profile,
        );
        let stored = bia::BiaResults {
            body_fat_percent: row.get("body_fat"),
            body_water_percent: row.get("body_water"),
            muscle_mass_percent: row.get("muscle_mass"),
            body_mass_index: row.get("bmi"),
            metabolic_rate: row.get("metabolic_rate"),
        };
        if computed != stored {
            mismatches.push((row.get::<i64, _>("id"), stored, computed));
        }
    }
    println!(
        "BIA: {} rows compared, {} mismatches",
        rows.len(),
        mismatches.len()
    );
    for (id, stored, computed) in mismatches.iter().take(10) {
        println!("  row {id}: stored {stored:?}\n           computed {computed:?}");
    }
    assert!(mismatches.is_empty());
}

/// Reports how many stored ages each candidate time zone reproduces. The Kotlin code used
/// the server's time zone, which `birthday_utc_offset` in the config must match.
#[tokio::test]
async fn ages_match_stored_values() {
    let Some(pool) = open().await else { return };
    let rows = sqlx::query(
        "SELECT m.\"timestamp\", m.age, p.birthday FROM Measurements m \
         JOIN Profiles p ON p.user_id = m.profile_id WHERE m.age IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let mut best = 0;
    for offset in ["+00:00", "+01:00", "+02:00"] {
        let zone = FixedOffset::from_str(offset).unwrap();
        let matching = rows
            .iter()
            .filter(|row| {
                let at = parse_timestamp(row.get("timestamp")).unwrap();
                let birthday = NaiveDate::parse_from_str(row.get("birthday"), "%Y-%m-%d").unwrap();
                bia::age(birthday, at, zone) == row.get::<f64, _>("age")
            })
            .count();
        println!(
            "age with offset {offset}: {matching} of {} rows match",
            rows.len()
        );
        best = best.max(matching);
    }
    assert!(best > 0, "no time zone reproduces the stored ages");
}
