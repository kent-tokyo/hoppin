use super::*;
use crate::transform::{Outcome, Transform, cast};
use hoppin_core::data::{DataError, DataType, Field, Row, Schema, Value};
pub struct Contract {
    config: ContractOptions,
    mapping: Vec<(Option<usize>, DataType, Option<usize>)>,
    report: String,
}
impl Contract {
    pub fn new(config: ContractOptions) -> Self {
        Self {
            config,
            mapping: vec![],
            report: String::new(),
        }
    }
}
impl Transform for Contract {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.mapping.clear();
        let mut fields = vec![];
        let mut changes = vec![];
        for (name, ty) in &self.config.columns {
            let ty = crate::definition::parse_type(ty).map_err(err)?;
            let i = input.index_of(name);
            if i.is_none() && !self.config.optional.contains(name) {
                return Err(err(format!(
                    "schema-contract required column missing: {}",
                    crate::suggest::unknown_column(name, input)
                )));
            }
            if let Some(i) = i {
                if input.fields[i].ty != ty {
                    if !self.config.cast {
                        return Err(err(format!(
                            "schema-contract column {name}: expected {ty}, got {}",
                            input.fields[i].ty
                        )));
                    }
                    changes.push(format!("cast:{name}"));
                }
                if i != fields.len() {
                    changes.push(format!("reordered:{name}"));
                }
            } else {
                changes.push(format!("optional-missing:{name}"));
            }
            fields.push(Field::new(name, ty));
            self.mapping
                .push((i, ty, self.config.max_length.get(name).copied()));
        }
        for (i, f) in input.fields.iter().enumerate() {
            if !self.config.columns.contains_key(&f.name) {
                if !self.config.allow_extra {
                    return Err(err(format!("schema-contract unexpected column {}", f.name)));
                }
                changes.push(format!("added:{}", f.name));
                fields.push(f.clone());
                self.mapping.push((Some(i), f.ty, None));
            }
        }
        let mut schema = Schema::new(fields);
        add(&mut schema, &self.config.report_column, DataType::String)?;
        self.report = serde_json::to_string(&changes).unwrap();
        Ok(schema)
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut values = Vec::with_capacity(self.mapping.len() + 1);
        for &(i, ty, max) in &self.mapping {
            let v = i.map(|i| row.values[i].clone()).unwrap_or(Value::Null);
            if max.is_some_and(|n| v.to_string().chars().count() > n) {
                return Ok(Outcome::Reject {
                    row,
                    reason: "schema-contract maximum length exceeded".into(),
                    column: None,
                });
            }
            match cast(&v, ty) {
                Ok(v) => values.push(v),
                Err(e) => {
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("schema-contract: {e}"),
                        column: None,
                    });
                }
            }
        }
        values.push(Value::Text(self.report.clone()));
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}
