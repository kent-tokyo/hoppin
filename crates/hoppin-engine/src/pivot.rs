//! Rows to columns (`pivot`) and columns to rows (`unpivot`).

use std::collections::HashSet;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::blocking::{AggFn, Aggregate, GroupBy};
use crate::transform::{Outcome, Rows, Transform};

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

fn error(reason: String) -> DataError {
    DataError::new(Location::default(), reason)
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Text(t) => Some(t.clone()),
        other => Some(other.to_string()),
    }
}

/// One new column of a pivot: the value of `value` in the rows whose key
/// is `key`, combined with `func`.
#[derive(Debug, Clone)]
pub struct PivotTarget {
    pub name: String,
    pub key: String,
    pub value: String,
    pub func: AggFn,
}

/// Rows to columns: one row per group, with a column per key value. The
/// key and value columns are left out; the other columns that are not
/// group columns take the value of the group's last row. Groups come out
/// sorted by the group columns.
pub struct Pivot {
    key: String,
    group: Vec<String>,
    targets: Vec<PivotTarget>,
    memory: Option<usize>,
    inner: Option<GroupBy>,
    key_idx: usize,
    val_idx: Vec<usize>,
    width: usize,
    order: Vec<usize>,
    seen: bool,
}

impl Pivot {
    pub fn new(
        key: String,
        group: Vec<String>,
        targets: Vec<PivotTarget>,
        memory: Option<usize>,
    ) -> Pivot {
        Pivot {
            key,
            group,
            targets,
            memory,
            inner: None,
            key_idx: 0,
            val_idx: Vec::new(),
            width: 0,
            order: Vec::new(),
            seen: false,
        }
    }
}

/// A column name that cannot clash with the input's.
fn hidden(k: usize) -> String {
    format!("\u{1}pivot{k}")
}

impl Transform for Pivot {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.key_idx = input
            .index_of(&self.key)
            .ok_or_else(|| missing(&self.key, input))?;
        self.val_idx = self
            .targets
            .iter()
            .map(|t| {
                input
                    .index_of(&t.value)
                    .ok_or_else(|| missing(&t.value, input))
            })
            .collect::<Result<_, _>>()?;
        let used: HashSet<usize> = self.val_idx.iter().copied().chain([self.key_idx]).collect();
        let rest: Vec<String> = input
            .fields
            .iter()
            .enumerate()
            .filter(|(i, _)| !used.contains(i))
            .map(|(_, f)| f.name.clone())
            .collect();
        let group = if self.group.is_empty() {
            rest.clone()
        } else {
            for g in &self.group {
                let i = input.index_of(g).ok_or_else(|| missing(g, input))?;
                if used.contains(&i) {
                    return Err(error(format!(
                        "`{g}` is the key or a value column of the pivot; it cannot be a group column"
                    )));
                }
            }
            self.group.clone()
        };
        let mut seen = HashSet::new();
        for t in &self.targets {
            if rest.contains(&t.name) || !seen.insert(t.name.as_str()) {
                return Err(error(format!(
                    "the pivot makes column `{}` twice; give the new columns other names",
                    t.name
                )));
            }
        }
        let mut fields = input.fields.clone();
        for (k, &i) in self.val_idx.iter().enumerate() {
            fields.push(Field::new(hidden(k), input.fields[i].ty));
        }
        let wide = Schema::new(fields);
        let mut aggs: Vec<(String, Aggregate)> = rest
            .iter()
            .filter(|c| !group.contains(c))
            .map(|c| {
                (
                    c.clone(),
                    Aggregate {
                        func: AggFn::Last,
                        column: Some(c.clone()),
                        separator: None,
                    },
                )
            })
            .collect();
        for (k, t) in self.targets.iter().enumerate() {
            aggs.push((
                t.name.clone(),
                Aggregate {
                    func: t.func,
                    column: Some(hidden(k)),
                    separator: None,
                },
            ));
        }
        let mut inner = GroupBy::new(group, aggs, self.memory);
        let out = inner.output_schema(&wide)?;
        // The input's order, then the new columns.
        self.order = rest
            .iter()
            .chain(self.targets.iter().map(|t| &t.name))
            .map(|n| out.index_of(n).expect("group-by column"))
            .collect();
        self.width = input.fields.len();
        self.inner = Some(inner);
        Ok(Schema::new(
            self.order.iter().map(|&i| out.fields[i].clone()).collect(),
        ))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        self.seen = true;
        let key = text_of(&row.values[self.key_idx]).unwrap_or_default();
        for (t, &i) in self.targets.iter().zip(&self.val_idx) {
            let v = if t.key == key {
                row.values[i].clone()
            } else {
                Value::Null
            };
            row.values.push(v);
        }
        let inner = self.inner.as_mut().expect("output_schema first");
        Ok(match inner.apply(row)? {
            Outcome::Reject {
                column,
                reason,
                mut row,
            } => {
                row.values.truncate(self.width);
                Outcome::Reject {
                    column,
                    reason,
                    row,
                }
            }
            other => other,
        })
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if !self.seen {
            return Ok(Box::new(std::iter::empty()));
        }
        let order = self.order.clone();
        let inner = self.inner.as_mut().expect("output_schema first");
        Ok(Box::new(inner.finish()?.map(move |r| {
            r.map(|row| Row {
                row: row.row,
                values: order.iter().map(|&i| row.values[i].clone()).collect(),
            })
        })))
    }
}

/// Columns to rows: each row becomes one row per label. The source columns
/// are left out; the label goes to `key` and the values to their target
/// columns (empty where a label has no column for a target).
pub struct Unpivot {
    key: String,
    /// Source column, label, target column.
    columns: Vec<(String, String, String)>,
    keep: Vec<usize>,
    /// Per label: the label and, per target, the source column.
    plan: Vec<(String, Vec<Option<usize>>)>,
    /// Targets that mix types: their values become text.
    as_text: Vec<bool>,
}

impl Unpivot {
    pub fn new(key: String, columns: Vec<(String, String, String)>) -> Unpivot {
        Unpivot {
            key,
            columns,
            keep: Vec::new(),
            plan: Vec::new(),
            as_text: Vec::new(),
        }
    }
}

impl Transform for Unpivot {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut source = Vec::new();
        for (c, _, _) in &self.columns {
            source.push(input.index_of(c).ok_or_else(|| missing(c, input))?);
        }
        let mut targets: Vec<&str> = Vec::new();
        let mut labels: Vec<&str> = Vec::new();
        for (_, l, t) in &self.columns {
            if !targets.contains(&t.as_str()) {
                targets.push(t);
            }
            if !labels.contains(&l.as_str()) {
                labels.push(l);
            }
        }
        self.plan = labels
            .iter()
            .map(|l| {
                let per = targets
                    .iter()
                    .map(|t| {
                        self.columns
                            .iter()
                            .zip(&source)
                            .find(|((_, cl, ct), _)| cl == l && ct == t)
                            .map(|(_, &i)| i)
                    })
                    .collect();
                (l.to_string(), per)
            })
            .collect();
        for ((c, l, t), _) in self.columns.iter().zip(&source) {
            let n = self
                .columns
                .iter()
                .filter(|(_, cl, ct)| cl == l && ct == t)
                .count();
            if n > 1 {
                return Err(error(format!(
                    "label `{l}` has more than one column for `{t}` (`{c}` and another); give each its own label"
                )));
            }
        }
        self.keep = (0..input.fields.len())
            .filter(|i| !source.contains(i))
            .collect();
        let mut fields: Vec<Field> = self.keep.iter().map(|&i| input.fields[i].clone()).collect();
        fields.push(Field::new(self.key.clone(), DataType::String));
        self.as_text.clear();
        for (k, t) in targets.iter().enumerate() {
            let mut types = self
                .plan
                .iter()
                .filter_map(|(_, per)| per[k])
                .map(|i| input.fields[i].ty);
            let first = types.next().unwrap_or(DataType::String);
            let mixed = types.any(|ty| ty != first);
            self.as_text.push(mixed);
            let ty = if mixed { DataType::String } else { first };
            fields.push(Field::new(t.to_string(), ty));
        }
        let mut seen = HashSet::new();
        if let Some(dup) = fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(error(format!(
                "the rows already have a column `{}`; use another name",
                dup.name
            )));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let rows = self
            .plan
            .iter()
            .map(|(label, per)| {
                let mut values: Vec<Value> =
                    self.keep.iter().map(|&i| row.values[i].clone()).collect();
                values.push(Value::Text(label.clone()));
                for (src, &text) in per.iter().zip(&self.as_text) {
                    let v = src.map(|i| row.values[i].clone()).unwrap_or(Value::Null);
                    values.push(if text {
                        text_of(&v).map(Value::Text).unwrap_or(Value::Null)
                    } else {
                        v
                    });
                }
                Row {
                    row: row.row,
                    values,
                }
            })
            .collect();
        Ok(Outcome::Many(rows))
    }
}

/// The aggregate function named `name` (`sum`, `last`, ...).
pub fn agg_fn(name: &str) -> Result<AggFn, String> {
    let a = Aggregate::parse(&format!("{name}(x)"))?;
    if a.func == AggFn::CountRows {
        return Ok(AggFn::Count);
    }
    Ok(a.func)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn pivots_and_unpivots() {
        let schema = Schema::new(vec![
            Field::new("顧客", DataType::String),
            Field::new("月", DataType::String),
            Field::new("金額", DataType::Integer),
        ]);
        let target = |n: &str, f| PivotTarget {
            name: n.into(),
            key: n.into(),
            value: "金額".into(),
            func: f,
        };
        let mut p = Pivot::new(
            "月".into(),
            Vec::new(),
            vec![target("4月", AggFn::Sum), target("5月", AggFn::Last)],
            None,
        );
        let out = p.output_schema(&schema).unwrap();
        let names: Vec<&str> = out.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["顧客", "4月", "5月"]);
        for (c, m, v) in [
            ("B", "4月", 1),
            ("A", "4月", 2),
            ("A", "4月", 3),
            ("A", "5月", 4),
        ] {
            let row = Row {
                row: 1,
                values: vec![t(c), t(m), Value::Int(v)],
            };
            assert!(matches!(p.apply(row).unwrap(), Outcome::Hold));
        }
        let rows: Vec<Vec<Value>> = p.finish().unwrap().map(|r| r.unwrap().values).collect();
        assert_eq!(
            rows,
            [
                vec![t("A"), Value::Int(5), Value::Int(4)],
                vec![t("B"), Value::Int(1), Value::Null],
            ]
        );

        let wide = Schema::new(vec![
            Field::new("顧客", DataType::String),
            Field::new("4月", DataType::Integer),
            Field::new("5月", DataType::Integer),
        ]);
        let mut u = Unpivot::new(
            "月".into(),
            vec![
                ("4月".into(), "4月".into(), "金額".into()),
                ("5月".into(), "5月".into(), "金額".into()),
            ],
        );
        let out = u.output_schema(&wide).unwrap();
        let names: Vec<&str> = out.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["顧客", "月", "金額"]);
        assert_eq!(out.fields[2].ty, DataType::Integer);
        let row = Row {
            row: 1,
            values: vec![t("A"), Value::Int(5), Value::Null],
        };
        let Outcome::Many(rows) = u.apply(row).unwrap() else {
            panic!("rows")
        };
        let rows: Vec<Vec<Value>> = rows.into_iter().map(|r| r.values).collect();
        assert_eq!(
            rows,
            [
                vec![t("A"), t("4月"), Value::Int(5)],
                vec![t("A"), t("5月"), Value::Null],
            ]
        );
    }
}
