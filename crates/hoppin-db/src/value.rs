//! Converting between database values and Hoppin [`Value`]s.
//!
//! Rows are read with the text protocol, so every value arrives in the
//! database's own exact text form (`NUMERIC` digits are never rounded through
//! floating point) and is then typed by its column.

use hoppin_core::data::{DataType, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_core::sql::Dialect;

/// Hoppin type for a driver type name (`INT4`, `BIGINT UNSIGNED`, ...).
///
/// `NUMERIC` / `DECIMAL` precision and scale are not reported by the driver;
/// the values keep their exact digits regardless.
pub fn data_type(d: Dialect, name: &str) -> DataType {
    let n = name.to_ascii_uppercase();
    let base = n.split([' ', '(']).next().unwrap_or("");
    let decimal = DataType::Decimal {
        precision: 38,
        scale: 0,
    };
    if d == Dialect::Sqlite {
        // Declared types, by SQLite's affinity rules.
        return if n.contains("INT") {
            DataType::Integer
        } else if n.starts_with("DEC") || n.starts_with("NUM") {
            decimal
        } else if n.contains("REAL") || n.contains("FLOA") || n.contains("DOUB") {
            DataType::Float
        } else if n.starts_with("BOOL") {
            DataType::Boolean
        } else if base == "DATE" {
            DataType::Date
        } else if base == "DATETIME" || base == "TIMESTAMP" {
            DataType::Timestamp
        } else {
            DataType::String
        };
    }
    if d == Dialect::Postgres {
        match base {
            "BOOL" => DataType::Boolean,
            "INT2" | "INT4" | "INT8" | "OID" => DataType::Integer,
            "NUMERIC" => decimal,
            "FLOAT4" | "FLOAT8" => DataType::Float,
            "DATE" => DataType::Date,
            "TIMESTAMP" => DataType::Timestamp,
            // TIMESTAMPTZ, TEXT, VARCHAR, JSON, UUID, ... keep their text.
            _ => DataType::String,
        }
    } else {
        match base {
            "BOOLEAN" => DataType::Boolean,
            "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR" => {
                DataType::Integer
            }
            "DECIMAL" | "NUMERIC" => decimal,
            "FLOAT" | "DOUBLE" => DataType::Float,
            "DATE" => DataType::Date,
            "DATETIME" | "TIMESTAMP" => DataType::Timestamp,
            _ => DataType::String,
        }
    }
}

/// A value from its text form. Text that does not fit the column type (for
/// example MySQL's `0000-00-00` date or PostgreSQL's `infinity`) is kept as
/// text rather than dropped.
pub fn from_text(ty: DataType, raw: Option<Vec<u8>>) -> Value {
    let Some(bytes) = raw else {
        return Value::Null;
    };
    let s = match String::from_utf8(bytes) {
        Ok(s) => s,
        // Binary columns (BLOB, VARBINARY): hex, like the MySQL client.
        Err(e) => {
            let hex: String = e.as_bytes().iter().map(|b| format!("{b:02X}")).collect();
            return Value::Text(format!("0x{hex}"));
        }
    };
    let typed = match ty {
        DataType::Boolean => match s.as_str() {
            "t" | "true" | "1" => Some(Value::Bool(true)),
            "f" | "false" | "0" => Some(Value::Bool(false)),
            _ => None,
        },
        // BIGINT UNSIGNED above i64 stays exact as a decimal.
        DataType::Integer => s
            .parse::<i64>()
            .ok()
            .map(Value::Int)
            .or_else(|| Value::decimal(&s)),
        DataType::Decimal { .. } => Value::decimal(&s),
        DataType::Float => s.parse::<f64>().ok().map(Value::Float),
        DataType::Date => is_iso_date(&s)
            .then(|| parse_date(&s))
            .flatten()
            .map(Value::Date),
        DataType::Timestamp => (s.len() > 10 && is_iso_date(&s[..10]))
            .then(|| parse_timestamp(&s))
            .flatten()
            .map(Value::Timestamp),
        DataType::String => None,
    };
    typed.unwrap_or(Value::Text(s))
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Text bound for a MySQL / MariaDB parameter (the server converts it to
/// the column type; strict mode rejects what does not fit).
pub fn to_mysql_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
        other => Some(other.to_string()),
    }
}

/// A JSON array of objects (`[{"金額": "100", ...}]`) for
/// `json_populate_recordset`; every non-NULL value is passed as text.
pub fn rows_to_json(columns: &[String], rows: &[Vec<Value>]) -> String {
    let array: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let obj: serde_json::Map<String, serde_json::Value> = columns
                .iter()
                .zip(row)
                .map(|(c, v)| {
                    let j = match v {
                        Value::Null => serde_json::Value::Null,
                        other => serde_json::Value::String(other.to_string()),
                    };
                    (c.clone(), j)
                })
                .collect();
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::Value::Array(array).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::date::Date;

    fn t(ty: DataType, s: &str) -> Value {
        from_text(ty, Some(s.as_bytes().to_vec()))
    }

    #[test]
    fn types() {
        assert_eq!(data_type(Dialect::Postgres, "INT8"), DataType::Integer);
        assert_eq!(
            data_type(Dialect::MySql, "BIGINT UNSIGNED"),
            DataType::Integer
        );
        assert!(matches!(
            data_type(Dialect::MariaDb, "DECIMAL"),
            DataType::Decimal { .. }
        ));
        assert_eq!(
            data_type(Dialect::Postgres, "TIMESTAMPTZ"),
            DataType::String
        );
        assert_eq!(data_type(Dialect::MySql, "VARCHAR"), DataType::String);
    }

    #[test]
    fn values() {
        let dec = DataType::Decimal {
            precision: 38,
            scale: 0,
        };
        assert_eq!(from_text(DataType::String, None), Value::Null);
        assert_eq!(t(DataType::Boolean, "t"), Value::Bool(true));
        assert_eq!(t(DataType::Integer, "-5"), Value::Int(-5));
        assert_eq!(
            t(DataType::Integer, "18446744073709551615"),
            Value::Decimal("18446744073709551615".into())
        );
        assert_eq!(
            t(dec, "12345678901234567890.0100"),
            Value::Decimal("12345678901234567890.0100".into())
        );
        assert_eq!(t(dec, "NaN"), Value::Text("NaN".into()));
        assert_eq!(
            t(DataType::Date, "2026-11-04"),
            Value::Date(Date::new(2026, 11, 4).unwrap())
        );
        assert_eq!(
            t(DataType::Date, "0000-00-00"),
            Value::Text("0000-00-00".into())
        );
        assert!(matches!(
            t(DataType::Timestamp, "2026-11-04 09:30:00.250"),
            Value::Timestamp(ts) if ts.nanos == 250_000_000
        ));
        assert_eq!(t(DataType::String, "𠮷野家"), Value::Text("𠮷野家".into()));
        assert_eq!(
            from_text(DataType::String, Some(vec![0xff, 0x00])),
            Value::Text("0xFF00".into())
        );
    }

    #[test]
    fn writing() {
        assert_eq!(to_mysql_text(&Value::Bool(true)).as_deref(), Some("1"));
        assert_eq!(to_mysql_text(&Value::Null), None);
        let json = rows_to_json(
            &["対象月".into(), "金額".into()],
            &[vec![Value::Text("202611".into()), Value::Null]],
        );
        assert_eq!(json, r#"[{"対象月":"202611","金額":null}]"#);
    }
}
