//! Ordered Hop ScriptValueMod row-status decisions.
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataError, DataType, Location, Row, Schema, Value};

#[derive(Clone, Copy)]
enum Status {
    Continue,
    Skip,
    Error,
}

impl Status {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "continue" => Ok(Self::Continue),
            "skip" => Ok(Self::Skip),
            "error" => Ok(Self::Error),
            _ => Err("status must be continue, skip, or error".into()),
        }
    }
}

pub struct HopRowStatus {
    cases: Vec<(crate::expr::Expr, Status)>,
    otherwise: Status,
    string_fields: Vec<String>,
    string_indices: Vec<usize>,
}

impl HopRowStatus {
    pub fn new(
        cases: &[(String, String)],
        otherwise: &str,
        string_fields: &[String],
    ) -> Result<Self, String> {
        if cases.is_empty() || cases.len() > 64 {
            return Err("row status needs 1 to 64 cases".into());
        }
        let cases = cases
            .iter()
            .map(|(condition, status)| Ok((crate::expr::parse(condition)?, Status::parse(status)?)))
            .collect::<Result<_, String>>()?;
        Ok(Self {
            cases,
            otherwise: Status::parse(otherwise)?,
            string_fields: string_fields.to_vec(),
            string_indices: Vec::new(),
        })
    }
}

impl Transform for HopRowStatus {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.string_indices.clear();
        for name in &self.string_fields {
            let index = input.index_of(name).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    format!("row status: unknown column `{name}`"),
                )
            })?;
            if input.fields[index].ty != DataType::String {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "row status: column `{name}` must be String for JavaScript text comparison"
                    ),
                ));
            }
            self.string_indices.push(index);
        }
        for (expr, _) in &mut self.cases {
            expr.resolve(input)
                .map_err(|e| DataError::new(Location::default(), format!("row status: {e}")))?;
        }
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        for &index in &self.string_indices {
            if !matches!(row.values.get(index), Some(Value::Null | Value::Text(_))) {
                return Err(DataError::new(
                    Location::default().with_row(row.row),
                    "row status: JavaScript text comparison requires a String or NULL value",
                ));
            }
        }
        let mut selected = self.otherwise;
        for (expr, status) in &self.cases {
            if expr.eval(&row.values).map_err(|e| {
                DataError::new(
                    Location::default().with_row(row.row),
                    format!("row status: {e}"),
                )
            })? {
                selected = *status;
                break;
            }
        }
        match selected {
            Status::Continue => Ok(Outcome::Keep(row)),
            Status::Skip => Ok(Outcome::Skip),
            Status::Error => Err(DataError::new(
                Location::default().with_row(row.row),
                "ScriptValueMod set ERROR_PIPELINE",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::Field;

    #[test]
    fn status_decisions_are_ordered_and_validate_string_schema() {
        let cases = vec![
            ("`ym` is null".into(), "error".into()),
            ("`ym` is not null and `ym` = ''".into(), "skip".into()),
            (
                "`ym` is not null and `ym` = 'フッター'".into(),
                "skip".into(),
            ),
        ];
        let fields = vec!["ym".to_string()];
        let mut status = HopRowStatus::new(&cases, "continue", &fields).unwrap();
        let schema = Schema::new(vec![Field::new("ym", DataType::String)]);
        assert_eq!(status.output_schema(&schema).unwrap(), schema);
        let row = |value| Row {
            row: 7,
            values: vec![value],
        };
        assert!(status.apply(row(Value::Null)).is_err());
        assert_eq!(
            status.apply(row(Value::Text(String::new()))).unwrap(),
            Outcome::Skip
        );
        assert_eq!(
            status.apply(row(Value::Text("フッター".into()))).unwrap(),
            Outcome::Skip
        );
        assert!(matches!(
            status.apply(row(Value::Text("2024/02/29".into()))).unwrap(),
            Outcome::Keep(_)
        ));
        assert!(status.apply(row(Value::Int(0))).is_err());
        let mut status = HopRowStatus::new(&cases, "continue", &fields).unwrap();
        let numeric = Schema::new(vec![Field::new("ym", DataType::Integer)]);
        assert!(status.output_schema(&numeric).is_err());
        let missing = Schema::new(vec![Field::new("other", DataType::String)]);
        assert!(status.output_schema(&missing).is_err());
    }
}
