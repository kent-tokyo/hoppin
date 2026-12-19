//! Group consecutive rows into JSON values, as Hop's Enhanced JSON Output does.
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsonField {
    pub column: String,
    pub element: String,
    #[serde(default)]
    pub fragment: bool,
    #[serde(default)]
    pub without_enclosing: bool,
    #[serde(default)]
    pub remove_if_blank: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsonGroupConfig {
    pub output: String,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub fields: Vec<JsonField>,
    #[serde(default)]
    pub block: String,
    #[serde(default)]
    pub array_single: bool,
    #[serde(default)]
    pub single_item: bool,
    #[serde(default)]
    pub size: Option<String>,
}

pub struct JsonGroup {
    config: JsonGroupConfig,
    key_indices: Vec<usize>,
    field_indices: Vec<usize>,
    previous: Option<Row>,
    items: Vec<Map<String, Json>>,
}

impl JsonGroup {
    pub fn new(config: JsonGroupConfig) -> Self {
        Self {
            config,
            key_indices: Vec::new(),
            field_indices: Vec::new(),
            previous: None,
            items: Vec::new(),
        }
    }

    fn flush(&mut self) -> Result<Option<Row>, DataError> {
        let Some(previous) = self.previous.take() else {
            return Ok(None);
        };
        let items = std::mem::take(&mut self.items);
        let value = if items.len() == 1 && !self.config.array_single {
            Json::Object(items.into_iter().next().expect("a group has an item"))
        } else {
            Json::Array(items.into_iter().map(Json::Object).collect())
        };
        let value = if self.config.block.is_empty() {
            value
        } else {
            let mut wrapped = Map::new();
            wrapped.insert(self.config.block.clone(), value);
            Json::Object(wrapped)
        };
        let text = serde_json::to_string(&value)
            .map_err(|e| DataError::new(Location::default(), e.to_string()))?;
        let mut values: Vec<Value> = self
            .key_indices
            .iter()
            .map(|&i| previous.values[i].clone())
            .collect();
        if self.config.size.is_some() {
            values.push(Value::Text(text.clone()));
            values.push(Value::Int(text.encode_utf16().count() as i64));
        } else {
            values.push(Value::Text(text));
        }
        Ok(Some(Row {
            row: previous.row,
            values,
        }))
    }

    fn object_for(&self, row: &Row) -> Result<Map<String, Json>, DataError> {
        let mut out = Map::new();
        for (f, &i) in self.config.fields.iter().zip(&self.field_indices) {
            let value = &row.values[i];
            if value.is_null() && (f.remove_if_blank || f.fragment) {
                continue;
            }
            let json = if f.fragment && !value.is_null() {
                serde_json::from_str(&value.to_string()).map_err(|e| {
                    DataError::new(
                        Location::default().with_row(row.row).with_column(&f.column),
                        format!("invalid JSON fragment: {e}"),
                    )
                })?
            } else {
                json_value(value).map_err(|e| {
                    DataError::new(
                        Location::default().with_row(row.row).with_column(&f.column),
                        e,
                    )
                })?
            };
            if f.without_enclosing {
                let Json::Object(object) = json else {
                    return Err(DataError::new(
                        Location::default().with_row(row.row).with_column(&f.column),
                        "JSON fragment without enclosing must be an object",
                    ));
                };
                out.extend(object);
            } else {
                out.insert(f.element.clone(), json);
            }
        }
        Ok(out)
    }
}

fn json_value(value: &Value) -> Result<Json, String> {
    Ok(match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(n) => Json::from(*n),
        Value::Decimal(n) => {
            serde_json::from_str(n).map_err(|e| format!("invalid decimal: {e}"))?
        }
        Value::Float(n) if n.is_finite() => Json::from(*n),
        Value::Float(_) => return Err("non-finite JSON numbers are not supported".into()),
        Value::Text(s) => Json::String(s.clone()),
        other => Json::String(other.to_string()),
    })
}

impl Transform for JsonGroup {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if self
            .config
            .keys
            .iter()
            .any(|name| name == &self.config.output)
            || self
                .config
                .size
                .as_ref()
                .is_some_and(|size| size == &self.config.output || self.config.keys.contains(size))
        {
            return Err(DataError::new(
                Location::default(),
                "JSON output and size columns must differ from group keys",
            ));
        }
        if self.config.single_item {
            let mut names = std::collections::HashSet::new();
            if self
                .config
                .fields
                .iter()
                .any(|field| !names.insert(&field.element))
            {
                return Err(DataError::new(
                    Location::default(),
                    "duplicate JSON elements in a single group item are not supported",
                ));
            }
        }
        if self.config.single_item && self.config.fields.iter().any(|f| f.without_enclosing) {
            return Err(DataError::new(
                Location::default(),
                "unwrapped JSON fragments in a single grouped item are not supported yet",
            ));
        }
        if self
            .config
            .fields
            .iter()
            .any(|f| f.without_enclosing && !f.fragment)
        {
            return Err(DataError::new(
                Location::default(),
                "unwrapped fields must be JSON fragments",
            ));
        }
        let resolve = |name: &str| {
            input.index_of(name).ok_or_else(|| {
                DataError::new(Location::default(), format!("unknown column `{name}`"))
            })
        };
        self.key_indices = self
            .config
            .keys
            .iter()
            .map(|n| resolve(n))
            .collect::<Result<_, _>>()?;
        self.field_indices = self
            .config
            .fields
            .iter()
            .map(|f| resolve(&f.column))
            .collect::<Result<_, _>>()?;
        let mut fields: Vec<Field> = self
            .key_indices
            .iter()
            .map(|&i| input.fields[i].clone())
            .collect();
        fields.push(Field::new(&self.config.output, DataType::String));
        if let Some(size) = &self.config.size {
            fields.push(Field::new(size, DataType::Integer));
        }
        Ok(Schema::new(fields))
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let object = self.object_for(&row)?;
        let same = self.previous.as_ref().is_none_or(|prev| {
            self.key_indices
                .iter()
                .all(|&i| prev.values[i] == row.values[i])
        });
        let completed = if same { None } else { self.flush()? };
        if self.config.single_item {
            let item = if let Some(item) = self.items.first_mut() {
                item
            } else {
                self.items.push(Map::new());
                self.items.first_mut().unwrap()
            };
            for (f, &i) in self.config.fields.iter().zip(&self.field_indices) {
                if self.key_indices.contains(&i) {
                    if let Some(v) = object.get(&f.element) {
                        item.insert(f.element.clone(), v.clone());
                    }
                } else if let Some(v) = object.get(&f.element) {
                    if !v.is_null() {
                        item.entry(f.element.clone())
                            .or_insert_with(|| Json::Array(Vec::new()))
                            .as_array_mut()
                            .ok_or_else(|| {
                                DataError::new(Location::default(), "duplicate JSON element")
                            })?
                            .push(v.clone());
                    }
                } else {
                    item.entry(f.element.clone())
                        .or_insert_with(|| Json::Array(Vec::new()));
                }
            }
        } else {
            self.items.push(object);
        }
        self.previous = Some(row);
        Ok(completed.map(Outcome::Keep).unwrap_or(Outcome::Hold))
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(self.flush()?.into_iter().map(Ok)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(single: bool) -> JsonGroupConfig {
        JsonGroupConfig {
            output: "result".into(),
            keys: vec!["group".into()],
            fields: vec![JsonField {
                column: "value".into(),
                element: "value".into(),
                fragment: false,
                without_enclosing: false,
                remove_if_blank: false,
            }],
            block: "result".into(),
            array_single: false,
            single_item: single,
            size: None,
        }
    }
    fn row(n: u64, group: &str, value: Value) -> Row {
        Row {
            row: n,
            values: vec![Value::Text(group.into()), value],
        }
    }
    #[test]
    fn emits_consecutive_groups_and_keeps_exact_decimals() {
        let mut t = JsonGroup::new(config(false));
        t.output_schema(&Schema::new(vec![
            Field::new("group", DataType::String),
            Field::new(
                "value",
                DataType::Decimal {
                    precision: 20,
                    scale: 2,
                },
            ),
        ]))
        .unwrap();
        assert_eq!(
            t.apply(row(1, "a", Value::Decimal("123456789012345678.90".into())))
                .unwrap(),
            Outcome::Hold
        );
        assert_eq!(t.apply(row(2, "a", Value::Int(2))).unwrap(), Outcome::Hold);
        let Outcome::Keep(first) = t.apply(row(3, "b", Value::Null)).unwrap() else {
            panic!("first group")
        };
        assert_eq!(first.values[0], Value::Text("a".into()));
        assert_eq!(
            first.values[1],
            Value::Text("{\"result\":[{\"value\":123456789012345678.90},{\"value\":2}]}".into())
        );
        let last = t.finish().unwrap().next().unwrap().unwrap();
        assert_eq!(
            last.values[1],
            Value::Text("{\"result\":{\"value\":null}}".into())
        );
        assert!(t.finish().unwrap().next().is_none());
    }
    #[test]
    fn single_item_collects_non_null_values() {
        let mut t = JsonGroup::new(config(true));
        t.output_schema(&Schema::new(vec![
            Field::new("group", DataType::String),
            Field::new("value", DataType::String),
        ]))
        .unwrap();
        t.apply(row(1, "a", Value::Text("東京".into()))).unwrap();
        t.apply(row(2, "a", Value::Null)).unwrap();
        t.apply(row(3, "a", Value::Text("大阪".into()))).unwrap();
        let result = t.finish().unwrap().next().unwrap().unwrap();
        assert_eq!(
            result.values[1],
            Value::Text("{\"result\":{\"value\":[\"東京\",\"大阪\"]}}".into())
        );
    }
    #[test]
    fn empty_input_and_utf16_size() {
        let mut c = config(false);
        c.size = Some("size".into());
        let mut t = JsonGroup::new(c);
        let output = t
            .output_schema(&Schema::new(vec![
                Field::new("group", DataType::String),
                Field::new("value", DataType::String),
            ]))
            .unwrap();
        assert_eq!(output.fields[2].ty, DataType::Integer);
        assert!(t.finish().unwrap().next().is_none());
        t.apply(row(1, "a", Value::Text("😀".into()))).unwrap();
        let result = t.finish().unwrap().next().unwrap().unwrap();
        let Value::Text(text) = &result.values[1] else {
            panic!("text")
        };
        assert_eq!(
            result.values[2],
            Value::Int(text.encode_utf16().count() as i64)
        );
    }

    #[test]
    fn fragments_merge_and_invalid_fragments_fail() {
        let mut c = config(false);
        c.fields[0].fragment = true;
        c.fields[0].without_enclosing = true;
        c.block.clear();
        let mut t = JsonGroup::new(c);
        t.output_schema(&Schema::new(vec![
            Field::new("group", DataType::String),
            Field::new("value", DataType::String),
        ]))
        .unwrap();
        t.apply(row(1, "a", Value::Text("{\"x\":1}".into())))
            .unwrap();
        assert_eq!(
            t.finish().unwrap().next().unwrap().unwrap().values[1],
            Value::Text("{\"x\":1}".into())
        );
        assert!(t.apply(row(2, "b", Value::Text("[1]".into()))).is_err());
    }
}
