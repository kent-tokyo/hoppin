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
    if d == Dialect::SqlServer {
        return match base {
            "BIT" => DataType::Boolean,
            "TINYINT" | "SMALLINT" | "INT" | "BIGINT" => DataType::Integer,
            "DECIMAL" | "NUMERIC" | "MONEY" | "SMALLMONEY" => decimal,
            "FLOAT" | "REAL" => DataType::Float,
            "DATE" => DataType::Date,
            "DATETIME" | "DATETIME2" | "SMALLDATETIME" => DataType::Timestamp,
            // DATETIMEOFFSET, NVARCHAR, UNIQUEIDENTIFIER, ... keep their text.
            _ => DataType::String,
        };
    }
    if d == Dialect::Oracle {
        // NUMBER(p,0) up to 18 digits fits a 64-bit integer.
        let args: Vec<i64> = n
            .split_once('(')
            .and_then(|(_, r)| r.split_once(')'))
            .map(|(a, _)| a.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default();
        return match base {
            "NUMBER" => match args.as_slice() {
                [p] | [p, 0] if *p <= 18 => DataType::Integer,
                _ => decimal,
            },
            "BINARY_DOUBLE" | "BINARY_FLOAT" | "FLOAT" => DataType::Float,
            "DATE" => DataType::Date,
            "TIMESTAMP" if !n.contains("ZONE") => DataType::Timestamp,
            "BOOLEAN" => DataType::Boolean,
            _ => DataType::String,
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
            "BIT" => DataType::Integer,
            "FLOAT" | "DOUBLE" => DataType::Float,
            "DATE" => DataType::Date,
            "DATETIME" | "TIMESTAMP" => DataType::Timestamp,
            _ => DataType::String,
        }
    }
}

/// Columns whose text is not their content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Raw {
    #[default]
    Plain,
    /// `BINARY`, `VARBINARY`, `BLOB`, `bytea`: bytes, written `0x41FF`.
    Binary,
    /// MySQL `BIT(n)`: a number.
    Bit,
}

impl Raw {
    /// By a declared type such as `varbinary(16)`, `bit(3)` or `bytea`.
    pub fn of_declared(declared: &str) -> Raw {
        let base = declared
            .split([' ', '('])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bytea" => {
                Raw::Binary
            }
            "bit" => Raw::Bit,
            _ => Raw::Plain,
        }
    }
}

/// `0x41FF`, the form binary values are read in.
pub fn hex_text(bytes: &[u8]) -> Value {
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    Value::Text(format!("0x{hex}"))
}

/// The bytes of `0x41FF` (or PostgreSQL's `\x41ff`); `None` for other text.
pub fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("\\x"))?;
    if hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

/// A MySQL `BIT(n)` value: its bytes are a big-endian number.
pub fn bit_value(bytes: &[u8]) -> Value {
    let n = bytes.iter().fold(0u64, |n, &b| (n << 8) | u64::from(b));
    match i64::try_from(n) {
        Ok(n) => Value::Int(n),
        Err(_) => Value::Decimal(n.to_string()),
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
        Err(e) => return hex_text(e.as_bytes()),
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
        // SQLite writes a large or small REAL with an exponent.
        DataType::Decimal { .. } => Value::decimal(&s).or_else(|| {
            let f = s.parse::<f64>().ok().filter(|f| f.is_finite())?;
            Value::decimal(&f.to_string())
        }),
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
        // The same text as `Display`, without going through the formatter.
        Value::Int(n) => Some(n.to_string()),
        Value::Decimal(s) | Value::Text(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// One row in PostgreSQL `COPY` text format: tab-separated, `\N` for NULL,
/// backslash, tab, newline and carriage return escaped.
pub fn copy_text_row(row: &[Value], out: &mut Vec<u8>) {
    for (i, v) in row.iter().enumerate() {
        if i > 0 {
            out.push(b'\t');
        }
        match v {
            Value::Null => out.extend_from_slice(b"\\N"),
            Value::Int(n) => out.extend_from_slice(n.to_string().as_bytes()),
            Value::Decimal(s) | Value::Text(s) => copy_escape(s, out),
            other => copy_escape(&other.to_string(), out),
        }
    }
    out.push(b'\n');
}

fn copy_escape(s: &str, out: &mut Vec<u8>) {
    for &b in s.as_bytes() {
        match b {
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            _ => out.push(b),
        }
    }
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
        let row = [
            Value::Text("a\tb\\c\n".into()),
            Value::Null,
            Value::Int(-3),
            Value::Bool(true),
        ];
        let mut copy = Vec::new();
        copy_text_row(&row, &mut copy);
        assert_eq!(
            String::from_utf8(copy).unwrap(),
            "a\\tb\\\\c\\n\t\\N\t-3\ttrue\n"
        );
    }
}
