//! Steps that choose, rename and add columns.

use super::*;

pub struct Select {
    pub(super) names: Vec<String>,
    pub(super) keep_unspecified: bool,
    pub(super) indices: Vec<usize>,
    /// No column is selected twice, so values can be moved.
    pub(super) distinct: bool,
    /// Every column is kept where it is, so rows pass through unchanged.
    pub(super) identity: bool,
}

impl Select {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Select {
        Select {
            keep_unspecified: false,
            names: names.into_iter().map(Into::into).collect(),
            indices: Vec::new(),
            distinct: false,
            identity: false,
        }
    }
}

impl Select {
    pub(crate) fn keeping_unspecified(mut self, keep: bool) -> Self {
        self.keep_unspecified = keep;
        self
    }
}

impl Transform for Select {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = self
            .names
            .iter()
            .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
            .collect::<Result<_, _>>()?;
        if self.keep_unspecified {
            for index in 0..input.fields.len() {
                if !self.indices.contains(&index) {
                    self.indices.push(index);
                }
            }
        }
        let mut sorted = self.indices.clone();
        sorted.sort_unstable();
        self.distinct = sorted.windows(2).all(|w| w[0] != w[1]);
        self.identity = self.indices.len() == input.len()
            && self.indices.iter().enumerate().all(|(at, &i)| at == i);
        self.identity = self.indices.len() == input.len()
            && self.indices.iter().enumerate().all(|(at, &i)| at == i);
        Ok(Schema::new(
            self.indices
                .iter()
                .map(|&i| input.fields[i].clone())
                .collect(),
        ))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        if self.identity && row.values.len() == self.indices.len() {
            return Ok(Outcome::Keep(row));
        }
        let values = if self.distinct {
            self.indices
                .iter()
                .map(|&i| std::mem::replace(&mut row.values[i], Value::Null))
                .collect()
        } else {
            self.indices
                .iter()
                .map(|&i| row.values[i].clone())
                .collect()
        };
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}

/// Apache Hop CSV field names, matching headers first and remaining fields
/// by position. Missing declared fields are NULL; extra input fields drop.
pub struct CsvFields {
    pub(super) names: Vec<String>,
    pub(super) header: bool,
    pub(super) sources: Vec<Option<usize>>,
    /// Every field is read from its own position, so rows pass through
    /// unchanged.
    pub(super) identity: bool,
}

impl CsvFields {
    pub fn new(names: Vec<String>, header: bool) -> Self {
        Self {
            names,
            header,
            sources: Vec::new(),
            identity: false,
        }
    }
}

impl Transform for CsvFields {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.sources = vec![None; self.names.len()];
        if self.header {
            let mut unmatched = Vec::new();
            for (source, field) in input.fields.iter().enumerate() {
                if let Some(target) = self
                    .names
                    .iter()
                    .enumerate()
                    .position(|(i, name)| name == &field.name && self.sources[i].is_none())
                {
                    self.sources[target] = Some(source);
                } else {
                    unmatched.push(source);
                }
            }
            let mut rest = unmatched.into_iter();
            for slot in &mut self.sources {
                if slot.is_none() {
                    *slot = rest.next();
                }
            }
        } else {
            for (i, slot) in self.sources.iter_mut().enumerate() {
                if i < input.len() {
                    *slot = Some(i);
                }
            }
        }
        self.identity = self.names.len() == input.len()
            && self.sources.iter().enumerate().all(|(i, s)| *s == Some(i));
        Ok(Schema::new(
            self.names
                .iter()
                .map(|name| Field::new(name, DataType::String))
                .collect(),
        ))
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        // Each source fills one field (see `output_schema`), so its value
        // can be moved.
        if self.identity && row.values.len() == self.sources.len() {
            return Ok(Outcome::Keep(row));
        }
        Ok(Outcome::Keep(Row {
            row: row.row,
            values: self
                .sources
                .iter()
                .map(|i| {
                    i.and_then(|i| row.values.get_mut(i))
                        .map_or(Value::Null, |v| std::mem::replace(v, Value::Null))
                })
                .collect(),
        }))
    }
}

/// Renames columns: `(old, new)` pairs.
pub struct Rename {
    pub(super) pairs: Vec<(String, String)>,
}

impl Rename {
    pub fn new<A: Into<String>, B: Into<String>>(
        pairs: impl IntoIterator<Item = (A, B)>,
    ) -> Rename {
        Rename {
            pairs: pairs
                .into_iter()
                .map(|(a, b)| (a.into(), b.into()))
                .collect(),
        }
    }
}

impl Transform for Rename {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        for (old, new) in &self.pairs {
            let i = input.index_of(old).ok_or_else(|| missing(old, input))?;
            out.fields[i].name = new.clone();
        }
        Ok(out)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(Outcome::Keep(row))
    }
}

/// Appends a column with the same value in every row, e.g. the period
/// column (`年月 = 202611`) for a monthly replace.
pub struct AddConstant {
    pub(super) name: String,
    pub(super) value: Value,
}

impl AddConstant {
    pub fn new(name: impl Into<String>, value: Value) -> AddConstant {
        AddConstant {
            name: name.into(),
            value,
        }
    }
}

impl Transform for AddConstant {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if input.index_of(&self.name).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!("column `{}` already exists", self.name),
            ));
        }
        let mut out = input.clone();
        let ty = self.value.data_type().unwrap_or(DataType::String);
        out.fields.push(Field {
            name: self.name.clone(),
            ty,
            nullable: self.value.is_null(),
        });
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        row.values.push(self.value.clone());
        Ok(Outcome::Keep(row))
    }
}

/// Drops the named columns.
pub struct Remove {
    pub(super) names: Vec<String>,
    pub(super) keep: Vec<usize>,
}

impl Remove {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Remove {
        Remove {
            names: names.into_iter().map(Into::into).collect(),
            keep: Vec::new(),
        }
    }
}

impl Transform for Remove {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut drop = Vec::new();
        for n in &self.names {
            drop.push(input.index_of(n).ok_or_else(|| missing(n, input))?);
        }
        self.keep = (0..input.len()).filter(|i| !drop.contains(i)).collect();
        Ok(Schema::new(
            self.keep.iter().map(|&i| input.fields[i].clone()).collect(),
        ))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut values: Vec<Option<Value>> = row.values.into_iter().map(Some).collect();
        let values = self
            .keep
            .iter()
            .map(|&i| {
                values
                    .get_mut(i)
                    .and_then(Option::take)
                    .unwrap_or(Value::Null)
            })
            .collect();
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}
