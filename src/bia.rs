//! Body composition from bioelectrical impedance (BIA), ported from the Kotlin `bia.kt`.
//!
//! Results must match the values already stored in the database, so the arithmetic follows
//! the Kotlin code exactly, including its f32 constants and Java's rounding.

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

/// Stored as its ordinal in `Profiles.sex` and `Measurements.sex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sex {
    Male = 0,
    Female = 1,
}

impl Sex {
    pub fn from_ordinal(ordinal: i64) -> Option<Self> {
        match ordinal {
            0 => Some(Sex::Male),
            1 => Some(Sex::Female),
            _ => None,
        }
    }

    fn pick<T>(self, female: T, male: T) -> T {
        match self {
            Sex::Male => male,
            Sex::Female => female,
        }
    }
}

/// Stored as its ordinal (0–4) in `Profiles.activity_level` and `Measurements.activity_level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityLevel {
    VeryLow = 0,
    Low = 1,
    Normal = 2,
    High = 3,
    VeryHigh = 4,
}

impl ActivityLevel {
    pub fn from_ordinal(ordinal: i64) -> Option<Self> {
        use ActivityLevel::*;
        [VeryLow, Low, Normal, High, VeryHigh]
            .get(usize::try_from(ordinal).ok()?)
            .copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileData {
    /// cm
    pub height: i64,
    /// years, see [`age`]
    pub age: f64,
    pub sex: Sex,
    pub activity_level: ActivityLevel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiaResults {
    pub body_fat_percent: f64,
    pub body_water_percent: f64,
    pub muscle_mass_percent: f64,
    pub body_mass_index: f64,
    pub metabolic_rate: f64,
}

/// `imp50` and `imp5` are the impedances at 50 kHz and 5 kHz in ohms, `weight` is in kg.
pub fn calculate(imp50: f64, imp5: f64, weight: f64, profile: &ProfileData) -> BiaResults {
    use ActivityLevel::*;
    let ProfileData {
        height,
        age,
        sex,
        activity_level,
    } = *profile;
    let height = height as f64;

    let body_mass_index = 10000.0 * weight / (height * height);

    let body_fat_percent = {
        let activity_factor = match activity_level {
            VeryLow | Low | Normal => 0.0,
            High => sex.pick(2.3, 2.5),
            VeryHigh => sex.pick(4.1, 4.3),
        };
        let sex_factor = sex.pick(0.214, 0.251);
        let activity_sex_div = sex.pick(55.1, 65.5);
        1.847 * body_mass_index + sex_factor * age + 0.062 * imp50
            - (activity_sex_div - activity_factor)
    };

    let body_water_percent = {
        let activity_factor = match activity_level {
            VeryLow | Low | Normal => sex.pick(0.0, 2.83),
            High => sex.pick(0.4, 3.93),
            VeryHigh => sex.pick(1.4, 5.33),
        };
        (0.3674 * height * height / imp50 + 0.17531 * weight - 0.11 * age
            + (6.53 + activity_factor))
            / weight
            * 100.0
    };

    let muscle_mass_percent = {
        // The Kotlin code declares these as Float; widening the f32 keeps the same value.
        let activity_factor = f64::from(match activity_level {
            VeryLow | Low | Normal => sex.pick(0.0f32, 3.6224),
            High => sex.pick(0.0f32, 4.3904),
            VeryHigh => sex.pick(1.664f32, 5.4144),
        });
        ((0.47027 / imp50 - 0.24196 / imp5) * height * height + 0.13796 * weight - 0.1152 * age
            + 5.12
            + activity_factor)
            / weight
            * 100.0
    };

    let metabolic_rate = metabolic_rate(activity_level, weight, muscle_mass_percent);

    BiaResults {
        body_fat_percent: round_to_digits(body_fat_percent, 1),
        body_water_percent: round_to_digits(body_water_percent, 1),
        muscle_mass_percent: round_to_digits(muscle_mass_percent, 1),
        body_mass_index: round_to_digits(body_mass_index, 1),
        metabolic_rate: round_to_digits(metabolic_rate, 1),
    }
}

/// Uses the unrounded muscle mass, as the Kotlin code does.
fn metabolic_rate(activity_level: ActivityLevel, weight: f64, muscle_mass_percent: f64) -> f64 {
    let activity_factor = match activity_level {
        ActivityLevel::VeryLow => 1.2,
        ActivityLevel::Low => 1.3,
        ActivityLevel::Normal => 1.5,
        ActivityLevel::High => 1.75,
        ActivityLevel::VeryHigh => 2.0,
    };
    (muscle_mass_percent * 0.4135 * weight + 369.0) * activity_factor
}

/// Age in years at `at`, as stored in `Measurements.age`: whole days since the start of the
/// birthday in `zone`, divided by 365, rounded to 3 digits.
///
/// The Kotlin code used the JVM's default time zone, so `zone` must match the server's.
pub fn age(birthday: NaiveDate, at: DateTime<Utc>, zone: FixedOffset) -> f64 {
    let birth = birthday
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists")
        .and_local_timezone(zone)
        .single()
        .expect("fixed offsets are unambiguous");
    let days = (at - birth.with_timezone(&Utc)).num_days(); // truncates, like Duration.toDays()
    round_to_digits(days as f64 / 365.0, 3)
}

/// Whether a reading's body composition can be trusted. Bad contact with the electrodes
/// (socks, one foot, dry or wet soles) gives impedances that the formulas turn into impossible
/// results, such as 1 % fat or 108 % water. On good readings the 5 kHz impedance is 1.10–1.19
/// times the 50 kHz one; the bounds below leave a wide margin. Missing values count as fine.
pub fn plausible(
    imp50: Option<f64>,
    imp5: Option<f64>,
    body_fat_percent: Option<f64>,
    body_water_percent: Option<f64>,
) -> bool {
    let ratio_ok = match (imp50, imp5) {
        (Some(imp50), Some(imp5)) if imp50 > 0.0 => (1.05..=1.30).contains(&(imp5 / imp50)),
        _ => true,
    };
    ratio_ok
        && body_fat_percent.is_none_or(|fat| (3.0..=50.0).contains(&fat))
        && body_water_percent.is_none_or(|water| (40.0..=75.0).contains(&water))
}

/// Rounds like Kotlin's `(x * 10^digits).roundToLong() / 10^digits`, i.e. Java's
/// `Math.round`: halves round up (towards positive infinity), unlike `f64::round`.
pub fn round_to_digits(x: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    let scaled = x * factor;
    let floor = scaled.floor();
    let rounded = if scaled - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    rounded / factor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plausibility() {
        // Ordinary readings of both profiles
        assert!(plausible(Some(461.0), Some(535.0), Some(20.2), Some(57.0)));
        assert!(plausible(Some(594.3), Some(674.5), Some(32.5), Some(47.9)));
        // Without impedance there is nothing to judge
        assert!(plausible(None, None, None, None));
        // Test readings of April 2020: impossible results, or a 5 kHz value equal to the 50 kHz one
        assert!(!plausible(Some(191.1), Some(234.2), Some(0.7), Some(108.1)));
        assert!(!plausible(Some(366.9), Some(367.4), Some(11.6), Some(68.4)));
        // High impedance read as 59 % fat
        assert!(!plausible(
            Some(1043.4),
            Some(1087.8),
            Some(59.2),
            Some(37.0)
        ));
    }

    #[test]
    fn java_rounding() {
        assert_eq!(round_to_digits(2.25, 1), 2.3);
        assert_eq!(round_to_digits(-2.25, 1), -2.2);
        assert_eq!(round_to_digits(38.0549, 3), 38.055);
    }

    #[test]
    fn stored_measurement() {
        // Measurements row 3087 of the 2022 database
        let profile = ProfileData {
            height: 168,
            age: 37.293,
            sex: Sex::Female,
            activity_level: ActivityLevel::Normal,
        };
        assert_eq!(
            calculate(594.3, 674.5, 65.4, &profile),
            BiaResults {
                body_fat_percent: 32.5,
                body_water_percent: 47.9,
                muscle_mass_percent: 33.7,
                body_mass_index: 23.2,
                metabolic_rate: 1921.5,
            }
        );
    }
}
