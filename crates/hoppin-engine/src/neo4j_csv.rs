//! The CSV files Hop's Neo4j "Generate CSV" writes for `neo4j-admin import`
//! (or with plain column names) from the nodes and relationship each row
//! describes: one file per node or relationship mapping, under
//! `<folder>/import/`, and one row per file with its name and kind.
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;

/// Settings of a `neo4j-csv` step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Neo4jCsvOptions {
    pub folder: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// The start of the file names: Hop uses the pipeline and transform names.
    pub source: String,
    /// `neo4j-admin` (the default) or `plain` column names.
    #[serde(default)]
    pub header: Header,
    /// Write each node and relationship once: the `first` or `last` one seen.
    #[serde(default)]
    pub unique: Unique,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_relationships: bool,
    #[serde(default = "filename_column")]
    pub filename_column: String,
    #[serde(default = "file_type_column")]
    pub file_type_column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Node>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Node>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relationship: Option<Relationship>,
}

fn filename_column() -> String {
    "filename".into()
}

fn file_type_column() -> String {
    "file_type".into()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Header {
    #[default]
    Neo4jAdmin,
    Plain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unique {
    #[default]
    None,
    First,
    Last,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// Each a fixed text or a column (with the fixed text for an empty one).
    #[serde(default)]
    pub labels: Vec<Label>,
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relationship {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub name: String,
    pub column: String,
    #[serde(default, rename = "type")]
    pub ty: PropertyType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PropertyType {
    #[default]
    String,
    Integer,
    Float,
    Boolean,
}

impl PropertyType {
    fn import_type(self) -> &'static str {
        match self {
            PropertyType::String => "string",
            PropertyType::Integer => "long",
            PropertyType::Float => "double",
            PropertyType::Boolean => "boolean",
        }
    }
}

impl Neo4jCsvOptions {
    /// The problem with settings no run could use.
    pub fn check(&self) -> Result<(), String> {
        if self.from.is_none() && self.to.is_none() {
            return Err("give a `from` or a `to` node".into());
        }
        if self.relationship.is_some() && (self.from.is_none() || self.to.is_none()) {
            return Err("a relationship needs both `from` and `to`".into());
        }
        for node in [&self.from, &self.to].into_iter().flatten() {
            if !node.properties.iter().any(|p| p.primary) {
                return Err("every node needs a primary property".into());
            }
        }
        let lists = [
            self.from.as_ref().map(|n| &n.properties),
            self.to.as_ref().map(|n| &n.properties),
            self.relationship.as_ref().map(|r| &r.properties),
        ];
        for list in lists.into_iter().flatten() {
            for (i, p) in list.iter().enumerate() {
                if list[..i].iter().any(|q| q.name == p.name) {
                    return Err(format!("the property `{}` is listed twice", p.name));
                }
            }
        }
        Ok(())
    }
}

/// Hop's escaping inside a quoted value.
fn escape(text: &str) -> String {
    text.replace('"', "\"\"").replace('\\', "\\\\")
}

/// A property's text in a CSV cell; `None` for an empty value.
fn text_of(value: &Value, ty: PropertyType) -> Result<Option<String>, String> {
    if matches!(value, Value::Null) || matches!(value, Value::Text(t) if t.is_empty()) {
        return Ok(None);
    }
    let text = match (ty, value) {
        (PropertyType::String, Value::Text(t)) => t.clone(),
        (PropertyType::String | PropertyType::Integer, Value::Int(n)) => n.to_string(),
        (PropertyType::Integer, Value::Text(t)) if t.parse::<i64>().is_ok() => t.clone(),
        (PropertyType::Float, Value::Float(f)) => crate::reliability::java_double(*f),
        (PropertyType::Float, Value::Int(n)) => crate::reliability::java_double(*n as f64),
        (PropertyType::Boolean, Value::Bool(b)) => b.to_string(),
        _ => {
            return Err(format!(
                "a {} property needs a column of that type",
                ty.import_type()
            ));
        }
    };
    Ok(Some(text))
}

fn cell(out: &mut String, value: &Option<String>, ty: PropertyType) {
    match ty {
        PropertyType::String => {
            let _ = write!(
                out,
                "\"{}\"",
                value.as_deref().map(escape).unwrap_or_default()
            );
        }
        _ => out.push_str(value.as_deref().unwrap_or("")),
    }
}

#[derive(Clone)]
struct Entry {
    set: &'static str,
    id: String,
    /// The line of the file, without the line end.
    line: String,
}

struct File {
    relationships: bool,
    set: &'static str,
    text: String,
}

struct NodeAt {
    labels: Vec<(Option<usize>, Option<String>)>,
    properties: Vec<usize>,
}

pub struct Neo4jCsv {
    step: String,
    o: Neo4jCsvOptions,
    from: Option<NodeAt>,
    to: Option<NodeAt>,
    kind: Option<usize>,
    relationship_properties: Vec<usize>,
    files: Vec<File>,
    /// The kept nodes and relationships when `unique` is asked for.
    nodes: Vec<Entry>,
    relationships: Vec<Entry>,
    node_ids: HashMap<String, usize>,
    relationship_ids: HashMap<String, usize>,
}

impl Neo4jCsv {
    pub fn new(step: &str, o: Neo4jCsvOptions) -> Self {
        Self {
            step: step.to_string(),
            o,
            from: None,
            to: None,
            kind: None,
            relationship_properties: Vec::new(),
            files: Vec::new(),
            nodes: Vec::new(),
            relationships: Vec::new(),
            node_ids: HashMap::new(),
            relationship_ids: HashMap::new(),
        }
    }

    fn error(&self, message: impl std::fmt::Display) -> DataError {
        DataError::new(
            Location::default(),
            format!("step `{}`: {message}", self.step),
        )
    }

    fn file(&mut self, set: &'static str, relationships: bool, node: Option<&Node>) -> &mut File {
        if let Some(i) = self.files.iter().position(|f| f.set == set) {
            return &mut self.files[i];
        }
        let plain = self.o.header == Header::Plain;
        let typed = |p: &Property| {
            if plain {
                p.name.clone()
            } else {
                format!("{}:{}", p.name, p.ty.import_type())
            }
        };
        let mut header = String::new();
        if let Some(node) = node {
            let id = node
                .properties
                .iter()
                .find(|p| p.primary)
                .map_or("id", |p| p.name.as_str());
            header.push_str(id);
            if !plain {
                header.push_str(":ID");
            }
            for p in node.properties.iter().filter(|p| p.name != id) {
                header.push(',');
                header.push_str(&typed(p));
            }
            header.push_str(if plain { ",label" } else { ",:LABEL" });
        } else {
            header.push_str(if plain { "start_id" } else { ":START_ID" });
            for p in self.o.relationship.iter().flat_map(|r| &r.properties) {
                header.push(',');
                header.push_str(&typed(p));
            }
            header.push_str(if plain {
                ",end_id,type"
            } else {
                ",:END_ID,:TYPE"
            });
        }
        header.push('\n');
        self.files.push(File {
            relationships,
            set,
            text: header,
        });
        self.files.last_mut().expect("just added")
    }

    /// The id and the line of a node.
    fn node(&self, node: &Node, at: &NodeAt, row: &Row) -> Result<(String, String), String> {
        let mut values = Vec::with_capacity(node.properties.len());
        for (p, &i) in node.properties.iter().zip(&at.properties) {
            values.push(text_of(&row.values[i], p.ty).map_err(|e| format!("`{}`: {e}", p.name))?);
        }
        let mut id = Vec::new();
        for (p, v) in node.properties.iter().zip(&values) {
            if p.primary {
                id.push(
                    v.clone()
                        .ok_or_else(|| format!("the primary property `{}` is empty", p.name))?,
                );
            }
        }
        let mut line = String::new();
        if let Some((p, v)) = node.properties.iter().zip(&values).find(|(p, _)| p.primary) {
            cell(&mut line, v, p.ty);
        }
        for (p, v) in node
            .properties
            .iter()
            .zip(&values)
            .filter(|(p, _)| !p.primary)
        {
            line.push(',');
            cell(&mut line, v, p.ty);
        }
        let mut separator = ',';
        for (column, fixed) in &at.labels {
            let from_column = column.and_then(|i| match &row.values[i] {
                Value::Text(t) if !t.is_empty() => Some(t.clone()),
                _ => None,
            });
            if let Some(label) = from_column.or_else(|| fixed.clone()) {
                line.push(separator);
                line.push_str(&label);
                separator = ';';
            }
        }
        Ok((id.join("-"), line))
    }

    fn keep(&mut self, relationship: bool, entry: Entry) {
        let (list, ids) = if relationship {
            (&mut self.relationships, &mut self.relationship_ids)
        } else {
            (&mut self.nodes, &mut self.node_ids)
        };
        match ids.get(&entry.id) {
            None => {
                ids.insert(entry.id.clone(), list.len());
                list.push(entry);
            }
            Some(&i) if self.o.unique == Unique::Last => list[i] = entry,
            Some(_) => {}
        }
    }

    fn add(&mut self, relationship: bool, entry: Entry) {
        if self.o.unique != Unique::None {
            return self.keep(relationship, entry);
        }
        let node = match entry.set {
            "from" => self.o.from.clone(),
            "to" => self.o.to.clone(),
            _ => None,
        };
        let file = self.file(entry.set, relationship, node.as_ref());
        file.text.push_str(&entry.line);
        file.text.push('\n');
    }

    fn row(&mut self, row: &Row) -> Result<(), String> {
        let mut ids = [None, None];
        for (i, set) in ["from", "to"].into_iter().enumerate() {
            let (node, at) = match i {
                0 => (&self.o.from, &self.from),
                _ => (&self.o.to, &self.to),
            };
            let (Some(node), Some(at)) = (node, at) else {
                continue;
            };
            let (id, line) = self.node(node, at, row)?;
            ids[i] = Some(id.clone());
            if !self.o.only_relationships {
                self.add(false, Entry { set, id, line });
            }
        }
        let (Some(r), [Some(source), Some(target)]) = (&self.o.relationship, ids) else {
            return Ok(());
        };
        let from_column = self.kind.and_then(|i| match &row.values[i] {
            Value::Text(t) if !t.is_empty() => Some(t.clone()),
            _ => None,
        });
        let Some(kind) = from_column.or_else(|| r.value.clone().filter(|v| !v.is_empty())) else {
            return Ok(());
        };
        let mut line = format!("\"{}\"", escape(&source));
        for (p, &i) in r.properties.iter().zip(&self.relationship_properties) {
            let value = text_of(&row.values[i], p.ty).map_err(|e| format!("`{}`: {e}", p.name))?;
            line.push(',');
            cell(&mut line, &value, p.ty);
        }
        let _ = write!(line, ",\"{}\",{kind}", escape(&target));
        let entry = Entry {
            set: "relationship",
            id: format!("{source} -> {target}"),
            line,
        };
        self.add(true, entry);
        Ok(())
    }

    /// Writes the files and gives their names and kinds.
    fn write(&mut self) -> Result<Vec<(String, &'static str)>, String> {
        for (relationship, entries) in [
            (false, std::mem::take(&mut self.nodes)),
            (true, std::mem::take(&mut self.relationships)),
        ] {
            for entry in entries {
                let node = match entry.set {
                    "from" => self.o.from.clone(),
                    "to" => self.o.to.clone(),
                    _ => None,
                };
                let file = self.file(entry.set, relationship, node.as_ref());
                file.text.push_str(&entry.line);
                file.text.push('\n');
            }
        }
        let folder = std::path::Path::new(&self.o.folder).join("import");
        if !self.files.is_empty() {
            std::fs::create_dir_all(&folder)
                .map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
        }
        let mut written = Vec::new();
        for file in std::mem::take(&mut self.files) {
            let key: String = [self.o.source.as_str(), file.set]
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("-")
                .chars()
                .filter(|c| !"*:;[]$/{}".contains(*c))
                .collect();
            let prefix = if self.o.prefix.is_empty() {
                String::new()
            } else {
                format!("{}-", self.o.prefix)
            };
            let kind = if file.relationships { "rels" } else { "nodes" };
            let name = format!("{prefix}{kind}-{key}-0.csv");
            let path = folder.join(&name);
            std::fs::write(&path, file.text)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            written.push((
                format!("import/{name}"),
                if file.relationships {
                    "Relationships"
                } else {
                    "Nodes"
                },
            ));
        }
        Ok(written)
    }
}

impl Transform for Neo4jCsv {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.o.check().map_err(|e| self.error(e))?;
        let find = |name: &str| {
            input
                .fields
                .iter()
                .position(|f| f.name == name)
                .ok_or_else(|| self.error(format!("there is no column `{name}`")))
        };
        let properties = |list: &[Property]| -> Result<Vec<usize>, DataError> {
            list.iter().map(|p| find(&p.column)).collect()
        };
        let node = |n: &Option<Node>| -> Result<Option<NodeAt>, DataError> {
            let Some(n) = n else { return Ok(None) };
            let mut labels = Vec::new();
            for l in &n.labels {
                let column = l.column.as_deref().map(find).transpose()?;
                labels.push((column, l.value.clone().filter(|v| !v.is_empty())));
            }
            Ok(Some(NodeAt {
                labels,
                properties: properties(&n.properties)?,
            }))
        };
        let from = node(&self.o.from)?;
        let to = node(&self.o.to)?;
        let (kind, relationship_properties) = match &self.o.relationship {
            Some(r) => (
                r.column.as_deref().map(find).transpose()?,
                properties(&r.properties)?,
            ),
            None => (None, Vec::new()),
        };
        self.from = from;
        self.to = to;
        self.kind = kind;
        self.relationship_properties = relationship_properties;
        let text = |name: &str| Field::new(name, DataType::String);
        Ok(Schema {
            fields: vec![
                text(&self.o.filename_column),
                text(&self.o.file_type_column),
            ],
        })
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.row(&row).map_err(|e| self.error(e))?;
        Ok(Outcome::Hold)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let written = self.write().map_err(|e| self.error(e))?;
        Ok(Box::new(written.into_iter().enumerate().map(
            |(i, (name, kind))| {
                Ok(Row {
                    row: i as u64 + 1,
                    values: vec![Value::Text(name), Value::Text(kind.into())],
                })
            },
        )))
    }
}
