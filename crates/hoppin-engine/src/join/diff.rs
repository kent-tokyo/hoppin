//! Comparing two inputs row by row.

use super::*;

/// Compares two versions of a table (the main input is the reference, the
/// second input the new version) on key columns and adds a flag to each
/// row: `identical`, `changed` (a value column differs), `new` (only in
/// the new version) or `deleted` (only in the reference). Deleted rows are
/// the reference rows, the others the new rows; the output has the
/// reference's columns and is sorted by the key, as in Apache Hop's merge
/// rows (diff).
pub struct Diff {
    pub(super) keys: Vec<String>,
    pub(super) values: Vec<String>,
    pub(super) flag: String,
    pub(super) changes: Option<String>,
    pub(super) keep: Vec<(String, String)>,
    /// Positions of the kept columns: (from the reference, column).
    pub(super) keep_at: Vec<(bool, usize)>,
    pub(super) value_names: Vec<String>,
    pub(super) compare_schema: Option<Schema>,
    pub(super) ki: Vec<usize>,
    pub(super) vi: Vec<usize>,
    /// Reference column positions in the compare rows (`None`: not
    /// there, only when aligning).
    pub(super) map: Vec<Option<usize>>,
    /// Line up inputs with different columns (see [`Diff::aligned`]).
    pub(super) align: bool,
    /// Compare columns the reference lacks (when aligning).
    pub(super) extra: Vec<usize>,
    pub(super) reference: Sort,
    pub(super) compare: Sort,
}

impl Diff {
    pub fn new(
        keys: Vec<String>,
        values: Vec<String>,
        flag: String,
        memory: Option<usize>,
    ) -> Diff {
        let half = memory.unwrap_or_else(step_memory) / 2;
        let sort = || Sort::new(keys.iter().map(|c| SortKey::plain(c)).collect(), Some(half));
        Diff {
            reference: sort(),
            compare: sort(),
            keys,
            values,
            flag,
            changes: None,
            keep: Vec::new(),
            keep_at: Vec::new(),
            value_names: Vec::new(),
            compare_schema: None,
            ki: Vec::new(),
            vi: Vec::new(),
            map: Vec::new(),
            align: false,
            extra: Vec::new(),
        }
    }
}

impl Diff {
    /// Adds a column with the changed values as JSON, like Hop's
    /// difference field.
    pub fn with_changes(mut self, column: Option<String>) -> Diff {
        self.changes = column;
        self
    }

    /// Lets the inputs have different columns, as Hop's "align input
    /// layouts": the output has the reference's columns and then the
    /// compared rows' other columns; a column a row's side lacks is NULL.
    pub fn aligned(mut self, align: bool) -> Diff {
        self.align = align;
        self
    }

    /// Copies columns from the reference or the compared rows: (new name,
    /// `reference.col` or `compare.col`).
    pub fn with_keep(mut self, keep: Vec<(String, String)>) -> Diff {
        self.keep = keep;
        self
    }
}

/// A value as JSON for the changes column.
pub(super) fn json_value(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(_) | Value::Float(_) | Value::Decimal(_) => {
            serde_json::from_str(&v.to_string()).unwrap_or_else(|_| v.to_string().into())
        }
        _ => serde_json::Value::String(v.to_string()),
    }
}

impl Transform for Diff {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let compare = self
            .compare_schema
            .clone()
            .ok_or_else(|| DataError::new(Location::default(), "a diff needs a second input"))?;
        let align = self.align;
        self.map = input
            .fields
            .iter()
            .map(|f| match compare.index_of(&f.name) {
                Some(j) => Ok(Some(j)),
                None if align => Ok(None),
                None => {
                    let msg = crate::suggest::unknown_column(&f.name, &compare);
                    Err(DataError::new(
                        Location::default(),
                        format!(
                            "the compared rows need every column of the reference rows: {msg} (or set `align = true`)"
                        ),
                    ))
                }
            })
            .collect::<Result<_, _>>()?;
        self.extra = if align {
            (0..compare.len())
                .filter(|&j| input.index_of(&compare.fields[j].name).is_none())
                .collect()
        } else {
            Vec::new()
        };
        self.ki = index(&self.keys, input, "reference")?;
        let ck = self
            .ki
            .iter()
            .map(|&i| {
                self.map[i].ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        format!(
                            "the compared rows have no key column `{}`",
                            input.fields[i].name
                        ),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        same_types(input, &self.ki, &compare, &ck, ("reference", "compare"))?;
        self.vi = if self.values.is_empty() {
            (0..input.len()).filter(|i| !self.ki.contains(i)).collect()
        } else {
            index(&self.values, input, "reference")?
        };
        if input.index_of(&self.flag).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; set `flag` to another name",
                    self.flag
                ),
            ));
        }
        self.value_names = self
            .vi
            .iter()
            .map(|&i| input.fields[i].name.clone())
            .collect();
        self.reference.output_schema(input)?;
        self.compare.output_schema(&compare)?;
        let mut fields = input.fields.clone();
        fields.extend(self.extra.iter().map(|&j| compare.fields[j].clone()));
        if let Some(c) = &self.changes {
            fields.push(Field::new(c.clone(), DataType::String));
        }
        fields.push(Field::new(self.flag.clone(), DataType::String));
        self.keep_at.clear();
        for (to, from) in &self.keep {
            let (side, col) = from.split_once('.').unwrap_or(("reference", from));
            let (reference, schema) = match side {
                "compare" => (false, &compare),
                _ => (true, input),
            };
            let i = schema.index_of(col).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    format!("keep.{to}: {}", crate::suggest::unknown_column(col, schema)),
                )
            })?;
            let mut f = schema.fields[i].clone();
            f.name = to.clone();
            fields.push(f);
            self.keep_at.push((reference, i));
        }
        let out = Schema::new(fields);
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = out.fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the diff would write the column `{}` twice; rename it in `keep`, `changes` or `flag`",
                    dup.name
                ),
            ));
        }
        Ok(out)
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.compare_schema = Some(schema.clone());
        Ok(())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.reference.apply(row)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        self.compare.apply(row).map(|_| ())
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let ki = self.ki.clone();
        let ci: Vec<usize> = ki.iter().filter_map(|&i| self.map[i]).collect();
        let (vi, map) = (self.vi.clone(), self.map.clone());
        let (extra, extra2) = (self.extra.clone(), self.extra.len());
        let old_values = move |r: &Row| -> Vec<Value> {
            let mut v = r.values.clone();
            v.extend(std::iter::repeat_n(Value::Null, extra2));
            v
        };
        let names = self.value_names.clone();
        let changes = self.changes.is_some();
        let keep_at = self.keep_at.clone();
        let mut a = Groups::new(self.reference.finish()?, ki.clone())?;
        let mut b = Groups::new(self.compare.finish()?, ci.clone())?;
        let mut ag = a.group()?;
        let mut bg = b.group()?;
        // Adds the changes, the flag and the kept columns.
        let flagged = move |mut values: Vec<Value>,
                            row: u64,
                            flag: &str,
                            old: Option<&Row>,
                            new: Option<&Row>| {
            if changes {
                let mut list = Vec::new();
                if let (Some(o), "changed") = (old, flag) {
                    for (k, &i) in vi.iter().enumerate() {
                        let (x, y) = (&o.values[i], &values[i]);
                        if cmp_values(x, y) != Ordering::Equal {
                            let mut m = serde_json::Map::new();
                            m.insert("from".into(), json_value(x));
                            m.insert("to".into(), json_value(y));
                            let mut c = serde_json::Map::new();
                            c.insert(names[k].clone(), serde_json::Value::Object(m));
                            list.push(serde_json::Value::Object(c));
                        }
                    }
                }
                values.push(Value::Text(
                    serde_json::json!({ "changes": list }).to_string(),
                ));
            }
            values.push(Value::Text(flag.to_string()));
            for &(reference, i) in &keep_at {
                let side = if reference { old } else { new };
                values.push(side.map_or(Value::Null, |r| r.values[i].clone()));
            }
            Row { row, values }
        };
        let vi = self.vi.clone();
        let from_compare = move |r: &Row| -> Vec<Value> {
            map.iter()
                .map(|j| j.map_or(Value::Null, |j| r.values[j].clone()))
                .chain(extra.iter().map(|&j| r.values[j].clone()))
                .collect()
        };
        let mut out: std::vec::IntoIter<Row> = Vec::new().into_iter();
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if let Some(row) = out.next() {
                    return Some(Ok(row));
                }
                let mut step = || -> Result<Option<Vec<Row>>, DataError> {
                    let order = match (ag.first(), bg.first()) {
                        (None, None) => return Ok(None),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(x), Some(y)) => cmp_keys(x, &ki, y, &ci),
                    };
                    let rows = match order {
                        Ordering::Less => std::mem::replace(&mut ag, a.group()?)
                            .into_iter()
                            .map(|r| flagged(old_values(&r), r.row, "deleted", Some(&r), None))
                            .collect(),
                        Ordering::Greater => std::mem::replace(&mut bg, b.group()?)
                            .into_iter()
                            .map(|r| flagged(from_compare(&r), r.row, "new", None, Some(&r)))
                            .collect(),
                        Ordering::Equal => {
                            let x = std::mem::replace(&mut ag, a.group()?);
                            let y = std::mem::replace(&mut bg, b.group()?);
                            let n = x.len().max(y.len());
                            let mut rows = Vec::with_capacity(n);
                            for k in 0..n {
                                rows.push(match (x.get(k), y.get(k)) {
                                    (Some(old), Some(new)) => {
                                        let values = from_compare(new);
                                        let same = vi.iter().all(|&i| {
                                            cmp_values(&old.values[i], &values[i])
                                                == Ordering::Equal
                                        });
                                        let flag = if same { "identical" } else { "changed" };
                                        flagged(values, new.row, flag, Some(old), Some(new))
                                    }
                                    (Some(old), None) => flagged(
                                        old_values(old),
                                        old.row,
                                        "deleted",
                                        Some(old),
                                        None,
                                    ),
                                    (None, Some(new)) => {
                                        flagged(from_compare(new), new.row, "new", None, Some(new))
                                    }
                                    (None, None) => unreachable!("k < n"),
                                });
                            }
                            rows
                        }
                    };
                    Ok(Some(rows))
                };
                match step() {
                    Ok(Some(rows)) => out = rows.into_iter(),
                    Ok(None) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
        })))
    }
}
