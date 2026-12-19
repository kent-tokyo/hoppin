//! The `mask` step: replaces personal data with made-up values (Apache
//! Hop's Mask fields with masking patterns).
//!
//! Each column gets a prefix, a running number (or a random UUID) and a
//! suffix: `fn1000`, `fn1001`, ... With `remember`, the same value always
//! gets the same masked value within a run, also across the columns that
//! name the same `pattern`. Empty values and NULL stay as they are.

use std::collections::HashMap;
use std::fmt::Write as _;

use hoppin_core::data::{DataError, DataType, Location, Row, Schema, Value};
use rust_decimal::Decimal;
use std::str::FromStr;

use crate::transform::{Outcome, Transform};

/// What a masked value is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskValue {
    /// Prefix, a running number or a UUID, suffix.
    Synthetic,
    /// Always NULL.
    Null,
    /// Always empty text.
    Empty,
}

/// One masked column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskColumn {
    pub column: String,
    /// Columns with the same pattern share remembered values and their
    /// running number. Default: the column's name.
    pub pattern: Option<String>,
    pub prefix: String,
    pub suffix: String,
    pub start: i64,
    /// A random UUID instead of a running number (text columns only).
    pub uuid: bool,
    pub value: MaskValue,
    /// The same value gets the same masked value (Hop: storage in memory).
    pub remember: bool,
    /// Compare values without surrounding spaces.
    pub trim: bool,
    /// Compare values ignoring case.
    pub ignore_case: bool,
}

impl MaskColumn {
    pub fn new(column: &str) -> MaskColumn {
        MaskColumn {
            column: column.to_string(),
            pattern: None,
            prefix: String::new(),
            suffix: String::new(),
            start: 1,
            uuid: false,
            value: MaskValue::Synthetic,
            remember: false,
            trim: false,
            ignore_case: false,
        }
    }
}

const EXAMPLE: &str =
    "columns = [{ column = \"name\", prefix = \"fn\", start = 1, remember = true }]";

/// `columns = [{ column = "...", ... }, ...]`.
pub fn parse(v: &toml::Value, what: &str) -> Result<Vec<MaskColumn>, String> {
    let toml::Value::Array(list) = v else {
        return Err(format!(
            "{what}: `columns` is a list of columns to mask, for example {EXAMPLE}"
        ));
    };
    if list.is_empty() {
        return Err(format!("{what}: `columns` is empty; for example {EXAMPLE}"));
    }
    let mut out: Vec<MaskColumn> = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let w = format!("{what}: columns[{}]", i + 1);
        let t = match item {
            toml::Value::String(s) => {
                out.push(MaskColumn::new(s));
                continue;
            }
            toml::Value::Table(t) => t,
            _ => return Err(format!("{w}: write {{ column = \"...\" }}; {EXAMPLE}")),
        };
        let get = |k: &str| t.get(k).or_else(|| t.get(&k.replace('-', "_")));
        let text = |k: &str| -> Result<Option<String>, String> {
            match get(k) {
                None => Ok(None),
                Some(toml::Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("{w}: `{k}` is text, for example {k} = \"x\"")),
            }
        };
        let flag = |k: &str| -> Result<bool, String> {
            match get(k) {
                None => Ok(false),
                Some(toml::Value::Boolean(b)) => Ok(*b),
                Some(_) => Err(format!("{w}: `{k}` is true or false")),
            }
        };
        for k in t.keys() {
            let k2 = k.replace('_', "-");
            const KEYS: [&str; 10] = [
                "column",
                "pattern",
                "prefix",
                "suffix",
                "start",
                "token",
                "value",
                "remember",
                "trim",
                "ignore-case",
            ];
            if !KEYS.contains(&k2.as_str()) {
                return Err(format!(
                    "{w}: unknown key `{k}` (keys: {})",
                    KEYS.join(", ")
                ));
            }
        }
        let Some(column) = text("column")? else {
            return Err(format!("{w} needs `column`; {EXAMPLE}"));
        };
        let mut c = MaskColumn::new(&column);
        c.pattern = text("pattern")?;
        c.prefix = text("prefix")?.unwrap_or_default();
        c.suffix = text("suffix")?.unwrap_or_default();
        c.start = match get("start") {
            None => 1,
            Some(toml::Value::Integer(i)) => *i,
            Some(_) => {
                return Err(format!(
                    "{w}: `start` is a whole number, for example start = 1"
                ));
            }
        };
        c.uuid = match text("token")?.as_deref() {
            None | Some("sequence") => false,
            Some("uuid") => true,
            Some(o) => {
                return Err(format!(
                    "{w}: unknown `token = \"{o}\"` (sequence: a running number; uuid: a random UUID)"
                ));
            }
        };
        c.value = match text("value")?.as_deref() {
            None | Some("synthetic") => MaskValue::Synthetic,
            Some("null") => MaskValue::Null,
            Some("empty") => MaskValue::Empty,
            Some(o) => {
                return Err(format!(
                    "{w}: unknown `value = \"{o}\"` (synthetic: prefix, number and suffix; null; empty)"
                ));
            }
        };
        c.remember = flag("remember")?;
        c.trim = flag("trim")?;
        c.ignore_case = flag("ignore-case")?;
        if out.iter().any(|o| o.column == c.column) {
            return Err(format!("{w}: column `{}` is masked twice", c.column));
        }
        out.push(c);
    }
    Ok(out)
}

/// The `columns = [...]` lines of a definition file.
pub fn to_toml(columns: &[MaskColumn], q: impl Fn(&str) -> String) -> String {
    let mut o = String::from("columns = [\n");
    for c in columns {
        let mut parts = vec![format!("column = {}", q(&c.column))];
        if let Some(p) = &c.pattern {
            parts.push(format!("pattern = {}", q(p)));
        }
        if !c.prefix.is_empty() {
            parts.push(format!("prefix = {}", q(&c.prefix)));
        }
        if !c.suffix.is_empty() {
            parts.push(format!("suffix = {}", q(&c.suffix)));
        }
        if c.start != 1 {
            parts.push(format!("start = {}", c.start));
        }
        if c.uuid {
            parts.push("token = \"uuid\"".into());
        }
        match c.value {
            MaskValue::Synthetic => {}
            MaskValue::Null => parts.push("value = \"null\"".into()),
            MaskValue::Empty => parts.push("value = \"empty\"".into()),
        }
        for (k, b) in [
            ("remember", c.remember),
            ("trim", c.trim),
            ("ignore-case", c.ignore_case),
        ] {
            if b {
                parts.push(format!("{k} = true"));
            }
        }
        let _ = writeln!(o, "  {{ {} }},", parts.join(", "));
    }
    o.push_str("]\n");
    o
}

/// Remembered values and the next number of one pattern.
#[derive(Default)]
struct Store {
    seen: HashMap<String, String>,
    next: Option<i64>,
}

pub struct Mask {
    columns: Vec<MaskColumn>,
    idx: Vec<usize>,
    types: Vec<DataType>,
    /// Running numbers of the columns that do not remember.
    counters: Vec<i64>,
    stores: HashMap<String, Store>,
}

impl Mask {
    pub fn new(columns: Vec<MaskColumn>) -> Mask {
        let counters = columns.iter().map(|c| c.start).collect();
        Mask {
            columns,
            idx: Vec::new(),
            types: Vec::new(),
            counters,
            stores: HashMap::new(),
        }
    }

    fn masked(&mut self, i: usize, value: &Value) -> Result<Value, String> {
        let c = &self.columns[i];
        match c.value {
            MaskValue::Null => return Ok(Value::Null),
            MaskValue::Empty => return Ok(Value::Text(String::new())),
            MaskValue::Synthetic => {}
        }
        let Some(mut key) = canonical(value) else {
            return Ok(value.clone());
        };
        if c.trim {
            key = key.trim().to_string();
        }
        if c.ignore_case {
            key = key.to_lowercase();
        }
        if key.is_empty() {
            return Ok(value.clone());
        }
        let token = if c.uuid || c.remember {
            None
        } else {
            let n = self.counters[i];
            self.counters[i] = n.saturating_add(1);
            Some(n)
        };
        let ty = self.types[i];
        let text = |c: &MaskColumn, token: &str| match ty {
            DataType::String => format!("{}{token}{}", c.prefix, c.suffix),
            _ => token.to_string(),
        };
        if !c.remember {
            let t = match token {
                Some(n) => n.to_string(),
                None => uuid(),
            };
            return typed(&text(c, &t), ty);
        }
        let pattern = c.pattern.clone().unwrap_or_else(|| c.column.clone());
        let store = self.stores.entry(pattern).or_default();
        if let Some(t) = store.seen.get(&key) {
            return typed(&text(c, t), ty);
        }
        let t = if c.uuid {
            uuid()
        } else {
            let n = store.next.unwrap_or(c.start);
            store.next = Some(n.saturating_add(1));
            n.to_string()
        };
        store.seen.insert(key, t.clone());
        typed(&text(c, &t), ty)
    }
}

/// The value as masking compares it: numbers without the zeros a format
/// adds; `None` for NULL.
fn canonical(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Decimal(d) => Some(
            Decimal::from_str(d)
                .map(|d| d.normalize().to_string())
                .unwrap_or_else(|_| d.clone()),
        ),
        Value::Float(f) if f.is_finite() => Some(
            Decimal::from_str(&f.to_string())
                .map(|d| d.normalize().to_string())
                .unwrap_or_else(|_| f.to_string()),
        ),
        other => Some(other.to_string()),
    }
}

fn typed(text: &str, ty: DataType) -> Result<Value, String> {
    Ok(match ty {
        DataType::String => Value::Text(text.to_string()),
        DataType::Integer => Value::Int(
            text.parse()
                .map_err(|_| format!("`{text}` is not a whole number"))?,
        ),
        DataType::Decimal { .. } => {
            Value::decimal(text).ok_or_else(|| format!("`{text}` is not a number"))?
        }
        DataType::Float => Value::Float(
            text.parse()
                .map_err(|_| format!("`{text}` is not a number"))?,
        ),
        other => return Err(format!("cannot put a masked value into a {other:?} column")),
    })
}

/// A random (version 4) UUID.
fn uuid() -> String {
    let a = fastrand::u64(..);
    let b = fastrand::u64(..);
    let a = (a & 0xffff_ffff_ffff_0fff) | 0x4000;
    let b = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xffff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

impl Transform for Mask {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.idx.clear();
        self.types.clear();
        for c in &self.columns {
            let i = input.index_of(&c.column).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    crate::suggest::unknown_column(&c.column, input),
                )
            })?;
            let ty = input.fields[i].ty;
            let fits = match c.value {
                MaskValue::Null => true,
                MaskValue::Empty => ty == DataType::String,
                MaskValue::Synthetic if c.uuid => ty == DataType::String,
                MaskValue::Synthetic => matches!(
                    ty,
                    DataType::String
                        | DataType::Integer
                        | DataType::Decimal { .. }
                        | DataType::Float
                ),
            };
            if !fits {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "column `{}` is {}; {} only fits a text column{}",
                        c.column,
                        crate::definition::type_text(ty),
                        match c.value {
                            MaskValue::Empty => "value = \"empty\"",
                            _ if c.uuid => "token = \"uuid\"",
                            _ => "a masked value",
                        },
                        if c.uuid || c.value == MaskValue::Empty {
                            ""
                        } else {
                            " or a number column"
                        }
                    ),
                ));
            }
            self.idx.push(i);
            self.types.push(ty);
        }
        Ok(input.clone())
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for k in 0..self.columns.len() {
            let i = self.idx[k];
            match self.masked(k, &row.values[i]) {
                Ok(v) => row.values[i] = v,
                Err(e) => {
                    // No original value stays in a rejected row.
                    for &j in &self.idx[k..] {
                        row.values[j] = Value::Null;
                    }
                    let column = self.columns[k].column.clone();
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("mask `{column}`: {e}"),
                        column: Some(column),
                    });
                }
            }
        }
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::Field;

    fn run(columns: Vec<MaskColumn>, schema: Schema, rows: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
        let mut m = Mask::new(columns);
        m.output_schema(&schema).unwrap();
        rows.into_iter()
            .map(|values| match m.apply(Row { row: 1, values }).unwrap() {
                Outcome::Keep(r) => r.values,
                _ => panic!("kept"),
            })
            .collect()
    }

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn running_numbers_with_and_without_memory() {
        let schema = Schema::new(vec![
            Field::new("name", DataType::String),
            Field::new("tel", DataType::String),
        ]);
        let mut name = MaskColumn::new("name");
        name.prefix = "fn".into();
        name.start = 1000;
        name.remember = true;
        name.trim = true;
        name.ignore_case = true;
        let mut tel = MaskColumn::new("tel");
        tel.prefix = "tel".into();
        let out = run(
            vec![name, tel],
            schema,
            vec![
                vec![text("Matt"), text("1")],
                vec![text(" MATT "), text("1")],
                vec![text("Ann"), text("")],
                vec![Value::Null, Value::Null],
            ],
        );
        assert_eq!(out[0], vec![text("fn1000"), text("tel1")]);
        assert_eq!(out[1], vec![text("fn1000"), text("tel2")]);
        assert_eq!(out[2], vec![text("fn1001"), text("")]);
        assert_eq!(out[3], vec![Value::Null, Value::Null]);
    }

    #[test]
    fn columns_share_a_pattern() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::Integer),
            Field::new(
                "b",
                DataType::Decimal {
                    precision: 9,
                    scale: 2,
                },
            ),
        ]);
        let col = |n: &str| {
            let mut c = MaskColumn::new(n);
            c.pattern = Some("nr".into());
            c.start = 500;
            c.remember = true;
            c.prefix = "x".into();
            c
        };
        let out = run(
            vec![col("a"), col("b")],
            schema,
            vec![
                vec![Value::Int(42), Value::Decimal("42.00".into())],
                vec![Value::Int(7), Value::Decimal("7.50".into())],
            ],
        );
        assert_eq!(out[0], vec![Value::Int(500), Value::Decimal("500".into())]);
        assert_eq!(out[1], vec![Value::Int(501), Value::Decimal("502".into())]);
    }

    #[test]
    fn uuid_and_fixed_values() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
            Field::new("c", DataType::Integer),
        ]);
        let mut a = MaskColumn::new("a");
        a.uuid = true;
        let mut b = MaskColumn::new("b");
        b.value = MaskValue::Empty;
        let mut c = MaskColumn::new("c");
        c.value = MaskValue::Null;
        let out = run(
            vec![a, b, c],
            schema,
            vec![vec![text("x"), text("y"), Value::Int(3)]],
        );
        let Value::Text(u) = &out[0][0] else { panic!() };
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert_eq!(out[0][1..], [text(""), Value::Null]);
    }

    #[test]
    fn wrong_column_types_are_refused() {
        let schema = Schema::new(vec![Field::new("d", DataType::Date)]);
        let mut m = Mask::new(vec![MaskColumn::new("d")]);
        let e = m.output_schema(&schema).unwrap_err().to_string();
        assert!(e.contains("column `d` is date"), "{e}");
    }

    #[test]
    fn toml_round_trip() {
        let v: toml::Table = toml::from_str(
            r#"columns = [{ column = "n", prefix = "fn", start = 7, remember = true, ignore-case = true }, "m"]"#,
        )
        .unwrap();
        let cols = parse(&v["columns"], "step").unwrap();
        let text = to_toml(&cols, |s| format!("{s:?}"));
        let back: toml::Table = toml::from_str(&text).unwrap();
        assert_eq!(parse(&back["columns"], "step").unwrap(), cols);
        assert!(parse(&toml::Value::Array(vec![]), "step").is_err());
    }
}
