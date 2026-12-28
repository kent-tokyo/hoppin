//! What the readers of formats without a fixed schema (GeoJSON, YAML, LTSV)
//! share: the columns are the names seen in any record.

use std::collections::HashMap;

use hoppin_core::data::{DataType, Field, Schema, Value};
use serde::{Deserialize, Serialize};

/// More names than this means the names are data, not columns.
const MAX_COLUMNS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Cell {
    Null,
    Bool(bool),
    Int(i64),
    /// Anything else, as it was written (nested values as JSON).
    Text(String),
}

#[derive(Default)]
pub(super) struct Columns {
    names: Vec<String>,
    index: HashMap<String, usize>,
    /// The kind of every value seen: `None` while all are null.
    types: Vec<Option<DataType>>,
}

impl Columns {
    /// Notes a record; returns its cells by column number.
    pub(super) fn add(
        &mut self,
        record: Vec<(String, Cell)>,
    ) -> Result<Vec<(usize, Cell)>, String> {
        record
            .into_iter()
            .map(|(name, cell)| {
                let i = match self.index.get(&name) {
                    Some(i) => *i,
                    None => {
                        if self.names.len() >= MAX_COLUMNS {
                            return Err(format!("more than {MAX_COLUMNS} different names"));
                        }
                        self.index.insert(name.clone(), self.names.len());
                        self.names.push(name);
                        self.types.push(None);
                        self.names.len() - 1
                    }
                };
                let kind = match cell {
                    Cell::Null => None,
                    Cell::Bool(_) => Some(DataType::Boolean),
                    Cell::Int(_) => Some(DataType::Integer),
                    Cell::Text(_) => Some(DataType::String),
                };
                if let Some(kind) = kind {
                    self.types[i] = match self.types[i] {
                        None => Some(kind),
                        Some(t) if t == kind => Some(t),
                        Some(_) => Some(DataType::String),
                    };
                }
                Ok((i, cell))
            })
            .collect()
    }

    /// The schema of the wanted columns (empty: all), and for each output
    /// column the number it has here.
    pub(super) fn select(&self, wanted: &[String]) -> Result<(Schema, Vec<usize>), String> {
        let from: Vec<usize> = if wanted.is_empty() {
            (0..self.names.len()).collect()
        } else {
            wanted
                .iter()
                .map(|n| {
                    self.index.get(n).copied().ok_or_else(|| {
                        format!("no column `{n}`; there are: {}", self.names.join(", "))
                    })
                })
                .collect::<Result<_, _>>()?
        };
        let fields = from
            .iter()
            .map(|&i| {
                Field::new(
                    self.names[i].clone(),
                    self.types[i].unwrap_or(DataType::String),
                )
            })
            .collect();
        Ok((Schema::new(fields), from))
    }

    pub(super) fn len(&self) -> usize {
        self.names.len()
    }
}

/// The values of one record in the order of the schema.
pub(super) fn values(
    cells: Vec<(usize, Cell)>,
    width: usize,
    from: &[usize],
    schema: &Schema,
) -> Vec<Value> {
    let mut all = vec![Cell::Null; width];
    for (i, c) in cells {
        all[i] = c;
    }
    from.iter()
        .zip(&schema.fields)
        .map(|(&i, f)| match (&all[i], f.ty) {
            (Cell::Null, _) => Value::Null,
            (Cell::Bool(b), DataType::Boolean) => Value::Bool(*b),
            (Cell::Int(n), DataType::Integer) => Value::Int(*n),
            (Cell::Bool(b), _) => Value::Text(b.to_string()),
            (Cell::Int(n), _) => Value::Text(n.to_string()),
            (Cell::Text(s), _) => Value::Text(s.clone()),
        })
        .collect()
}
