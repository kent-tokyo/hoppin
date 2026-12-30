//! Converting source text to the target column's type before it is sent.
//!
//! Snowflake converts text on insert, but rounds a number with more decimal
//! places than the column keeps, and truncates the time of a value put in a
//! `DATE` column, without saying so. These are errors here, as they are for
//! the other databases ([`hoppin_core::sql::coerce`]).

use hoppin_core::locale::ValueFormat;
use hoppin_core::sql::ColumnType;
use serde_json::Value as Json;

use crate::exec::{Executor, columns_query};

/// The type of a column, from `INFORMATION_SCHEMA.COLUMNS`.
pub fn column_type(data_type: &str, precision: Option<u32>, scale: Option<u32>) -> ColumnType {
    match data_type {
        "NUMBER" => ColumnType::Decimal { precision, scale },
        "FLOAT" => ColumnType::Float,
        "DATE" => ColumnType::Date,
        "TIMESTAMP_NTZ" => ColumnType::Timestamp { fraction: None },
        _ => ColumnType::Other,
    }
}

/// The types of `columns` in `table`, in that order. `None` when the executor
/// cannot return rows (test mocks).
pub async fn column_types<E: Executor>(
    exec: &mut E,
    table: &str,
    columns: &[String],
) -> Result<Option<Vec<ColumnType>>, String> {
    Ok(columns_info(exec, table, columns)
        .await?
        .map(|info| info.into_iter().map(|(_, ty)| ty).collect()))
}

/// [`column_types`] with each column's `DATA_TYPE` name.
pub async fn columns_info<E: Executor>(
    exec: &mut E,
    table: &str,
    columns: &[String],
) -> Result<Option<Vec<(String, ColumnType)>>, String> {
    let sql = columns_query(table).replacen(
        "SELECT COLUMN_NAME FROM",
        "SELECT TO_JSON(OBJECT_CONSTRUCT('n', COLUMN_NAME, 't', DATA_TYPE, \
         'p', NUMERIC_PRECISION, 's', NUMERIC_SCALE)) FROM",
        1,
    );
    let Some(rows) = exec
        .query_strings(&sql)
        .await
        .map_err(|e| format!("cannot read the column types of {table}: {e}"))?
    else {
        return Ok(None);
    };
    let mut found = Vec::with_capacity(rows.len());
    for row in &rows {
        let json: Json = serde_json::from_str(row)
            .map_err(|e| format!("cannot read the column types of {table}: {e}"))?;
        let (Some(name), Some(data_type)) = (json["n"].as_str(), json["t"].as_str()) else {
            return Err(format!("cannot read the column types of {table}: {row}"));
        };
        let number = |key: &str| json[key].as_u64().and_then(|n| u32::try_from(n).ok());
        found.push((
            name.to_string(),
            (
                data_type.to_string(),
                column_type(data_type, number("p"), number("s")),
            ),
        ));
    }
    columns
        .iter()
        .map(|c| {
            found
                .iter()
                .find(|(name, _)| name == c)
                .map(|(_, info)| info.clone())
                .ok_or_else(|| format!("table {table} has no column {c:?}"))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// The text to send for `raw` in a column of type `ty`, or why it cannot be
/// loaded unchanged.
///
/// Dates and timestamps Hoppin does not read are passed on for Snowflake to
/// read or refuse, unless the user gave the format of the file.
pub fn fit_text(ty: ColumnType, format: &ValueFormat, raw: &str) -> Result<String, String> {
    match ty {
        ColumnType::Other | ColumnType::TextTime { .. } => Ok(raw.to_string()),
        ColumnType::Integer | ColumnType::Decimal { .. } => {
            let plain = format.is_default().then(|| expand_exponent(raw)).flatten();
            format
                .coerce(ty, plain.as_deref().unwrap_or(raw))
                .map(|v| v.to_string())
        }
        ColumnType::Float => match format.coerce(ty, raw) {
            Ok(v) => Ok(v.to_string()),
            // NaN, inf, ...
            Err(_) if format.is_default() => Ok(raw.to_string()),
            Err(why) => Err(why),
        },
        ColumnType::Date | ColumnType::Timestamp { .. } => match format.coerce(ty, raw) {
            Ok(v) => Ok(v.to_string()),
            Err(why)
                if !format.is_default()
                    || (ty == ColumnType::Date && format.parse_timestamp(raw).is_some()) =>
            {
                Err(why)
            }
            Err(_) => Ok(raw.to_string()),
        },
    }
}

/// `1.5E+3` as `1500`, exactly; `None` for text without an exponent.
fn expand_exponent(raw: &str) -> Option<String> {
    let s = raw.trim();
    let (mantissa, exponent) = s.split_once(['e', 'E'])?;
    let exponent: i32 = exponent.parse().ok().filter(|e: &i32| e.abs() <= 100)?;
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa.strip_prefix('+').unwrap_or(mantissa)),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{int}{frac}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let point = i32::try_from(int.len()).ok()? + exponent;
    let out = if point <= 0 {
        format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
    } else if point as usize >= digits.len() {
        format!("{digits}{}", "0".repeat(point as usize - digits.len()))
    } else {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    };
    Some(format!("{sign}{out}"))
}

#[cfg(test)]
#[path = "../tests/unit/values_tests.rs"]
mod tests;
