//! Converting source text to the target column's type before it is loaded.
//!
//! Business files write amounts as `1,234.00`, `▲234` or `(234)`, and dates
//! as `令和8年11月4日` or `2026/11/04`. Passed as text, some databases reject
//! them, and SQLite stores them as text that `SUM` reads as `1` or `0`. So
//! each value is converted here, by the target column's type, and a value
//! that does not fit (not a number, too many digits, more decimal places
//! than the column keeps) is an error instead of a silently wrong row.

use std::fmt;

use crate::data::Value;
use crate::date::{parse_date, parse_timestamp};
use crate::number::parse_number;

/// What a target column holds, as far as loading is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    /// Whole numbers (`INTEGER`, `BIGINT`, ...).
    Integer,
    /// Exact decimals. `None`: not limited (PostgreSQL `NUMERIC`).
    Decimal {
        precision: Option<u32>,
        scale: Option<u32>,
    },
    /// Binary floating point (`REAL`, `DOUBLE`).
    Float,
    Date,
    /// Date and time without time zone.
    Timestamp,
    /// Text and every other type: loaded as is.
    Other,
}

impl fmt::Display for ColumnType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ColumnType::Integer => f.write_str("INTEGER"),
            ColumnType::Decimal {
                precision: Some(p),
                scale,
            } => write!(f, "DECIMAL({p},{})", scale.unwrap_or(0)),
            ColumnType::Decimal { .. } => f.write_str("DECIMAL"),
            ColumnType::Float => f.write_str("FLOAT"),
            ColumnType::Date => f.write_str("DATE"),
            ColumnType::Timestamp => f.write_str("TIMESTAMP"),
            ColumnType::Other => f.write_str("text"),
        }
    }
}

impl ColumnType {
    /// The type for a declared SQL type such as `DECIMAL(16,2)`,
    /// `NUMERIC`, `BIGINT UNSIGNED`, `DATETIME` or `VARCHAR(20)`. Follows
    /// SQLite's affinity rules for names it does not know, like SQLite
    /// itself (`"INT"` anywhere → integer).
    pub fn from_declared(declared: &str) -> ColumnType {
        let n = declared.trim().to_ascii_uppercase();
        let base = n.split([' ', '(']).next().unwrap_or("");
        let args: Vec<u32> = n
            .split_once('(')
            .and_then(|(_, r)| r.split_once(')'))
            .map(|(a, _)| a.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default();
        match base {
            "DECIMAL" | "NUMERIC" | "DEC" | "NUMBER" | "FIXED" => {
                return match args.as_slice() {
                    [p] => ColumnType::Decimal {
                        precision: Some(*p),
                        scale: Some(0),
                    },
                    [p, s] => ColumnType::Decimal {
                        precision: Some(*p),
                        scale: Some(*s),
                    },
                    _ => ColumnType::Decimal {
                        precision: None,
                        scale: None,
                    },
                };
            }
            "REAL" | "FLOAT" | "DOUBLE" | "FLOAT4" | "FLOAT8" => return ColumnType::Float,
            "DATE" => return ColumnType::Date,
            "DATETIME" | "TIMESTAMP" => {
                return if n.contains("WITH TIME ZONE") || n.contains("TZ") {
                    ColumnType::Other
                } else {
                    ColumnType::Timestamp
                };
            }
            _ => {}
        }
        if n.contains("INT") && !n.contains("INTERVAL") && !n.contains("POINT") {
            ColumnType::Integer
        } else {
            ColumnType::Other
        }
    }

    /// Whether values are numbers (the only columns `SUM` makes sense on).
    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            ColumnType::Integer | ColumnType::Decimal { .. } | ColumnType::Float
        )
    }
}

/// Convert one source value for a column of type `ty`.
///
/// Numbers accept business formats ([`parse_number`]); dates accept the
/// forms of [`parse_date`] (including 和暦). Errors say what is wrong with
/// the value; the caller adds the file, row and column.
pub fn coerce(ty: ColumnType, raw: &str) -> Result<Value, String> {
    let number =
        || parse_number(raw).ok_or_else(|| format!("{raw:?} is not a number (the column is {ty})"));
    match ty {
        ColumnType::Other => Ok(Value::Text(raw.to_string())),
        ColumnType::Integer => {
            let n = number()?;
            let (int, frac) = n.split_once('.').unwrap_or((&n, ""));
            if frac.bytes().any(|b| b != b'0') {
                return Err(format!(
                    "{raw:?} has decimal places, but the column is {ty}"
                ));
            }
            Ok(int
                .parse::<i64>()
                .map(Value::Int)
                .unwrap_or_else(|_| Value::Decimal(int.to_string())))
        }
        ColumnType::Decimal { precision, scale } => {
            let n = number()?;
            fit_decimal(&n, precision, scale)
                .map(Value::Decimal)
                .map_err(|why| format!("{raw:?} {why} (the column is {ty})"))
        }
        ColumnType::Float => match parse_number(raw) {
            Some(n) => Ok(Value::Decimal(n)),
            None => raw
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .map(Value::Float)
                .ok_or_else(|| format!("{raw:?} is not a number (the column is {ty})")),
        },
        ColumnType::Date => parse_date(raw)
            .or_else(|| {
                parse_timestamp(raw)
                    .filter(|t| t.hour == 0 && t.minute == 0 && t.second == 0 && t.nanos == 0)
                    .map(|t| t.date)
            })
            .map(Value::Date)
            .ok_or_else(|| format!("{raw:?} is not a date (the column is {ty})")),
        ColumnType::Timestamp => parse_timestamp(raw)
            .map(Value::Timestamp)
            .or_else(|| {
                parse_date(raw).map(|date| {
                    Value::Timestamp(crate::date::Timestamp {
                        date,
                        hour: 0,
                        minute: 0,
                        second: 0,
                        nanos: 0,
                    })
                })
            })
            .ok_or_else(|| format!("{raw:?} is not a date and time (the column is {ty})")),
    }
}

/// Significant digits Excel keeps for a number.
const EXCEL_DIGITS: usize = 15;

/// Round `int.frac` half up to `digits` significant digits, keeping the
/// integer part whole (only the fraction is shortened) and dropping
/// trailing zeros of the fraction.
fn round_significant(int: &str, frac: &str, digits: usize) -> (String, String) {
    let int = if int.is_empty() { "0" } else { int };
    let lead_int = int.trim_start_matches('0').len();
    // Digits of the fraction to keep.
    let keep = if lead_int > 0 {
        digits.saturating_sub(lead_int)
    } else {
        let zeros = frac.len() - frac.trim_start_matches('0').len();
        zeros + digits
    };
    if keep >= frac.len() {
        return (int.to_string(), frac.to_string());
    }
    let mut all: Vec<u8> = int.bytes().chain(frac.bytes().take(keep)).collect();
    if frac.as_bytes()[keep] >= b'5' {
        let mut i = all.len();
        loop {
            if i == 0 {
                all.insert(0, b'1');
                break;
            }
            i -= 1;
            if all[i] == b'9' {
                all[i] = b'0';
            } else {
                all[i] += 1;
                break;
            }
        }
    }
    let int_len = all.len() - keep;
    let int = String::from_utf8(all[..int_len].to_vec()).expect("ascii digits");
    let frac = String::from_utf8(all[int_len..].to_vec()).expect("ascii digits");
    (int, frac.trim_end_matches('0').to_string())
}

/// Fit a plain decimal (`-1234.50`) to `DECIMAL(precision, scale)`: drop
/// trailing zeros past the scale, and refuse digits the column would round
/// away or could not hold.
fn fit_decimal(n: &str, precision: Option<u32>, scale: Option<u32>) -> Result<String, String> {
    let (sign, digits) = match n.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", n),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let (mut int, mut frac) = (int.to_string(), frac.to_string());
    if let Some(s) = scale {
        let s = s as usize;
        // Spreadsheets store binary floating point and show 15 significant
        // digits, so 0.1 + 0.2 arrives as 0.30000000000000004. Such noise
        // is rounded away like Excel does; a real extra digit is not.
        if frac.len() > s && int.trim_start_matches('0').len() + frac.len() > EXCEL_DIGITS {
            (int, frac) = round_significant(&int, &frac, EXCEL_DIGITS);
        }
        if frac.len() > s {
            if frac[s..].bytes().any(|b| b != b'0') {
                return Err(format!(
                    "has {} decimal places; the column keeps {s}, so it would be rounded",
                    frac.trim_end_matches('0').len()
                ));
            }
            frac.truncate(s);
        }
    }
    if let Some(p) = precision {
        let int_digits = int.trim_start_matches('0').len() as u32;
        let room = p.saturating_sub(scale.unwrap_or(0));
        if int_digits > room {
            return Err(format!(
                "has {int_digits} digits before the decimal point; the column holds {room}"
            ));
        }
    }
    let mut out = format!("{sign}{int}");
    if !frac.is_empty() {
        out.push('.');
        out.push_str(&frac);
    }
    if out
        .trim_start_matches('-')
        .bytes()
        .all(|b| b == b'0' || b == b'.')
    {
        out = out.trim_start_matches('-').to_string();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::date::Date;

    fn dec(p: u32, s: u32) -> ColumnType {
        ColumnType::Decimal {
            precision: Some(p),
            scale: Some(s),
        }
    }

    #[test]
    fn declared_types() {
        assert_eq!(ColumnType::from_declared("DECIMAL(16,2)"), dec(16, 2));
        assert_eq!(ColumnType::from_declared("numeric(10)"), dec(10, 0));
        assert_eq!(
            ColumnType::from_declared("NUMERIC"),
            ColumnType::Decimal {
                precision: None,
                scale: None
            }
        );
        assert_eq!(
            ColumnType::from_declared("bigint unsigned"),
            ColumnType::Integer
        );
        assert_eq!(ColumnType::from_declared("INTEGER"), ColumnType::Integer);
        assert_eq!(ColumnType::from_declared("double"), ColumnType::Float);
        assert_eq!(ColumnType::from_declared("DATE"), ColumnType::Date);
        assert_eq!(ColumnType::from_declared("datetime"), ColumnType::Timestamp);
        assert_eq!(
            ColumnType::from_declared("timestamp with time zone"),
            ColumnType::Other
        );
        assert_eq!(ColumnType::from_declared("VARCHAR(20)"), ColumnType::Other);
        assert_eq!(ColumnType::from_declared(""), ColumnType::Other);
        assert_eq!(ColumnType::from_declared("POINT"), ColumnType::Other);
    }

    #[test]
    fn amounts() {
        let d = dec(16, 2);
        let ok = |raw: &str| match coerce(d, raw).unwrap() {
            Value::Decimal(s) => s,
            v => panic!("{v:?}"),
        };
        assert_eq!(ok("1,234.00"), "1234.00");
        assert_eq!(ok("▲234"), "-234");
        assert_eq!(ok("(1,000)"), "-1000");
        assert_eq!(ok("¥1,234"), "1234");
        assert_eq!(ok("1.500"), "1.50");
        assert_eq!(ok("-0.00"), "0.00");
        assert_eq!(ok("99999999999999.99"), "99999999999999.99");
        // Floating point noise from spreadsheets is rounded like Excel shows it.
        assert_eq!(ok("0.30000000000000004"), "0.3");
        assert_eq!(ok("1234.5600000000001"), "1234.56");
        assert_eq!(ok("-34.549999999999997"), "-34.55");
        assert_eq!(ok("9.9999999999999999"), "10");
        let err = |raw: &str| coerce(d, raw).unwrap_err();
        assert!(
            err("1.005").contains("would be rounded"),
            "{}",
            err("1.005")
        );
        assert!(err("123456789012345").contains("holds 14"));
        assert!(err("abc").contains("not a number"));
        assert!(err("1,23").contains("not a number"));
    }

    #[test]
    fn integers_floats_dates() {
        assert_eq!(
            coerce(ColumnType::Integer, "1,234").unwrap(),
            Value::Int(1234)
        );
        assert_eq!(
            coerce(ColumnType::Integer, "▲5.00").unwrap(),
            Value::Int(-5)
        );
        assert!(coerce(ColumnType::Integer, "1.5").is_err());
        assert_eq!(
            coerce(ColumnType::Integer, "99999999999999999999").unwrap(),
            Value::Decimal("99999999999999999999".into())
        );
        assert_eq!(
            coerce(ColumnType::Float, "1e3").unwrap(),
            Value::Float(1000.0)
        );
        assert!(coerce(ColumnType::Float, "NaN").is_err());
        let day = Date::new(2026, 11, 4).unwrap();
        for raw in [
            "令和8年11月4日",
            "R8.11.4",
            "2026/11/04",
            "20261104",
            "2026-11-04 00:00:00",
        ] {
            assert_eq!(
                coerce(ColumnType::Date, raw).unwrap(),
                Value::Date(day),
                "{raw}"
            );
        }
        assert!(coerce(ColumnType::Date, "2026-11-04 09:30").is_err());
        assert!(coerce(ColumnType::Date, "11月").is_err());
        assert_eq!(
            coerce(ColumnType::Timestamp, "令和8年11月4日")
                .unwrap()
                .to_string(),
            "2026-11-04 00:00:00"
        );
        assert_eq!(
            coerce(ColumnType::Other, "0001").unwrap(),
            Value::Text("0001".into())
        );
    }
}
