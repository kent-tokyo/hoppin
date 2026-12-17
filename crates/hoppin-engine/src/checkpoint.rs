//! Checkpoints for incremental loads (`db-input` with `incremental`).
//!
//! A `db-input` step with `incremental = "更新日時"` reads only the rows whose
//! value in that column is above the highest value of the last successful
//! run. The highest values are kept in a state file next to the definition
//! (`売上.hoppin.toml` → `売上.hoppin.state.json`) and are saved only after
//! every output has committed, so a failed run reads the same rows again.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hoppin_core::data::Value;
use rust_decimal::Decimal;
use serde_json::{Map, Value as Json, json};

/// The state file of a definition file.
pub fn state_file(definition: &Path) -> PathBuf {
    let name = definition
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name.strip_suffix(".toml").unwrap_or(&name);
    definition.with_file_name(format!("{stem}.state.json"))
}

/// A saved highest value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub column: String,
    /// The value as text (ISO for dates and timestamps).
    pub value: String,
    /// A number: compared and written unquoted.
    pub numeric: bool,
}

impl Mark {
    /// `WHERE` condition for the rows after this mark; `ident` quotes the
    /// column, `lit` quotes a text value.
    pub fn condition(&self, ident: &str, lit: impl Fn(&str) -> String) -> String {
        if self.numeric {
            format!("{ident} > {}", self.value)
        } else {
            format!("{ident} > {}", lit(&self.value))
        }
    }
}

/// One incremental input in a run.
#[derive(Debug, Clone)]
pub struct Point {
    pub step: String,
    pub column: String,
    /// From the last successful run (`None`: read everything).
    pub since: Option<Mark>,
    /// Highest value read in this run.
    pub max: Arc<Mutex<Option<Value>>>,
}

impl Point {
    /// Takes `v` into account for the highest value.
    pub fn see(&self, v: &Value) {
        if matches!(v, Value::Null) {
            return;
        }
        let mut max = self.max.lock().expect("not poisoned");
        if max
            .as_ref()
            .is_none_or(|m| compare(v, m) == Ordering::Greater)
        {
            *max = Some(v.clone());
        }
    }

    /// The mark to save: this run's highest value, or the old mark when no
    /// row was read.
    pub fn next(&self) -> Option<Mark> {
        let max = self.max.lock().expect("not poisoned").clone();
        match max {
            Some(v) => Some(Mark {
                column: self.column.clone(),
                numeric: matches!(v, Value::Int(_) | Value::Decimal(_) | Value::Float(_)),
                value: v.to_string(),
            }),
            None => self.since.clone(),
        }
    }
}

fn number(v: &Value) -> Option<Decimal> {
    match v {
        Value::Int(i) => Some(Decimal::from(*i)),
        Value::Decimal(s) => s.parse().ok(),
        Value::Float(f) => Decimal::try_from(*f).ok(),
        _ => None,
    }
}

/// Order of two values of one column: numbers by value, everything else by
/// text (ISO dates and timestamps sort as text).
pub fn compare(a: &Value, b: &Value) -> Ordering {
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

/// Reads the marks saved in `path` (none when the file does not exist).
pub fn load(path: &Path) -> Result<Vec<(String, Mark)>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let bad = || {
        format!(
            "{} is not a Hoppin state file; delete it to read everything again",
            path.display()
        )
    };
    let json: Json = serde_json::from_str(&text).map_err(|_| bad())?;
    let steps = json
        .get("checkpoints")
        .and_then(Json::as_object)
        .ok_or_else(bad)?;
    steps
        .iter()
        .map(|(step, m)| {
            let get = |k: &str| m.get(k).and_then(Json::as_str).map(str::to_string);
            Ok((
                step.clone(),
                Mark {
                    column: get("column").ok_or_else(bad)?,
                    value: get("value").ok_or_else(bad)?,
                    numeric: m.get("numeric").and_then(Json::as_bool).unwrap_or(false),
                },
            ))
        })
        .collect()
}

/// Writes `marks` to `path`, keeping marks of steps not in this run.
pub fn save(path: &Path, marks: &[(String, Mark)]) -> Result<(), String> {
    let mut all = load(path).unwrap_or_default();
    for (step, m) in marks {
        all.retain(|(s, _)| s != step);
        all.push((step.clone(), m.clone()));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut steps = Map::new();
    for (step, m) in all {
        steps.insert(
            step,
            json!({"column": m.column, "value": m.value, "numeric": m.numeric}),
        );
    }
    let text = serde_json::to_string_pretty(&json!({ "checkpoints": steps }))
        .expect("serializable")
        + "\n";
    // Write then rename, so a crash never leaves half a file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::date::Date;

    #[test]
    fn names_and_order() {
        assert_eq!(
            state_file(Path::new("jobs/売上.hoppin.toml")),
            Path::new("jobs/売上.hoppin.state.json")
        );
        assert_eq!(
            compare(&Value::Int(9), &Value::Decimal("10.5".into())),
            Ordering::Less
        );
        assert_eq!(
            compare(
                &Value::Date(Date::new(2026, 12, 1).unwrap()),
                &Value::Date(Date::new(2026, 11, 30).unwrap())
            ),
            Ordering::Greater
        );
        let p = Point {
            step: "s".into(),
            column: "id".into(),
            since: None,
            max: Arc::default(),
        };
        assert_eq!(p.next(), None);
        for v in [Value::Int(3), Value::Null, Value::Int(12), Value::Int(7)] {
            p.see(&v);
        }
        let m = p.next().unwrap();
        assert_eq!((m.value.as_str(), m.numeric), ("12", true));
        assert_eq!(m.condition("\"id\"", |s| format!("'{s}'")), "\"id\" > 12");
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("hoppin-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.hoppin.state.json");
        let _ = std::fs::remove_file(&path);
        assert_eq!(load(&path).unwrap(), []);
        let m = |c: &str, v: &str, n| Mark {
            column: c.into(),
            value: v.into(),
            numeric: n,
        };
        save(
            &path,
            &[("注文".into(), m("更新日時", "2026-12-01 10:00:00", false))],
        )
        .unwrap();
        save(&path, &[("顧客".into(), m("id", "42", true))]).unwrap();
        let all = load(&path).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(
            all.iter()
                .find(|(s, _)| s == "注文")
                .unwrap()
                .1
                .condition("t", |s| format!("'{s}'")),
            "t > '2026-12-01 10:00:00'"
        );
        std::fs::write(&path, "{}").unwrap();
        assert!(load(&path).unwrap_err().contains("delete it"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
