//! Steps that read JSON or YAML held in a column.

use super::*;

/// `json-explode`: one row per element of a JSON array held as text in a
/// column (`[{"sku":"A"},{"sku":"B"}]` → two rows). `path` finds the array
/// inside the text; `fields` take values out of each element (text columns,
/// in place of the JSON column); without `fields` the element itself
/// replaces the column. `number` adds the element's position (1, 2, ...).
/// `keep` keeps the JSON column, the new columns following it.
pub struct JsonExplode {
    pub(super) column: String,
    pub(super) keep: bool,
    pub(super) path: Vec<crate::funcs::JsonStep>,
    pub(super) fields: Vec<(String, Vec<crate::funcs::JsonStep>)>,
    pub(super) number: Option<String>,
    pub(super) keep_empty: bool,
    pub(super) index: usize,
}

impl JsonExplode {
    /// `path` and the field paths: `$.items`, `items`, `$.items[*]`.
    pub fn new(
        column: String,
        path: Option<&str>,
        fields: &[(String, String)],
        number: Option<String>,
        keep_empty: bool,
        keep: bool,
    ) -> Result<JsonExplode, String> {
        if keep && fields.is_empty() {
            return Err(
                "`keep` keeps the JSON column next to the values that `fields` take out; set `fields` too, for example fields = { sku = \"sku\" }"
                    .into(),
            );
        }
        let path = match path {
            None => Vec::new(),
            Some(p) => {
                let p = p.trim();
                let p = p.strip_suffix("[*]").unwrap_or(p);
                crate::funcs::json_path(p).map_err(|e| format!("`path`: {e}"))?
            }
        };
        let fields = fields
            .iter()
            .map(|(name, p)| {
                // `$[*].sku` (Hop) is `sku` inside each element.
                let p = p.trim();
                let p = p.strip_prefix("$[*]").unwrap_or(p);
                crate::funcs::json_path(p)
                    .map(|steps| (name.clone(), steps))
                    .map_err(|e| format!("field `{name}`: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(JsonExplode {
            column,
            keep,
            path,
            fields,
            number,
            keep_empty,
            index: 0,
        })
    }
}

impl JsonExplode {
    /// The columns the new ones take the place of: the JSON column, or
    /// none just after it (`keep`).
    pub(super) fn replaced(&self) -> std::ops::Range<usize> {
        if self.keep {
            self.index + 1..self.index + 1
        } else {
            self.index..self.index + 1
        }
    }
}

/// A JSON value as column text: strings as they are, the rest as JSON.
pub(super) fn text_value(v: Option<&J>) -> Value {
    match v {
        None | Some(J::Null) => Value::Null,
        Some(J::String(s)) => Value::Text(s.clone()),
        Some(other) => Value::Text(other.to_string()),
    }
}

impl crate::transform::Transform for JsonExplode {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut new = Vec::new();
        if let Some(n) = &self.number {
            new.push(Field::new(n.clone(), DataType::Integer));
        }
        if self.fields.is_empty() {
            new.push(Field::new(self.column.clone(), DataType::String));
        } else {
            new.extend(
                self.fields
                    .iter()
                    .map(|(n, _)| Field::new(n.clone(), DataType::String)),
            );
        }
        let mut fields = input.fields.clone();
        fields.splice(self.replaced(), new);
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; use another name",
                    dup.name
                ),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<crate::transform::Outcome, DataError> {
        use crate::transform::Outcome;
        let doc = match &row.values[self.index] {
            Value::Null => None,
            Value::Text(t) if t.trim().is_empty() => None,
            Value::Text(t) => match serde_json::from_str::<J>(t) {
                Ok(v) => Some(v),
                Err(e) => {
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("not valid JSON: {e}"),
                        column: Some(self.column.clone()),
                    });
                }
            },
            other => {
                return Ok(Outcome::Reject {
                    reason: format!(
                        "{} is not JSON text",
                        other.data_type().map(|t| t.to_string()).unwrap_or_default()
                    ),
                    row,
                    column: Some(self.column.clone()),
                });
            }
        };
        let items: Vec<J> = match doc
            .as_ref()
            .and_then(|d| crate::funcs::json_follow(d, &self.path))
        {
            None | Some(J::Null) => Vec::new(),
            Some(J::Array(a)) => a.clone(),
            Some(other) => vec![other.clone()],
        };
        let width = self.number.is_some() as usize + self.fields.len().max(1);
        let make = |k: Option<usize>, item: Option<&J>| {
            let mut new = Vec::with_capacity(width);
            if self.number.is_some() {
                new.push(k.map_or(Value::Null, |k| Value::Int(k as i64 + 1)));
            }
            if self.fields.is_empty() {
                new.push(text_value(item));
            } else {
                for (_, steps) in &self.fields {
                    new.push(text_value(
                        item.and_then(|i| crate::funcs::json_follow(i, steps)),
                    ));
                }
            }
            let mut values = row.values.clone();
            values.splice(self.replaced(), new);
            Row {
                row: row.row,
                values,
            }
        };
        if items.is_empty() {
            return Ok(if self.keep_empty {
                Outcome::Keep(make(None, None))
            } else {
                Outcome::Skip
            });
        }
        Ok(Outcome::Many(
            items
                .iter()
                .enumerate()
                .map(|(k, item)| make(Some(k), Some(item)))
                .collect(),
        ))
    }
}

/// Parse YAML in an input column and append the selected fields. Input rows
/// are retained for every output row, matching Hop's field-input mode.
pub struct YamlFields {
    pub(super) column: String,
    pub(super) fields: Vec<(String, String)>,
    pub(super) index: usize,
}

impl YamlFields {
    pub fn new(column: String, fields: Vec<(String, String)>) -> Result<Self, String> {
        if column.trim().is_empty() || fields.is_empty() {
            return Err("yaml-fields needs a column and at least one field".into());
        }
        let mut names = std::collections::HashSet::new();
        let mut normalized = Vec::new();
        for (name, path) in fields {
            if name.trim().is_empty() || !names.insert(name.clone()) {
                return Err("yaml-fields output names must be nonempty and unique".into());
            }
            let path = path.trim().strip_prefix("$.").unwrap_or(path.trim());
            hop_yaml_path(path).map_err(|e| format!("yaml-fields path for `{name}`: {e}"))?;
            normalized.push((name, path.to_string()));
        }
        Ok(Self {
            column,
            fields: normalized,
            index: 0,
        })
    }
}

impl crate::transform::Transform for YamlFields {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut fields = input.fields.clone();
        for (name, _) in &self.fields {
            if fields.iter().any(|f| &f.name == name) {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{name}`"),
                ));
            }
            fields.push(Field::new(name.clone(), DataType::String));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<crate::transform::Outcome, DataError> {
        use crate::transform::Outcome;
        let text = match &row.values[self.index] {
            Value::Text(s) if !s.trim().is_empty() => s,
            Value::Null | Value::Text(_) => return Ok(Outcome::Skip),
            _ => {
                return Ok(Outcome::Reject {
                    row,
                    reason: "the YAML field is not text".into(),
                    column: Some(self.column.clone()),
                });
            }
        };
        let columns: Vec<String> = self.fields.iter().map(|(_, path)| path.clone()).collect();
        let parsed = match hop_yaml_items(text, None, &columns) {
            Ok(parsed) => parsed,
            Err(error) => {
                return Ok(Outcome::Reject {
                    row,
                    reason: error,
                    column: Some(self.column.clone()),
                });
            }
        };
        let rows = parsed
            .into_iter()
            .map(|item| {
                let mut values = row.values.clone();
                for (_, path) in &self.fields {
                    values.push(text_value(item.get(path)));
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
