//! Steps that keep or route rows.

use super::*;

/// Keeps rows for which the predicate is true; others are skipped.
pub struct Filter<F> {
    pub(super) predicate: F,
}

impl<F: FnMut(&Row) -> bool> Transform for Filter<F> {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(if (self.predicate)(&row) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Keeps rows matching a condition ([`crate::expr`]); others are skipped.
/// A row the condition cannot be checked on (a number compared with text)
/// is rejected with the reason.
pub struct Where {
    pub(super) expr: crate::expr::Expr,
}

impl Where {
    pub fn new(condition: &str) -> Result<Where, String> {
        Ok(Where {
            expr: crate::expr::parse(condition)?,
        })
    }
}

impl Transform for Where {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.expr
            .resolve(input)
            .map_err(|e| DataError::new(Location::default(), e))?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(match self.expr.eval(&row.values) {
            Ok(true) => Outcome::Keep(row),
            Ok(false) => Outcome::Skip,
            Err(reason) => Outcome::Reject {
                row,
                // The condition's messages start with the column they are about.
                column: reason
                    .strip_prefix("column `")
                    .and_then(|r| r.split_once('`'))
                    .map(|(c, _)| c.to_string()),
                reason,
            },
        })
    }
}

/// Checks the column of a `switch` step and leaves out the rows that no
/// case (and no default) takes; the graph sends the others on by
/// [`Switch::route`].
pub struct Switch {
    pub(super) column: String,
    pub(super) cases: Vec<(String, String)>,
    pub(super) has_default: bool,
    pub(super) contains: bool,
    pub(super) index: usize,
    /// Case key (or text for `contains`), target.
    pub(super) keys: Vec<(String, String)>,
}

impl Switch {
    pub fn new(
        column: String,
        cases: Vec<(String, String)>,
        has_default: bool,
        contains: bool,
    ) -> Switch {
        Switch {
            column,
            cases,
            has_default,
            contains,
            index: 0,
            keys: Vec::new(),
        }
    }

    /// The target for `row`: the first case that matches, `None` for the
    /// default.
    pub fn route(&self, row: &Row) -> Option<&str> {
        let v = &row.values[self.index];
        let empty = matches!(v, Value::Null) || matches!(v, Value::Text(t) if t.is_empty());
        if self.contains {
            let text = v.to_string();
            return self
                .keys
                .iter()
                .find(|(k, _)| {
                    if k.is_empty() {
                        empty
                    } else {
                        !empty && text.contains(k.as_str())
                    }
                })
                .map(|(_, t)| t.as_str());
        }
        let key = if empty {
            String::new()
        } else {
            crate::blocking::key_text(&[v])
        };
        self.keys
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, t)| t.as_str())
    }
}

impl Transform for Switch {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let ty = input.fields[self.index].ty;
        self.keys.clear();
        for (value, target) in &self.cases {
            let key = if value.is_empty() || self.contains {
                value.clone()
            } else {
                let v = cast(&Value::Text(value.clone()), ty).map_err(|e| {
                    DataError::new(
                        Location::default(),
                        format!("column `{}` is {ty}: the case value {e}", self.column),
                    )
                })?;
                crate::blocking::key_text(&[&v])
            };
            self.keys.push((key, target.clone()));
        }
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if !self.has_default && self.route(&row).is_none() {
            return Ok(Outcome::Skip);
        }
        Ok(Outcome::Keep(row))
    }
}
