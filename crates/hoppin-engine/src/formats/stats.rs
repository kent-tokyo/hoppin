//! What the SPSS and Stata readers share: dates counted from an epoch.

use hoppin_core::data::Value;
use hoppin_core::date::{Date, Timestamp};

/// The date `days` after 1970-01-01.
pub(super) fn date(days: i64) -> Result<Date, String> {
    use chrono::Datelike;
    days.checked_mul(86_400)
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .and_then(|t| {
            let d = t.date_naive();
            Date::new(
                u16::try_from(d.year()).ok()?,
                d.month() as u8,
                d.day() as u8,
            )
        })
        .ok_or_else(|| "a date out of range".to_string())
}

/// The time `micros` microseconds after 1970-01-01 00:00.
pub(super) fn timestamp(micros: i64) -> Result<Value, String> {
    let day = micros.div_euclid(86_400_000_000);
    let in_day = micros.rem_euclid(86_400_000_000);
    let seconds = in_day / 1_000_000;
    Ok(Value::Timestamp(Timestamp {
        date: date(day)?,
        hour: (seconds / 3600) as u8,
        minute: (seconds / 60 % 60) as u8,
        second: (seconds % 60) as u8,
        nanos: (in_day % 1_000_000) as u32 * 1000,
    }))
}

/// A number as whole units, refused when it does not fit.
pub(super) fn whole(x: f64) -> Result<i64, String> {
    if x.is_finite() && x.abs() < 9.0e18 {
        Ok(x.round() as i64)
    } else {
        Err("a date out of range".to_string())
    }
}
