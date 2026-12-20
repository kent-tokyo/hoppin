//! `repeat` steps: carry a value down to the following rows (fill down),
//! as Apache Hop's Repeat fields.
//!
//! Each new column takes its source column's value on some rows and repeats
//! the value it last took on the others. Rows of a `group` must be next to
//! each other; a new group starts from nothing.

use hoppin_core::data::{DataError, Location, Row, Schema, Value};

use crate::transform::{Outcome, Transform};

/// When a column takes its source's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Take {
    /// When the source is not NULL (fill down empty cells).
    NotNull,
    /// On the group's first row only.
    First,
    /// When the condition holds (`source = 'A'`).
    When(String),
    /// Hop: use the source for the first row or when an indicator matches.
    HopWhen { indicator: String, value: String },
}

impl Take {
    pub fn parse(s: &str) -> Take {
        match s.trim() {
            "" | "not-null" => Take::NotNull,
            "first" => Take::First,
            c => Take::When(c.to_string()),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Take::NotNull => "not-null".into(),
            Take::First => "first".into(),
            Take::When(c) => c.clone(),
            Take::HopWhen { indicator, value } => {
                format!("hop-indicator({indicator:?}, {value:?})")
            }
        }
    }
}

/// One column: `to` gets `from`'s value when `take` says so.
#[derive(Debug, Clone, PartialEq)]
pub struct RepeatColumn {
    pub to: String,
    pub from: String,
    pub take: Take,
}

pub struct Repeat {
    group: Vec<String>,
    columns: Vec<RepeatColumn>,
    gi: Vec<usize>,
    /// Per column: source position, target position, condition.
    at: Vec<(usize, usize, Option<crate::expr::Expr>)>,
    indicators: Vec<Option<usize>>,
    key: Option<Vec<Value>>,
    last: Vec<Value>,
}

impl Repeat {
    pub fn new(group: Vec<String>, columns: Vec<RepeatColumn>) -> Result<Repeat, String> {
        Ok(Repeat {
            group,
            columns,
            gi: Vec::new(),
            at: Vec::new(),
            indicators: Vec::new(),
            key: None,
            last: Vec::new(),
        })
    }
}

impl Transform for Repeat {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let err = |m: String| DataError::new(Location::default(), m);
        let find = |c: &str, schema: &Schema| {
            schema
                .index_of(c)
                .ok_or_else(|| err(crate::suggest::unknown_column(c, schema)))
        };
        self.gi = self
            .group
            .iter()
            .map(|c| find(c, input))
            .collect::<Result<_, _>>()?;
        let mut out = input.clone();
        self.at.clear();
        self.indicators.clear();
        for c in &self.columns {
            let from = find(&c.from, input)?;
            let to = match out.index_of(&c.to) {
                Some(i) => i,
                None => {
                    let mut f = input.fields[from].clone();
                    f.name = c.to.clone();
                    out.fields.push(f);
                    out.fields.len() - 1
                }
            };
            let cond = match &c.take {
                Take::When(s) => {
                    let mut e = crate::expr::parse(s).map_err(|e| err(format!("{}: {e}", c.to)))?;
                    e.resolve(input)
                        .map_err(|e| err(format!("{}: {e}", c.to)))?;
                    Some(e)
                }
                _ => None,
            };
            let indicator = match &c.take {
                Take::HopWhen { indicator, .. } => {
                    let i = find(indicator, input)?;
                    if input.fields[i].ty != hoppin_core::data::DataType::String {
                        return Err(err(format!(
                            "repeat: Hop indicator `{indicator}` must be text"
                        )));
                    }
                    Some(i)
                }
                _ => None,
            };
            self.indicators.push(indicator);
            self.at.push((from, to, cond));
        }
        self.last = vec![Value::Null; self.at.len()];
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let key: Vec<Value> = self.gi.iter().map(|&i| row.values[i].clone()).collect();
        let first = self.key.as_ref() != Some(&key);
        if first {
            self.key = Some(key);
            self.last.iter_mut().for_each(|v| *v = Value::Null);
        }
        let source: Vec<Value> = self
            .at
            .iter()
            .map(|(f, _, _)| row.values[*f].clone())
            .collect();
        let indicators: Vec<Option<Value>> = self
            .indicators
            .iter()
            .map(|index| index.map(|i| row.values[i].clone()))
            .collect();
        for (k, (c, (_, to, cond))) in self.columns.iter().zip(&self.at).enumerate() {
            let take = match (&c.take, cond) {
                (Take::NotNull, _) => !source[k].is_null(),
                (Take::First, _) => first,
                (Take::When(_), Some(e)) => e.eval(&row.values).map_err(|e| {
                    DataError::new(
                        Location::default().with_row(row.row),
                        format!("{}: {e}", c.to),
                    )
                })?,
                (Take::When(_), None) => false,
                (Take::HopWhen { indicator, value }, _) => {
                    let indicator_value = match indicators[k].as_ref() {
                        Some(Value::Text(text)) if !text.is_empty() => text,
                        Some(Value::Null) | Some(Value::Text(_)) => {
                            return Err(DataError::new(
                                Location::default().with_row(row.row),
                                format!("repeat: no indicator value in `{indicator}`"),
                            ));
                        }
                        _ => {
                            return Err(DataError::new(
                                Location::default().with_row(row.row),
                                format!("repeat: Hop indicator `{indicator}` must be text"),
                            ));
                        }
                    };
                    first || indicator_value == value
                }
            };
            if take {
                self.last[k] = source[k].clone();
            }
            let v = self.last[k].clone();
            if *to < row.values.len() {
                row.values[*to] = v;
            } else {
                row.values.push(v);
            }
        }
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::{DataType, Field};

    fn run(columns: Vec<RepeatColumn>, rows: &[[&str; 3]]) -> Vec<String> {
        let schema = Schema::new(
            ["id", "a", "b"]
                .iter()
                .map(|n| Field::new(*n, DataType::String))
                .collect(),
        );
        let mut r = Repeat::new(vec!["id".into()], columns).unwrap();
        r.output_schema(&schema).unwrap();
        rows.iter()
            .enumerate()
            .map(|(i, v)| {
                let row = Row {
                    row: i as u64 + 1,
                    values: v
                        .iter()
                        .map(|s| {
                            if s.is_empty() {
                                Value::Null
                            } else {
                                Value::Text(s.to_string())
                            }
                        })
                        .collect(),
                };
                match r.apply(row).unwrap() {
                    Outcome::Keep(r) => r.values[3..]
                        .iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                    _ => unreachable!(),
                }
            })
            .collect()
    }

    #[test]
    fn hop_indicator_definition_requires_both_fields() {
        let base = "[[steps]]\nname = \"repeat\"\ntype = \"repeat\"\n";
        for bad in [
            "columns = [{ from = \"x\", hop-indicator = \"flag\" }]",
            "columns = [{ from = \"x\", hop-value = \"A\" }]",
            "columns = [{ from = \"x\", hop-indicator = \"flag\", hop-value = \"A\", when = \"first\" }]",
        ] {
            assert!(crate::definition::parse(&format!("{base}{bad}\n")).is_err());
        }
    }

    #[test]
    fn hop_indicator_initializes_every_group_and_rejects_missing_marker() {
        let schema = Schema::new(vec![
            Field::new("entity", DataType::String),
            Field::new("value", DataType::String),
            Field::new("marker", DataType::String),
        ]);
        let column = RepeatColumn {
            to: "out".into(),
            from: "value".into(),
            take: Take::HopWhen {
                indicator: "marker".into(),
                value: "A".into(),
            },
        };
        let mut repeat = Repeat::new(vec!["entity".into()], vec![column.clone()]).unwrap();
        repeat.output_schema(&schema).unwrap();
        for (entity, value, marker, expected) in [
            ("JP", "first", "B", "first"),
            ("JP", "ignored", "B", "first"),
            ("JP", "changed", "A", "changed"),
            ("US", "initial", "B", "initial"),
        ] {
            let row = Row {
                row: 1,
                values: vec![
                    Value::Text(entity.into()),
                    Value::Text(value.into()),
                    Value::Text(marker.into()),
                ],
            };
            let Outcome::Keep(out) = repeat.apply(row).unwrap() else {
                panic!()
            };
            assert_eq!(out.values[3], Value::Text(expected.into()));
        }
        for marker in [Value::Null, Value::Text("".into())] {
            let row = Row {
                row: 1,
                values: vec![
                    Value::Text("new".into()),
                    Value::Text("value".into()),
                    marker,
                ],
            };
            assert!(
                repeat
                    .apply(row)
                    .unwrap_err()
                    .to_string()
                    .contains("indicator")
            );
        }
        let invalid_schema = Schema::new(vec![
            Field::new("entity", DataType::String),
            Field::new("value", DataType::String),
            Field::new("marker", DataType::Integer),
        ]);
        assert!(
            Repeat::new(vec!["entity".into()], vec![column])
                .unwrap()
                .output_schema(&invalid_schema)
                .is_err()
        );
    }

    #[test]
    fn fill_down_first_and_when() {
        let col = |to: &str, from: &str, take: Take| RepeatColumn {
            to: to.into(),
            from: from.into(),
            take,
        };
        let rows = [
            ["1", "x", "A"],
            ["1", "", "B"],
            ["1", "y", "B"],
            ["2", "", "A"],
        ];
        assert_eq!(
            run(vec![col("f", "a", Take::NotNull)], &rows),
            ["x", "x", "y", ""]
        );
        assert_eq!(
            run(vec![col("f", "a", Take::First)], &rows),
            ["x", "x", "x", ""]
        );
        assert_eq!(
            run(vec![col("f", "a", Take::When("b = 'B'".into()))], &rows),
            ["", "", "y", ""]
        );
    }
}
