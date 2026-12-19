//! Preserve the input rows while attaching aggregates of consecutive groups.
use std::cmp::Ordering;
use std::path::PathBuf;

use crate::blocking::{Aggregate, GroupBy};
use crate::spill::{DEFAULT_MEMORY, Run, cmp_values, row_size};
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

pub struct GroupByAll {
    group: Vec<String>,
    keys: Vec<usize>,
    previous: Option<Vec<Value>>,
    run_id: i64,
    inner: GroupBy,
    line_number: Option<String>,
    buffer: Vec<Row>,
    size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
    internal: String,
}

impl GroupByAll {
    pub fn new(
        group: Vec<String>,
        aggs: Vec<(String, Aggregate)>,
        memory: Option<usize>,
        line_number: Option<String>,
    ) -> Self {
        let budget = memory.unwrap_or(DEFAULT_MEMORY).max(2) / 2;
        let internal = "__hoppin_group_run".to_string();
        Self {
            group,
            keys: Vec::new(),
            previous: None,
            run_id: 0,
            inner: GroupBy::new(vec![internal.clone()], aggs, Some(budget)),
            line_number,
            buffer: Vec::new(),
            size: 0,
            budget,
            dir: std::env::temp_dir(),
            runs: Vec::new(),
            internal,
        }
    }
    fn spill(&mut self) -> Result<(), DataError> {
        if !self.buffer.is_empty() {
            self.runs
                .push(Run::write(&self.dir, "group-all", self.buffer.drain(..))?);
            self.size = 0;
        }
        Ok(())
    }
}

impl Transform for GroupByAll {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.keys = self
            .group
            .iter()
            .map(|g| input.index_of(g).ok_or_else(|| super::missing(g, input)))
            .collect::<Result<_, _>>()?;
        while input.index_of(&self.internal).is_some() {
            self.internal.push('_');
        }
        self.inner.group = vec![self.internal.clone()];
        let mut augmented = input.clone();
        augmented
            .fields
            .push(Field::new(&self.internal, DataType::Integer));
        let aggregates = self.inner.output_schema(&augmented)?;
        let mut output = input.clone();
        for field in aggregates.fields.into_iter().skip(1) {
            if output.index_of(&field.name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "aggregate column `{}` already exists in the input",
                        field.name
                    ),
                ));
            }
            output.fields.push(field);
        }
        if let Some(name) = &self.line_number {
            if output.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!("line number column `{name}` already exists"),
                ));
            }
            output.fields.push(Field::new(name, DataType::Integer));
        }
        Ok(output)
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let key: Vec<Value> = self.keys.iter().map(|&i| row.values[i].clone()).collect();
        let changed = self.previous.as_ref().is_none_or(|old| {
            old.iter()
                .zip(&key)
                .any(|(a, b)| cmp_values(a, b) != Ordering::Equal)
        });
        let id = if changed {
            self.run_id
                .checked_add(1)
                .ok_or_else(|| DataError::new(Location::default(), "too many groups"))?
        } else {
            self.run_id
        };
        row.values.push(Value::Int(id));
        match self.inner.apply(row.clone())? {
            Outcome::Hold => {
                self.previous = Some(key);
                self.run_id = id;
                self.size = self.size.saturating_add(row_size(&row));
                self.buffer.push(row);
                if self.size > self.budget {
                    self.spill()?;
                }
                Ok(Outcome::Hold)
            }
            Outcome::Reject {
                mut row,
                reason,
                column,
            } => {
                row.values.pop();
                Ok(Outcome::Reject {
                    row,
                    reason,
                    column,
                })
            }
            _ => Err(DataError::new(
                Location::default(),
                "unexpected group-by result",
            )),
        }
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        self.spill()?;
        let mut groups = self.inner.finish()?;
        let mut runs = self.runs.iter();
        let mut reader = None;
        let mut current = 0i64;
        let mut values = Vec::new();
        let mut line = 0i64;
        let numbered = self.line_number.is_some();
        let mut done = false;
        Ok(Box::new(std::iter::from_fn(move || {
            if done {
                return None;
            }
            loop {
                if reader.is_none() {
                    match runs.next() {
                        Some(run) => match run.reader() {
                            Ok(r) => reader = Some(r),
                            Err(e) => {
                                done = true;
                                return Some(Err(e));
                            }
                        },
                        None => {
                            done = true;
                            return None;
                        }
                    }
                }
                let mut row = match reader.as_mut().unwrap().next_row() {
                    Ok(Some(row)) => row,
                    Ok(None) => {
                        reader = None;
                        continue;
                    }
                    Err(e) => {
                        done = true;
                        return Some(Err(e));
                    }
                };
                let Some(Value::Int(id)) = row.values.pop() else {
                    done = true;
                    return Some(Err(DataError::new(
                        Location::default(),
                        "invalid group row",
                    )));
                };
                if id != current {
                    let aggregate = match groups.next() {
                        Some(Ok(row)) => row,
                        Some(Err(e)) => {
                            done = true;
                            return Some(Err(e));
                        }
                        None => {
                            done = true;
                            return Some(Err(DataError::new(
                                Location::default(),
                                "missing group aggregate",
                            )));
                        }
                    };
                    if aggregate.values.first() != Some(&Value::Int(id)) {
                        done = true;
                        return Some(Err(DataError::new(
                            Location::default(),
                            "group aggregate order mismatch",
                        )));
                    }
                    values = aggregate.values.into_iter().skip(1).collect();
                    current = id;
                    line = 0;
                }
                row.values.extend(values.iter().cloned());
                if numbered {
                    line += 1;
                    row.values.push(Value::Int(line));
                }
                return Some(Ok(row));
            }
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn schema() -> Schema {
        Schema::new(vec![
            Field::new("entity", DataType::String),
            Field::new("amount", DataType::Integer),
        ])
    }
    fn transform(memory: Option<usize>) -> GroupByAll {
        GroupByAll::new(
            vec!["entity".into()],
            vec![
                ("total".into(), Aggregate::parse("sum(amount)").unwrap()),
                ("count".into(), Aggregate::parse("count()").unwrap()),
            ],
            memory,
            Some("line".into()),
        )
    }
    #[test]
    fn consecutive_groups_keep_details_and_numbers_even_when_spilled() {
        for memory in [None, Some(100)] {
            let mut g = transform(memory);
            let out = g.output_schema(&schema()).unwrap();
            assert_eq!(
                out.fields
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>(),
                ["entity", "amount", "total", "count", "line"]
            );
            for (entity, amount) in [("A", 10), ("A", 20), ("B", 5), ("A", 1)] {
                assert!(matches!(
                    g.apply(Row {
                        row: 0,
                        values: vec![Value::Text(entity.into()), Value::Int(amount)]
                    })
                    .unwrap(),
                    Outcome::Hold
                ));
            }
            let rows = g
                .finish()
                .unwrap()
                .map(|r| {
                    r.unwrap()
                        .values
                        .into_iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                rows,
                [
                    ["A", "10", "30", "2", "1"],
                    ["A", "20", "30", "2", "2"],
                    ["B", "5", "5", "1", "1"],
                    ["A", "1", "1", "1", "1"]
                ]
            );
        }
    }
    #[test]
    fn empty_input_and_duplicate_names() {
        let mut g = transform(Some(10));
        g.output_schema(&schema()).unwrap();
        assert_eq!(g.finish().unwrap().count(), 0);
        let mut duplicate = GroupByAll::new(
            vec![],
            vec![("amount".into(), Aggregate::parse("sum(amount)").unwrap())],
            None,
            None,
        );
        assert!(duplicate.output_schema(&schema()).is_err());
    }
    #[test]
    fn rejected_row_does_not_split_a_group() {
        let mut g = transform(Some(100));
        g.output_schema(&schema()).unwrap();
        for (entity, value) in [
            ("A", Value::Int(10)),
            ("B", Value::Text("bad".into())),
            ("A", Value::Int(20)),
        ] {
            let result = g
                .apply(Row {
                    row: 0,
                    values: vec![Value::Text(entity.into()), value],
                })
                .unwrap();
            if entity == "B" {
                assert!(matches!(result, Outcome::Reject { row, .. } if row.values.len() == 2));
            } else {
                assert!(matches!(result, Outcome::Hold));
            }
        }
        let rows = g
            .finish()
            .unwrap()
            .map(|r| r.unwrap().values)
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][2].to_string(), "30");
        assert_eq!(rows[1][4], Value::Int(2));
    }
}
