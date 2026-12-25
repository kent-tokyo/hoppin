//! Removing duplicate rows.

use super::*;

/// Keeps the first row of each combination of the columns (all columns if
/// none are given); later duplicates are left out.
pub struct Unique {
    pub(super) names: Vec<String>,
    pub(super) indices: Vec<usize>,
    pub(super) seen: HashSet<String>,
}

impl Unique {
    pub fn new(names: Vec<String>) -> Unique {
        Unique {
            names,
            indices: Vec::new(),
            seen: HashSet::new(),
        }
    }
}

impl Transform for Unique {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = if self.names.is_empty() {
            (0..input.len()).collect()
        } else {
            self.names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?
        };
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let k = key_text(
            &self
                .indices
                .iter()
                .map(|&i| &row.values[i])
                .collect::<Vec<_>>(),
        );
        Ok(if self.seen.insert(k) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Hop Unique Rows keeps the first row in each consecutive run. It must
/// wait for the end of the run when a count column is requested.
pub struct UniqueConsecutive {
    pub(super) names: Vec<String>,
    pub(super) indices: Vec<usize>,
    pub(super) count_column: Option<String>,
    pub(super) ignore_case: Vec<String>,
    pub(super) ignore_indices: Vec<usize>,
    pub(super) previous: Option<Row>,
    pub(super) count: i64,
}

impl UniqueConsecutive {
    pub fn new(names: Vec<String>, count_column: Option<String>) -> Self {
        Self {
            names,
            indices: Vec::new(),
            count_column,
            ignore_case: Vec::new(),
            ignore_indices: Vec::new(),
            previous: None,
            count: 0,
        }
    }

    pub fn with_ignore_case(mut self, names: Vec<String>) -> Self {
        self.ignore_case = names;
        self
    }

    pub(super) fn output(&self, mut row: Row) -> Row {
        if self.count_column.is_some() {
            row.values.push(Value::Int(self.count));
        }
        row
    }
}

impl Transform for UniqueConsecutive {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = if self.names.is_empty() {
            (0..input.len()).collect()
        } else {
            self.names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?
        };
        self.ignore_indices = self.ignore_case.iter().map(|name| {
            let index = input.index_of(name).ok_or_else(|| missing(name, input))?;
            if !self.indices.contains(&index) {
                return Err(DataError::new(Location::default(), format!("unique-consecutive: ignore-case field `{name}` is not a comparison field")));
            }
            Ok(index)
        }).collect::<Result<_, _>>()?;
        let mut schema = input.clone();
        if let Some(name) = &self.count_column {
            if name.is_empty() || schema.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!("unique-consecutive: count field `{name}` is empty or already exists"),
                ));
            }
            schema.fields.push(Field::new(name, DataType::Integer));
        }
        Ok(schema)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        for &index in &self.ignore_indices {
            if matches!(&row.values[index], Value::Text(value) if !value.is_ascii()) {
                return Err(DataError::new(
                    Location::default(),
                    "unique-consecutive: ignore-case currently supports ASCII text only",
                ));
            }
        }
        if let Some(previous) = &self.previous {
            if self
                .indices
                .iter()
                .all(|&i| match (&previous.values[i], &row.values[i]) {
                    (Value::Text(a), Value::Text(b)) if self.ignore_indices.contains(&i) => {
                        a.eq_ignore_ascii_case(b)
                    }
                    (a, b) => cmp_values(a, b) == Ordering::Equal,
                })
            {
                self.count = self.count.checked_add(1).ok_or_else(|| {
                    DataError::new(Location::default(), "unique-consecutive: count overflow")
                })?;
                return Ok(Outcome::Hold);
            }
            let previous = self.previous.replace(row).expect("previous row exists");
            let output = self.output(previous);
            self.count = 1;
            Ok(Outcome::Keep(output))
        } else {
            self.previous = Some(row);
            self.count = 1;
            Ok(Outcome::Hold)
        }
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let last = self.previous.take().map(|row| self.output(row));
        Ok(Box::new(last.into_iter().map(Ok)))
    }
}
