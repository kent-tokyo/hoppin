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
#[path = "../tests/unit/json_group_tests.rs"]
mod tests;

/// Writes Hop JSON file items to an atomic output file. With no items no
/// output file is created. The first item is held until the second arrives,
/// so single-item documents do not have to be arrays.
pub struct JsonFile {
    group: JsonGroup,
    target: std::path::PathBuf,
    file: Option<hoppin_core::output::OutputFile>,
    key_elements: Vec<String>,
    block: String,
    array_single: bool,
    newline: bool,
    create_empty: bool,
    stream_rows: bool,
    first: Option<Json>,
    count: u64,
}

impl JsonFile {
    pub fn new(
        target: std::path::PathBuf,
        mut config: JsonGroupConfig,
        key_elements: Vec<String>,
        newline: bool,
        create_empty: bool,
    ) -> Result<Self, String> {
        if key_elements.len() != config.keys.len() {
            return Err("JSON file key aliases do not match group keys".into());
        }
        let stream_rows = config.keys.is_empty() && !config.single_item;
        let block = std::mem::take(&mut config.block);
        let array_single = config.array_single;
        Ok(Self {
            group: JsonGroup::new(config),
            target,
            file: None,
            key_elements,
            block,
            array_single,
            newline,
            create_empty,
            stream_rows,
            first: None,
            count: 0,
        })
    }
    pub fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.group.output_schema(schema).map(|_| ())
    }
    pub fn write(&mut self, row: &Row) -> Result<(), DataError> {
        if self.stream_rows {
            let item = Json::Object(self.group.object_for(row)?);
            self.write_item(item)?;
        } else if let Outcome::Keep(result) = self.group.apply(row.clone())? {
            self.write_group(result)?;
        }
        Ok(())
    }
    fn write_group(&mut self, row: Row) -> Result<(), DataError> {
        let n = self.key_elements.len();
        let Value::Text(text) = &row.values[n] else {
            return Err(Self::error("missing JSON group value"));
        };
        let data = serde_json::from_str(text)
            .map_err(|e| Self::error(format!("invalid JSON group: {e}")))?;
        let item = if n == 0 {
            data
        } else {
            let mut out = Map::new();
            for (name, value) in self.key_elements.iter().zip(&row.values) {
                out.insert(name.clone(), json_value(value).map_err(Self::error)?);
            }
            out.insert(self.group.config.output.clone(), data);
            Json::Object(out)
        };
        self.write_item(item)
    }
    fn error(message: impl Into<String>) -> DataError {
        DataError::new(Location::default(), message)
    }
    fn put(&mut self, bytes: &[u8]) -> Result<(), DataError> {
        use std::io::Write;
        if self.file.is_none() {
            self.file = Some(
                hoppin_core::output::OutputFile::create(&self.target)
                    .map_err(|e| Self::error(e.to_string()))?,
            );
        }
        self.file
            .as_mut()
            .expect("open")
            .write_all(bytes)
            .map_err(|e| Self::error(e.to_string()))
    }
    fn json(&mut self, item: &Json) -> Result<(), DataError> {
        let data = serde_json::to_vec(item).map_err(|e| Self::error(e.to_string()))?;
        self.put(&data)
    }
    fn start(&mut self, array: bool) -> Result<(), DataError> {
        if !self.block.is_empty() {
            self.put(b"{")?;
            let name = serde_json::to_vec(&self.block).map_err(|e| Self::error(e.to_string()))?;
            self.put(&name)?;
            self.put(b":")?;
        }
        if array {
            self.put(b"[")?;
        }
        Ok(())
    }
    fn write_item(&mut self, item: Json) -> Result<(), DataError> {
        if self.newline {
            self.start(false)?;
            self.json(&item)?;
            if !self.block.is_empty() {
                self.put(b"}")?;
            }
            self.put(b"\n")?;
        } else if self.count == 0 {
            self.first = Some(item);
        } else {
            if self.count == 1 {
                self.start(true)?;
                let first = self.first.take().expect("first item");
                self.json(&first)?;
            }
            self.put(b",")?;
            self.json(&item)?;
        }
        self.count += 1;
        Ok(())
    }
    pub fn finish(&mut self) -> Result<(), DataError> {
        use std::io::Write;
        if !self.stream_rows
            && let Some(row) = self.group.flush()?
        {
            self.write_group(row)?;
        }
        if self.count == 0 && self.create_empty {
            self.put(b"")?;
        }
        if !self.newline && self.count > 0 {
            if self.count == 1 {
                self.start(self.array_single)?;
                let first = self.first.take().expect("first item");
                self.json(&first)?;
            }
            if self.count > 1 || self.array_single {
                self.put(b"]")?;
            }
            if !self.block.is_empty() {
                self.put(b"}")?;
            }
        }
        if let Some(file) = self.file.as_mut() {
            file.flush().map_err(|e| Self::error(e.to_string()))?;
        }
        Ok(())
    }
    pub fn into_file(&mut self) -> Option<hoppin_core::output::OutputFile> {
        self.file.take()
    }
}

#[cfg(test)]
#[path = "../tests/unit/json_group_file_tests.rs"]
mod file_tests;
