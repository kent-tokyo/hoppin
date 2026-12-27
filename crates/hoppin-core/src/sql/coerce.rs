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
use crate::number::{parse_leading_point, parse_number};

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
                return if n.contains("WITH TIME ZONE")
                    || n.contains("WITH LOCAL TIME ZONE")
                    || n.contains("TZ")
                {
                    ColumnType::Other
                } else {
                    ColumnType::Timestamp
                };
            }
            _ => {}
        }
        if n.contains("INT")
            && !n.contains("INTERVAL")
            && !n.contains("POINT")
            && !n.contains("RANGE")
        {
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
    let number = || {
        parse_number(raw)
            .or_else(|| parse_leading_point(raw))
            .ok_or_else(|| format!("{raw:?} is not a number (the column is {ty})"))
    };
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
            let fitted = fit_decimal(&n, precision, scale)
                .map_err(|why| format!("{raw:?} {why} (the column is {ty})"))?;
            // The value loaded must be the value read: only zeros may be
            // dropped. Checked here so no later change can round silently.
            if canonical(&fitted) != canonical(&n) {
                return Err(format!(
                    "{raw:?} would be loaded as {fitted} (the column is {ty})"
                ));
            }
            Ok(Value::Decimal(fitted))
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
            .ok_or_else(|| {
                format!(
                    "{raw:?} is not a date (the column is {ty}){}",
                    zero_date_hint(raw)
                )
            }),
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
            .ok_or_else(|| {
                if has_offset(raw) {
                    format!(
                        "{raw:?} has a time zone offset, but the column is {ty}, which has none; \
                         convert it in the query to the time zone you want, without the offset"
                    )
                } else {
                    format!(
                        "{raw:?} is not a date and time (the column is {ty}){}",
                        zero_date_hint(raw)
                    )
                }
            }),
    }
}

/// What to do about MySQL's zero date.
fn zero_date_hint(raw: &str) -> &'static str {
    if raw.starts_with("0000-00-00") {
        "; MySQL's zero date is no date: make it empty first, for example \
         NULLIF(column, '0000-00-00') in the query"
    } else {
        ""
    }
}

/// Whether `raw` is a date and time followed by `+09:00`, `+00` or `Z`.
pub fn has_offset(raw: &str) -> bool {
    let raw = raw.trim();
    let time = raw.strip_suffix(['Z', 'z']).or_else(|| {
        let i = raw.rfind(['+', '-'])?;
        let digits = raw[i + 1..].replace(':', "");
        (matches!(digits.len(), 2 | 4) && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| &raw[..i])
    });
    time.is_some_and(|t| parse_timestamp(t).is_some())
}

/// A plain decimal (`-0012.300`) without its insignificant zeros
/// (`-12.3`), so equal numbers have equal text. Zero has no sign.
pub fn canonical(n: &str) -> String {
    let (negative, digits) = match n.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, n.strip_prefix('+').unwrap_or(n)),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let int = int.trim_start_matches('0');
    let frac = frac.trim_end_matches('0');
    let mut out = String::with_capacity(n.len());
    if negative && !(int.is_empty() && frac.is_empty()) {
        out.push('-');
    }
    out.push_str(if int.is_empty() { "0" } else { int });
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// Check that a plain decimal survives being stored as a binary double,
/// which is how SQLite keeps `DECIMAL` / `NUMERIC` values (REAL affinity).
/// A double keeps every decimal of up to 15 significant digits, and many
/// (not all) of 16 or 17, so the value is checked digit by digit: it must
/// read back the same. `9007199254740993` would become `9007199254740992`,
/// so it is refused instead of stored changed.
pub fn check_binary_float(n: &str) -> Result<(), String> {
    let want = canonical(n);
    let stored = want
        .parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
        .map(|f| canonical(&format!("{f}")));
    match stored {
        Some(got) if got == want => Ok(()),
        Some(got) => Err(format!(
            "{n} cannot be stored exactly as a binary floating-point number \
             (it would become {got})"
        )),
        None => Err(format!("{n} is too large for a floating-point number")),
    }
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
    let (int, mut frac) = (int.to_string(), frac.to_string());
    if let Some(s) = scale {
        let s = s as usize;
        // Every digit of the source is significant: `12345678901234.567`
        // is refused, never rounded, however many digits it has. (Excel
        // cells arrive already shown with Excel's 15 digits, so binary
        // noise such as 0.30000000000000004 never reaches this point from
        // a spreadsheet; in a CSV file it is a value with 17 decimals.)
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
        for zoned in [
            "TIMESTAMP(6) WITH TIME ZONE",
            "TIMESTAMP(6) WITH LOCAL TIME ZONE",
        ] {
            assert_eq!(ColumnType::from_declared(zoned), ColumnType::Other);
        }
        let why = coerce(ColumnType::Timestamp, "2026-12-26 17:00:00.5+09:00").unwrap_err();
        assert!(why.contains("time zone offset"), "{why}");
        let why = coerce(ColumnType::Timestamp, "2026-12-26").map(|_| ());
        assert_eq!(why, Ok(()));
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
        let err = |raw: &str| coerce(d, raw).unwrap_err();
        // Every digit counts: trailing zeros are dropped, nothing is rounded,
        // however many significant digits the value has.
        assert_eq!(ok("12345678901234.56"), "12345678901234.56");
        assert_eq!(ok("12345678901234.560"), "12345678901234.56");
        assert_eq!(ok("10000000000000.01"), "10000000000000.01");
        assert_eq!(ok("10000000000000.010"), "10000000000000.01");
        assert_eq!(ok("10000000000000.0100000"), "10000000000000.01");
        assert!(err("12345678901234.567").contains("would be rounded"));
        assert!(err("0.30000000000000004").contains("would be rounded"));
        assert!(err("1234.5600000000001").contains("would be rounded"));
        assert!(err("9.9999999999999999").contains("would be rounded"));
        // Unlimited precision keeps every digit.
        let any = ColumnType::Decimal {
            precision: None,
            scale: None,
        };
        assert_eq!(
            coerce(any, "12345678901234.5678901").unwrap(),
            Value::Decimal("12345678901234.5678901".into())
        );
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

    #[test]
    fn canonical_and_binary_float() {
        assert_eq!(canonical("-0012.300"), "-12.3");
        assert_eq!(canonical("-0.00"), "0");
        assert_eq!(canonical("1234"), "1234");
        assert_eq!(canonical("+.50"), "0.5");
        assert!(check_binary_float("12345678901234.56").is_ok());
        assert!(check_binary_float("12345678901234.560").is_ok());
        assert!(check_binary_float("0.1").is_ok());
        assert!(check_binary_float("-1234.5").is_ok());
        assert!(check_binary_float("99999999999999.99").is_err());
        let e = check_binary_float("9007199254740993").unwrap_err();
        assert!(e.contains("9007199254740992"), "{e}");
        assert!(check_binary_float("12345678901234.5678").is_err());
    }
}
