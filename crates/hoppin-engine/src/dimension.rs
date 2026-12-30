//! `dimension` steps: slowly changing dimensions (type 2), as Apache Hop's
//! dimension lookup / update.
//!
//! The current version of every natural key is read from the table when
//! the first row arrives. Each row gets the technical key of its version:
//! a new key gets version 1, a change in a versioned column closes the
//! current version and adds a new one, a change in an `update` column
//! overwrites the current version (`update-all`: every version). The
//! changes are written in one transaction when the run succeeds, together
//! with the outputs; a failed run writes nothing.

use crate::text_of;
use std::collections::HashMap;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_core::number::parse_leading_point;
use hoppin_core::sql::canonical;
use hoppin_core::sql::{ColumnType, Dialect, Session};

use crate::db_step::{connect, runtime};
use crate::transform::{Commit, Outcome, Transform};

/// First and last moment of the versions' validity, as Hop's defaults.
pub const START: &str = "1900-01-01 00:00:00";
pub const END: &str = "2199-12-31 23:59:59";

/// Where the technical key of a new version comes from.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum NewKey {
    /// The table's largest key plus one.
    #[default]
    TableMax,
    /// A random UUID.
    Uuid,
    /// The value of this column of the row.
    Column(String),
}

/// What a `dimension` step does (column pairs are stream column, table
/// column).
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionSpec {
    pub url: String,
    pub table: String,
    /// Natural key.
    pub keys: Vec<(String, String)>,
    /// A change adds a version.
    pub fields: Vec<(String, String)>,
    /// A change overwrites the current version.
    pub update: Vec<(String, String)>,
    /// A change overwrites every version.
    pub update_all: Vec<(String, String)>,
    /// Technical key column of the table.
    pub key: String,
    pub new_key: NewKey,
    /// Column the rows get the technical key in (`key` when `None`).
    pub output: Option<String>,
    pub version: Option<String>,
    /// Empty (with `valid_to`) for a table without history, as Hop's
    /// combination lookup.
    pub valid_from: String,
    pub valid_to: String,
    /// Stream column with the date of a change (the run's start when
    /// `None`).
    pub date: Option<String>,
    pub start: String,
    pub end: String,
    /// Ignore leading and trailing spaces of text values (the default).
    pub trim: bool,
}

fn error(reason: String) -> DataError {
    DataError::new(Location::default(), reason)
}

/// A value as compared with the table: trimmed, and as a number (`1.50` is
/// `1.5`) unless the column holds text, where `001` and `1` differ. NULL and
/// empty text differ too, except where the database stores one as the other.
fn norm(s: Option<&str>, column: Compare) -> Option<String> {
    let s = s?;
    let t = match column {
        // Spaces kept, except those a fixed-length column pads with.
        Compare {
            text: true,
            keep_spaces: true,
            fixed,
            ..
        } => {
            if fixed {
                s.trim_end_matches(' ')
            } else {
                s
            }
        }
        _ => s.trim(),
    };
    if t.is_empty() && column.empty_is_null {
        return None;
    }
    if column.text {
        return Some(t.to_string());
    }
    // Digit by digit: a parsed decimal would round after 28 places and hide
    // a change.
    let plain = match Value::decimal(t) {
        Some(Value::Decimal(d)) => Some(d),
        _ => parse_leading_point(t),
    };
    Some(plain.map_or_else(|| t.to_string(), |d| canonical(&d)))
}

/// How the values of one table column are compared.
#[derive(Debug, Clone, Copy, Default)]
struct Compare {
    /// The column holds text.
    text: bool,
    /// `trim = false`: spaces make values different.
    keep_spaces: bool,
    /// The column is `CHAR(n)`, which pads its values with spaces.
    fixed: bool,
    /// Oracle: empty text is stored as NULL.
    empty_is_null: bool,
}

/// Whether a declared column type holds text.
fn is_text(declared: &str) -> bool {
    let d = declared.to_ascii_lowercase();
    ["char", "text", "clob", "string", "enum"]
        .iter()
        .any(|t| d.contains(t))
}

/// Whether a declared column type pads with spaces (`CHAR`, not `VARCHAR`).
fn is_fixed(declared: &str) -> bool {
    let d = declared.to_ascii_lowercase();
    !d.contains("var")
        && ["char", "nchar", "bpchar", "character"]
            .iter()
            .any(|t| d.starts_with(t))
}

/// Whether `from <= date <= end`. Text that is no date or time is not judged.
fn in_order(from: &str, date: &str, end: &str) -> bool {
    let at = |s: &str| parse_timestamp(s).or_else(|| parse_date(s).map(crate::funcs::midnight));
    let Some(date) = at(date) else { return true };
    at(from).is_none_or(|from| from <= date) && at(end).is_none_or(|end| date <= end)
}

/// One version of a natural key.
struct Current {
    key: Value,
    version: i64,
    from: String,
    to: String,
    /// Normalized values of `fields`, `update`, `update_all`.
    values: Vec<Option<String>>,
    /// The version is not in the table yet: its place in `inserts`.
    pending: Option<usize>,
}

#[derive(Default)]
struct Changes {
    /// Key, version, valid from, valid to, then the stream values of keys,
    /// fields, update and update-all columns.
    inserts: Vec<Vec<Value>>,
    /// Versions to close: key, valid to.
    closes: Vec<(Value, String)>,
    /// Current versions to overwrite: (key as SQL → key, new values of
    /// `update`).
    updates: HashMap<String, (Value, Vec<Value>)>,
    /// Natural keys whose versions all get new `update_all` values.
    /// (natural key → its stream values, new values).
    updates_all: HashMap<String, (Vec<Value>, Vec<Value>)>,
}

pub struct Dimension {
    spec: DimensionSpec,
    key_idx: Vec<usize>,
    field_idx: Vec<usize>,
    date_idx: Option<usize>,
    /// How the natural key columns, then the compared ones, are compared.
    compare: Vec<Compare>,
    /// Versions of each natural key, oldest first.
    current: Option<HashMap<String, Vec<Current>>>,
    next_key: i64,
    key_column: Option<usize>,
    /// Type of the technical key column added to the rows.
    key_type: DataType,
    run_date: String,
    /// The validity columns hold dates without a time.
    date_only: bool,
    changes: Changes,
}

impl Dimension {
    pub fn new(spec: DimensionSpec) -> Dimension {
        Dimension {
            spec,
            key_idx: Vec::new(),
            field_idx: Vec::new(),
            date_idx: None,
            compare: Vec::new(),
            current: None,
            next_key: 0,
            key_column: None,
            key_type: DataType::Integer,
            run_date: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            date_only: false,
            changes: Changes::default(),
        }
    }

    /// Stream / table pairs of the compared columns, in order.
    fn compared(&self) -> impl Iterator<Item = &(String, String)> {
        self.spec
            .fields
            .iter()
            .chain(&self.spec.update)
            .chain(&self.spec.update_all)
    }

    /// The technical key for a new version of this row.
    fn make_key(&mut self, row: &Row) -> Option<Value> {
        match self.spec.new_key {
            NewKey::TableMax => {
                self.next_key += 1;
                Some(Value::Int(self.next_key))
            }
            NewKey::Uuid => Some(Value::Text(crate::funcs::uuid())),
            NewKey::Column(_) => self
                .key_column
                .map(|i| row.values[i].clone())
                .filter(|v| *v != Value::Null),
        }
    }

    fn date(&self, d: String) -> String {
        if self.date_only {
            d.chars().take(10).collect()
        } else {
            d
        }
    }

    /// Reads the current versions (once, at the first row).
    fn load(&mut self) -> Result<(), DataError> {
        let spec = self.spec.clone();
        let loaded = std::thread::spawn(move || -> Result<_, String> {
            runtime()?.block_on(async move {
                let mut db = connect(&spec.url).await?;
                let d = db.dialect();
                let types = db
                    .column_types(&spec.table)
                    .await
                    .map_err(|e| format!("cannot read the columns of {}: {e}", spec.table))?;
                if types.is_empty() {
                    return Err(format!(
                        "table {} not found; create it first (a dimension step adds rows to an existing table)",
                        spec.table
                    ));
                }
                let names: Vec<&str> = types.iter().map(|(n, _)| n.as_str()).collect();
                let wanted = table_columns(&spec);
                for c in &wanted {
                    if !names.iter().any(|n| n.eq_ignore_ascii_case(c)) {
                        let hint = crate::suggest::closest(c, names.iter().copied())
                            .map(|n| format!(" (did you mean `{n}`?)"))
                            .unwrap_or_default();
                        return Err(format!(
                            "table {} has no column `{c}`{hint}; columns: {}",
                            spec.table,
                            names.join(", ")
                        ));
                    }
                }
                let date_only = types
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(&spec.valid_to))
                    .is_some_and(|(_, t)| *t == ColumnType::Date);
                let max = db
                    .query_text(&format!(
                        "SELECT MAX({}) FROM {}",
                        d.quote_ident(&spec.key),
                        d.quote_name(&spec.table)
                    ))
                    .await
                    .map_err(|e| format!("cannot read {}: {e}", spec.table))?;
                let cols = wanted
                    .iter()
                    .map(|c| d.quote_ident(c))
                    .collect::<Vec<_>>()
                    .join(", ");
                let rows = db
                    .query_text(&format!(
                        "SELECT {cols} FROM {}",
                        d.quote_name(&spec.table)
                    ))
                    .await
                    .map_err(|e| format!("cannot read {}: {e}", spec.table))?;
                let defs = db
                    .column_defs(&spec.table)
                    .await
                    .map_err(|e| format!("cannot read the columns of {}: {e}", spec.table))?;
                let empty_is_null = d == Dialect::Oracle;
                // The natural keys and compared columns end `wanted`.
                let from = wanted.len()
                    - spec.keys.len()
                    - spec.fields.len()
                    - spec.update.len()
                    - spec.update_all.len();
                let compare: Vec<Compare> = wanted[from..]
                    .iter()
                    .map(|c| {
                        let declared = defs
                            .iter()
                            .find(|def| def.name == *c)
                            .or_else(|| defs.iter().find(|def| def.name.eq_ignore_ascii_case(c)))
                            .map(|def| def.declared.as_str())
                            .unwrap_or_default();
                        Compare {
                            text: is_text(declared),
                            keep_spaces: !spec.trim,
                            fixed: is_fixed(declared),
                            empty_is_null,
                        }
                    })
                    .collect();
                Ok((max, rows, date_only, compare))
            })
        })
        .join()
        .map_err(|_| error("the database side crashed".into()))?
        .map_err(error)?;
        let (max, rows, date_only, compare) = loaded;
        let int = |s: &Option<String>| -> i64 {
            s.as_deref()
                .and_then(|t| {
                    let t = t.trim();
                    t.parse::<i64>()
                        .ok()
                        .or_else(|| t.parse::<f64>().ok().map(|f| f as i64))
                })
                .unwrap_or(0)
        };
        self.next_key = max.first().and_then(|r| r.first()).map_or(0, int);
        self.date_only = date_only;
        let key_type = self.key_type;
        let tk = |s: &Option<String>| -> Value {
            match (s, key_type) {
                (None, _) => Value::Null,
                (Some(_), DataType::Integer) => Value::Int(int(s)),
                (Some(t), _) => Value::Text(t.clone()),
            }
        };
        // Columns: key, version?, valid from, valid to, natural keys,
        // compared.
        let has_version = self.spec.version.is_some();
        let dated = if self.spec.valid_from.is_empty() {
            0
        } else {
            2
        };
        let base = 1 + usize::from(has_version) + dated;
        let nk = self.spec.keys.len();
        let mut current: HashMap<String, Vec<Current>> = HashMap::new();
        for r in rows {
            let normalized: Vec<Option<String>> = r[base..]
                .iter()
                .zip(&compare)
                .map(|(v, c)| norm(v.as_deref(), *c))
                .collect();
            let natural = natural_key(&normalized[..nk]);
            current.entry(natural).or_default().push(Current {
                key: tk(&r[0]),
                version: if has_version { int(&r[1]) } else { 0 },
                from: if dated == 0 {
                    String::new()
                } else {
                    r[base - 2].clone().unwrap_or_default()
                },
                to: if dated == 0 {
                    String::new()
                } else {
                    r[base - 1].clone().unwrap_or_default()
                },
                values: normalized[nk..].to_vec(),
                pending: None,
            });
        }
        for v in current.values_mut() {
            let order = |v: &Value| match v {
                Value::Int(i) => (*i, String::new()),
                v => (0, text_of(v).unwrap_or_default()),
            };
            v.sort_by(|a, b| {
                (a.version, &a.from, order(&a.key)).cmp(&(b.version, &b.from, order(&b.key)))
            });
        }
        self.compare = compare;
        self.current = Some(current);
        Ok(())
    }
}

/// The table columns read: key, version, valid from, valid to, natural
/// keys, then
/// the compared columns.
fn table_columns(spec: &DimensionSpec) -> Vec<String> {
    let mut c = vec![spec.key.clone()];
    c.extend(spec.version.clone());
    c.extend(
        [&spec.valid_from, &spec.valid_to]
            .into_iter()
            .filter(|v| !v.is_empty())
            .cloned(),
    );
    c.extend(spec.keys.iter().map(|(_, t)| t.clone()));
    for (_, t) in spec
        .fields
        .iter()
        .chain(&spec.update)
        .chain(&spec.update_all)
    {
        c.push(t.clone());
    }
    c
}

fn natural_key(values: &[Option<String>]) -> String {
    // Quoted, so that no value can pass for the border between two; NULL is
    // `null`, not `""`.
    serde_json::to_string(values).expect("strings serialize")
}

impl Transform for Dimension {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let find = |n: &str| {
            input
                .index_of(n)
                .ok_or_else(|| error(crate::suggest::unknown_column(n, input)))
        };
        self.key_idx = self
            .spec
            .keys
            .iter()
            .map(|(s, _)| find(s))
            .collect::<Result<_, _>>()?;
        self.field_idx = self
            .compared()
            .map(|(s, _)| find(s))
            .collect::<Result<_, _>>()?;
        self.date_idx = self.spec.date.as_deref().map(find).transpose()?;
        (self.key_column, self.key_type) = match &self.spec.new_key {
            NewKey::TableMax => (None, DataType::Integer),
            NewKey::Uuid => (None, DataType::String),
            NewKey::Column(c) => {
                let i = find(c)?;
                (Some(i), input.fields[i].ty)
            }
        };
        let out = self.spec.output.as_ref().unwrap_or(&self.spec.key);
        if input.index_of(out).is_some() {
            return Err(error(format!(
                "the rows already have a column `{out}`; set `output` to another name for the technical key"
            )));
        }
        let mut fields = input.fields.clone();
        fields.push(Field::new(out.clone(), self.key_type));
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        if self.current.is_none() {
            self.load()?;
        }
        let normalized = |idx: &[usize], compare: &[Compare]| -> Vec<Option<String>> {
            idx.iter()
                .zip(compare)
                .map(|(&i, c)| norm(text_of(&row.values[i]).as_deref(), *c))
                .collect()
        };
        let (of_keys, of_values) = self.compare.split_at(self.key_idx.len());
        let natural = natural_key(&normalized(&self.key_idx, of_keys));
        let values = normalized(&self.field_idx, of_values);
        let date = match self.date_idx {
            Some(i) => match text_of(&row.values[i]) {
                Some(d) => d,
                None => {
                    return Ok(Outcome::Reject {
                        column: self.spec.date.clone(),
                        reason: "the date of the change is empty".into(),
                        row,
                    });
                }
            },
            None => self.run_date.clone(),
        };
        let date = self.date(date);
        let (nf, nu) = (self.spec.fields.len(), self.spec.update.len());
        let stream = |r: &Row, idx: &[usize]| -> Vec<Value> {
            idx.iter().map(|&i| r.values[i].clone()).collect()
        };
        let keys = stream(&row, &self.key_idx);
        let compared = stream(&row, &self.field_idx);
        let insert = |key: Value, version: i64, from: String, to: String| -> Vec<Value> {
            let mut v = vec![key, Value::Int(version), Value::Text(from), Value::Text(to)];
            v.extend(keys.iter().cloned());
            v.extend(compared.iter().cloned());
            v
        };
        let start = self.date(self.spec.start.clone());
        let end = self.date(self.spec.end.clone());
        // Made only when a new version is needed, as `make_key` borrows self.
        let needs_key = match self
            .current
            .as_ref()
            .and_then(|c| c.get(&natural))
            .and_then(|v| v.last())
        {
            None => true,
            Some(cur) => (0..nf).any(|k| cur.values[k] != values[k]),
        };
        let new_key = if needs_key {
            match self.make_key(&row) {
                Some(k) => Some(k),
                None => {
                    let column = match &self.spec.new_key {
                        NewKey::Column(c) => Some(c.clone()),
                        _ => None,
                    };
                    return Ok(Outcome::Reject {
                        column,
                        reason: "the technical key is empty".into(),
                        row,
                    });
                }
            }
        } else {
            None
        };
        let current = self.current.as_mut().expect("loaded");
        let versions = current.get_mut(&natural).filter(|v| !v.is_empty());
        // A row dated within an older version that it matches (a file
        // loaded again) changes nothing.
        let n = values.len();
        if self.date_idx.is_some()
            && let Some(v) = versions.as_ref().and_then(|vs| {
                vs.iter()
                    .find(|v| v.from.as_str() <= date.as_str() && date.as_str() < v.to.as_str())
            })
            && v.values[..n] == values[..]
        {
            row.values.push(v.key.clone());
            return Ok(Outcome::Keep(row));
        }
        let tk = match versions {
            None => {
                let key = new_key.expect("a new natural key has a key");
                self.changes
                    .inserts
                    .push(insert(key.clone(), 1, start.clone(), end.clone()));
                current.insert(
                    natural,
                    vec![Current {
                        key: key.clone(),
                        version: 1,
                        from: start,
                        to: end,
                        values,
                        pending: Some(self.changes.inserts.len() - 1),
                    }],
                );
                key
            }
            Some(vs) => {
                let cur = vs.last_mut().expect("not empty");
                let differs = |a: usize, b: usize| (a..b).any(|k| cur.values[k] != values[k]);
                let versioned = differs(0, nf);
                let updated = differs(nf, nf + nu);
                let updated_all = differs(nf + nu, values.len());
                // A change dated before the current version began would end
                // that version before it starts, and the new one would cover
                // older ones.
                if versioned && !in_order(&cur.from, &date, &end) {
                    let reason = format!(
                        "the change is dated {date}, outside the current version (from {} to {end})",
                        cur.from
                    );
                    return Ok(Outcome::Reject {
                        column: self.spec.date.clone(),
                        reason,
                        row,
                    });
                }
                if updated_all {
                    let all = compared[nf + nu..].to_vec();
                    for ins in &mut self.changes.inserts {
                        if ins[4..4 + keys.len()] == keys[..] {
                            let at = 4 + keys.len() + nf + nu;
                            ins.splice(at.., all.iter().cloned());
                        }
                    }
                    self.changes
                        .updates_all
                        .insert(natural.clone(), (keys.clone(), all));
                }
                if versioned {
                    match cur.pending {
                        Some(i) => self.changes.inserts[i][3] = Value::Text(date.clone()),
                        None => self.changes.closes.push((cur.key.clone(), date.clone())),
                    }
                    cur.to = date.clone();
                    let version = cur.version + 1;
                    let key = new_key.expect("a changed version has a key");
                    self.changes.inserts.push(insert(
                        key.clone(),
                        version,
                        date.clone(),
                        end.clone(),
                    ));
                    vs.push(Current {
                        key: key.clone(),
                        version,
                        from: date,
                        to: end,
                        values,
                        pending: Some(self.changes.inserts.len() - 1),
                    });
                    key
                } else {
                    if updated {
                        let new = compared[nf..nf + nu].to_vec();
                        match cur.pending {
                            Some(i) => {
                                let at = 4 + keys.len() + nf;
                                self.changes.inserts[i].splice(at..at + nu, new);
                            }
                            None => {
                                self.changes
                                    .updates
                                    .insert(format!("{:?}", cur.key), (cur.key.clone(), new));
                            }
                        }
                    }
                    cur.values = values;
                    cur.key.clone()
                }
            }
        };
        row.values.push(tk);
        Ok(Outcome::Keep(row))
    }

    fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        let c = std::mem::take(&mut self.changes);
        if c.inserts.is_empty()
            && c.closes.is_empty()
            && c.updates.is_empty()
            && c.updates_all.is_empty()
        {
            return None;
        }
        Some(Box::new(DimensionWrite {
            spec: self.spec.clone(),
            changes: c,
        }))
    }
}

struct DimensionWrite {
    spec: DimensionSpec,
    changes: Changes,
}

/// A technical key in a condition: numbers unquoted.
fn key_literal(d: Dialect, v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        v => literal(d, v),
    }
}

fn literal(d: Dialect, v: &Value) -> String {
    match text_of(v) {
        None => "NULL".into(),
        Some(t) => d.quote_str(&t),
    }
}

impl Commit for DimensionWrite {
    fn commit(self: Box<Self>) -> Result<(), String> {
        let DimensionWrite { spec, changes } = *self;
        let table = spec.table.clone();
        std::thread::spawn(move || -> Result<(), String> {
            runtime()?.block_on(async move {
                let mut db = connect(&spec.url).await?;
                let d = Session::dialect(&db);
                let t = d.quote_name(&spec.table);
                let q = |c: &str| d.quote_ident(c);
                let mut sql = Vec::new();
                for (key, to) in &changes.closes {
                    sql.push(format!(
                        "UPDATE {t} SET {} = {} WHERE {} = {}",
                        q(&spec.valid_to),
                        d.quote_str(to),
                        q(&spec.key),
                        key_literal(d, key)
                    ));
                }
                let set = |cols: &[(String, String)], values: &[Value]| -> String {
                    cols.iter()
                        .zip(values)
                        .map(|((_, c), v)| format!("{} = {}", q(c), literal(d, v)))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                for (key, values) in changes.updates.values() {
                    sql.push(format!(
                        "UPDATE {t} SET {} WHERE {} = {}",
                        set(&spec.update, values),
                        q(&spec.key),
                        key_literal(d, key)
                    ));
                }
                for (keys, values) in changes.updates_all.values() {
                    let cond = spec
                        .keys
                        .iter()
                        .zip(keys)
                        .map(|((_, c), v)| match v {
                            Value::Null => format!("{} IS NULL", q(c)),
                            v => format!("{} = {}", q(c), literal(d, v)),
                        })
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    sql.push(format!(
                        "UPDATE {t} SET {} WHERE {cond}",
                        set(&spec.update_all, values)
                    ));
                }
                let mut columns = vec![spec.key.clone()];
                columns.extend(spec.version.clone());
                columns.extend(
                    [&spec.valid_from, &spec.valid_to]
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .cloned(),
                );
                for (_, c) in spec
                    .keys
                    .iter()
                    .chain(&spec.fields)
                    .chain(&spec.update)
                    .chain(&spec.update_all)
                {
                    columns.push(c.clone());
                }
                let rows: Vec<Vec<Value>> = changes
                    .inserts
                    .into_iter()
                    .map(|mut r| {
                        if spec.valid_from.is_empty() {
                            r.drain(2..4);
                        }
                        if spec.version.is_none() {
                            r.remove(1);
                        }
                        r
                    })
                    .collect();
                db.execute(d.begin())
                    .await
                    .map_err(|e| format!("cannot start a transaction: {e}"))?;
                let result = async {
                    for s in &sql {
                        Session::execute(&mut db, s).await?;
                    }
                    for batch in rows.chunks(500) {
                        db.insert_rows(&t, &columns, batch).await?;
                    }
                    Session::execute(&mut db, "COMMIT").await
                }
                .await;
                if let Err(e) = result {
                    let _ = Session::execute(&mut db, d.rollback()).await;
                    return Err(e);
                }
                Ok(())
            })
        })
        .join()
        .map_err(|_| "the database side crashed".to_string())?
        .map_err(|e| format!("dimension table {table}: {e}"))
    }
}

#[cfg(test)]
#[path = "../tests/unit/dimension_compare_tests.rs"]
mod compare_tests;

#[cfg(test)]
#[path = "../tests/unit/dimension_history_tests.rs"]
mod history_tests;
