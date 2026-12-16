//! `--add-column NAME=VALUE`: columns that are not in the source files but
//! are loaded with every row, such as the time of the load in a chosen time
//! zone (`LOADED_AT=now(Asia/Shanghai)`) or the source file name.
//!
//! The run's values are fixed once, before reading: every row of one run
//! gets the same `now`, so the rows of one load can be found again.
//! Expressions and calculations on other columns are left to the transform
//! steps (0.3.0).

use chrono::{DateTime, Local, Utc};

use crate::tz::{Zone, parse_zone};

/// What an added column holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Time of the run; `offset`: append `+08:00`.
    Now {
        zone: Option<Zone>,
        offset: bool,
    },
    /// Date of the run.
    Today {
        zone: Option<Zone>,
    },
    /// Source file name without its directory.
    File,
    /// Source file path as given on the command line.
    Path,
    /// Sheet name (empty for CSV files).
    Sheet,
    LoadId,
    Text(String),
}

/// One `--add-column NAME=VALUE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddColumn {
    pub name: String,
    pub kind: Kind,
    /// The VALUE as given, for the dry run and the load fingerprint.
    pub spec: String,
}

/// Parse `NAME=VALUE`.
pub fn parse(arg: &str) -> Result<AddColumn, String> {
    let err = |why: String| format!("--add-column {arg:?}: {why}");
    let (name, value) = arg
        .split_once('=')
        .ok_or_else(|| err("expected NAME=VALUE, e.g. LOADED_AT=now(Asia/Shanghai)".into()))?;
    let name = name.trim();
    if name.is_empty() {
        return Err(err("the column name is empty".into()));
    }
    let spec = value.trim();
    if let Some(text) = value.strip_prefix("text:") {
        return Ok(AddColumn {
            name: name.into(),
            kind: Kind::Text(text.into()),
            spec: value.into(),
        });
    }
    // `now`, `now(ZONE)`; full-width parentheses are accepted too.
    let normalized = spec.replace('（', "(").replace('）', ")");
    let (word, zone) = match normalized.split_once('(') {
        Some((w, rest)) => {
            let z = rest
                .strip_suffix(')')
                .ok_or_else(|| err("missing ')'".into()))?
                .trim();
            if z.is_empty() {
                (w.trim(), None)
            } else {
                (w.trim(), Some(parse_zone(z).map_err(err)?))
            }
        }
        None => (normalized.as_str(), None),
    };
    let word = word.to_ascii_lowercase();
    let kind = match word.as_str() {
        "now" => Kind::Now {
            zone,
            offset: false,
        },
        "now-tz" => Kind::Now { zone, offset: true },
        "today" => Kind::Today { zone },
        _ if normalized.contains('(') => {
            return Err(err(format!(
                "{word}: only now, now-tz and today take a time zone"
            )));
        }
        "file" => Kind::File,
        "path" => Kind::Path,
        "sheet" => Kind::Sheet,
        "load-id" | "load_id" => Kind::LoadId,
        _ => {
            return Err(err(format!(
                "unknown value {spec:?}: use now, now(ZONE), now-tz(ZONE), today, file, \
                 path, sheet, load-id or text:VALUE"
            )));
        }
    };
    Ok(AddColumn {
        name: name.into(),
        kind,
        spec: spec.into(),
    })
}

/// Check the added names against the loaded columns.
pub fn check(
    added: &[AddColumn],
    columns: &[String],
    sum_columns: &[String],
    period_column: Option<&str>,
) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for a in added {
        if !seen.insert(a.name.as_str()) {
            return Err(format!(
                "--add-column: column {:?} is added more than once",
                a.name
            ));
        }
        if columns.contains(&a.name) {
            return Err(format!(
                "--add-column: column {:?} is also in --columns (read from the files); \
                 give it in one place only",
                a.name
            ));
        }
        if sum_columns.contains(&a.name) {
            return Err(format!(
                "--add-column: column {:?} cannot be a --sum-columns column",
                a.name
            ));
        }
        if period_column == Some(a.name.as_str()) {
            return Err(format!(
                "--add-column: column {:?} is the period column; it must come from the files",
                a.name
            ));
        }
    }
    Ok(())
}

/// The value of an added column for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Fixed(String),
    File,
    Path,
    Sheet,
}

impl Value {
    /// The value for a row of `path` (sheet `sheet`, `None` for CSV).
    pub fn for_file(&self, path: &str, sheet: Option<&str>) -> Option<String> {
        match self {
            Value::Fixed(v) => Some(v.clone()),
            Value::Path => Some(path.to_string()),
            Value::File => Some(
                std::path::Path::new(path)
                    .file_name()
                    .map_or_else(|| path.to_string(), |f| f.to_string_lossy().into_owned()),
            ),
            Value::Sheet => sheet.map(str::to_string),
        }
    }
}

/// An added column with its value for this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub name: String,
    pub value: Value,
    pub spec: String,
}

/// Fix the run's values: `now` is `at` in the column's zone, else in
/// `default_zone`, else in this computer's time zone.
pub fn resolve(
    added: &[AddColumn],
    at: DateTime<Utc>,
    default_zone: Option<Zone>,
    load_id: &str,
) -> Vec<Resolved> {
    added
        .iter()
        .map(|a| {
            let value = match &a.kind {
                Kind::Now { zone, offset } => {
                    let fmt = if *offset {
                        "%Y-%m-%d %H:%M:%S %:z"
                    } else {
                        "%Y-%m-%d %H:%M:%S"
                    };
                    Value::Fixed(format_in(at, zone.or(default_zone), fmt))
                }
                Kind::Today { zone } => {
                    Value::Fixed(format_in(at, zone.or(default_zone), "%Y-%m-%d"))
                }
                Kind::File => Value::File,
                Kind::Path => Value::Path,
                Kind::Sheet => Value::Sheet,
                Kind::LoadId => Value::Fixed(load_id.to_string()),
                Kind::Text(t) => Value::Fixed(t.clone()),
            };
            Resolved {
                name: a.name.clone(),
                value,
                spec: a.spec.clone(),
            }
        })
        .collect()
}

fn format_in(at: DateTime<Utc>, zone: Option<Zone>, fmt: &str) -> String {
    match zone {
        Some(Zone::Named(tz)) => at.with_timezone(&tz).format(fmt).to_string(),
        Some(Zone::Fixed(m)) => {
            let off = chrono::FixedOffset::east_opt(m * 60)
                .unwrap_or_else(|| chrono::FixedOffset::east_opt(0).expect("zero offset"));
            at.with_timezone(&off).format(fmt).to_string()
        }
        None => at.with_timezone(&Local).format(fmt).to_string(),
    }
}

/// Dry-run lines: `-- added column: LOADED_AT = 2026-12-17 08:30:00 (now(Asia/Shanghai))`.
pub fn report(added: &[Resolved]) -> String {
    added
        .iter()
        .map(|a| match &a.value {
            Value::Fixed(v) => format!("-- added column: {} = {v} ({})\n", a.name, a.spec),
            _ => format!("-- added column: {} = {} of each row\n", a.name, a.spec),
        })
        .collect()
}

/// The definitions (not the run's values) for the load fingerprint: a
/// changed definition reloads with `--skip-unchanged`, a new `now` does not.
pub fn label(added: &[AddColumn]) -> String {
    if added.is_empty() {
        return String::new();
    }
    let defs: Vec<String> = added
        .iter()
        .map(|a| format!("{}={}", a.name, a.spec))
        .collect();
    format!("; add {}", defs.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 16, 23, 30, 5).unwrap()
    }

    fn one(spec: &str, default: Option<Zone>) -> Value {
        let a = parse(spec).unwrap();
        resolve(&[a], at(), default, "hoppin-1").remove(0).value
    }

    #[test]
    fn now_in_a_time_zone() {
        assert_eq!(
            one("LOADED_AT=now(Asia/Shanghai)", None),
            Value::Fixed("2026-12-17 07:30:05".into())
        );
        assert_eq!(
            one("LOADED_AT=now(北京时间)", None),
            Value::Fixed("2026-12-17 07:30:05".into())
        );
        assert_eq!(
            one("LOADED_AT=now（JST）", None),
            Value::Fixed("2026-12-17 08:30:05".into())
        );
        assert_eq!(
            one("LOADED_AT=now(UTC)", None),
            Value::Fixed("2026-12-16 23:30:05".into())
        );
        assert_eq!(
            one("LOADED_AT=now-tz(+08:00)", None),
            Value::Fixed("2026-12-17 07:30:05 +08:00".into())
        );
        assert_eq!(
            one("D=today(America/New_York)", None),
            Value::Fixed("2026-12-16".into())
        );
    }

    #[test]
    fn default_zone_is_used_without_one() {
        let jst = parse_zone("JST").ok();
        assert_eq!(
            one("LOADED_AT=now", jst),
            Value::Fixed("2026-12-17 08:30:05".into())
        );
        // The column's own zone wins.
        assert_eq!(
            one("LOADED_AT=now(UTC)", jst),
            Value::Fixed("2026-12-16 23:30:05".into())
        );
    }

    #[test]
    fn other_values() {
        assert_eq!(one("ID=load-id", None), Value::Fixed("hoppin-1".into()));
        assert_eq!(
            one("店舗=text:東京支店", None),
            Value::Fixed("東京支店".into())
        );
        // Everything after `text:` is kept, `=` and spaces too.
        assert_eq!(one("N=text: a=b ", None), Value::Fixed(" a=b ".into()));
        let f = one("SRC=file", None);
        assert_eq!(
            f.for_file("data/売上_202611.xlsx", Some("明細")).as_deref(),
            Some("売上_202611.xlsx")
        );
        assert_eq!(
            one("P=path", None).for_file("data/a.csv", None).as_deref(),
            Some("data/a.csv")
        );
        let s = one("S=sheet", None);
        assert_eq!(s.for_file("a.xlsx", Some("明細")).as_deref(), Some("明細"));
        assert_eq!(s.for_file("a.csv", None), None);
    }

    #[test]
    fn bad_specs() {
        for (spec, want) in [
            ("LOADED_AT", "NAME=VALUE"),
            ("=now", "empty"),
            ("X=yesterday", "unknown value"),
            ("X=now(CST)", "ambiguous"),
            ("X=now(Mars/Base)", "unknown time zone"),
            ("X=file(JST)", "only now"),
            ("X=now(JST", "missing ')'"),
        ] {
            let e = parse(spec).unwrap_err();
            assert!(e.contains(want), "{spec}: {e}");
        }
    }

    #[test]
    fn names_are_checked() {
        let a = |s: &str| parse(s).unwrap();
        let cols = vec!["年月".to_string(), "金額".to_string()];
        let sums = vec!["金額".to_string()];
        assert!(check(&[a("X=now"), a("Y=file")], &cols, &sums, Some("年月")).is_ok());
        for (added, want) in [
            (vec![a("X=now"), a("X=file")], "more than once"),
            (vec![a("金額=text:0")], "also in --columns"),
            (vec![a("S=text:0")], "--sum-columns"),
            (vec![a("P=text:202611")], "period column"),
        ] {
            let sums = vec!["S".to_string()];
            let e = check(&added, &cols, &sums, Some("P")).unwrap_err();
            assert!(e.contains(want), "{e}");
        }
    }

    #[test]
    fn label_has_definitions_not_values() {
        let added = vec![parse("LOADED_AT=now(Asia/Shanghai)").unwrap()];
        assert_eq!(label(&added), "; add LOADED_AT=now(Asia/Shanghai)");
        assert_eq!(label(&[]), "");
        let r = resolve(&added, at(), None, "x");
        assert_eq!(
            report(&r),
            "-- added column: LOADED_AT = 2026-12-17 07:30:05 (now(Asia/Shanghai))\n"
        );
    }
}
