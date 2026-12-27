//! Talend Studio jobs (`*.item`): inventory and conversion.
//!
//! A job becomes one pipeline, or a workflow and one pipeline per subjob.
//! A component or setting without an exact equivalent stops the conversion
//! and is named; nothing is dropped silently.

use std::collections::{BTreeMap, BTreeSet};

use crate::xml::{self, Element};

mod components;
mod expr;
mod job;
pub(crate) use job::quote;
mod tmap;

/// The files a job becomes and what to check in them.
#[derive(Debug)]
pub struct TalendJob {
    /// File name and TOML text; the first is the one to run.
    pub files: Vec<(String, String)>,
    pub notes: Vec<String>,
}

/// Whether rows flow along the connection (others are triggers).
pub(crate) fn job_data(c: &Connection) -> bool {
    job::DATA.contains(&c.kind.as_str())
}

pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// One schema column.
#[derive(Debug, Clone)]
pub(crate) struct Column {
    pub name: String,
    /// `id_String`, `id_Integer`, ...
    pub ty: String,
    pub pattern: String,
    pub length: Option<u32>,
    pub precision: Option<u32>,
    pub key: bool,
}

impl Column {
    pub fn is_text(&self) -> bool {
        matches!(self.ty.as_str(), "id_String" | "id_Character" | "")
    }
}

#[derive(Debug)]
pub(crate) struct Node {
    pub component: String,
    pub name: String,
    pub active: bool,
    pub start_order: (i64, i64),
    values: BTreeMap<String, String>,
    tables: BTreeMap<String, Vec<(String, String)>>,
    /// Schema by connector (`FLOW`, `REJECT`, an output table's name).
    pub schemas: BTreeMap<String, Vec<Column>>,
    pub data: Option<Element>,
}

impl Node {
    pub fn value(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    pub fn flag(&self, key: &str) -> bool {
        self.value(key) == Some("true")
    }

    pub fn table(&self, key: &str) -> &[(String, String)] {
        self.tables.get(key).map(Vec::as_slice).unwrap_or_default()
    }

    /// The rows of a table setting: a new row starts at `first`.
    pub fn rows(&self, key: &str) -> Vec<BTreeMap<&str, &str>> {
        let entries = self.table(key);
        let Some((first, _)) = entries.first() else {
            return Vec::new();
        };
        let mut rows: Vec<BTreeMap<&str, &str>> = Vec::new();
        for (name, value) in entries {
            if name == first || rows.is_empty() {
                rows.push(BTreeMap::new());
            }
            if let Some(row) = rows.last_mut() {
                row.insert(name.as_str(), value.as_str());
            }
        }
        rows
    }

    /// The schema of the rows this node sends on.
    pub fn flow_schema(&self) -> &[Column] {
        self.schemas
            .get("FLOW")
            .or_else(|| self.schemas.values().next())
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// A setting written as a Java expression.
    pub fn text(&self, key: &str) -> Result<String, String> {
        let raw = self.value(key).ok_or_else(|| format!("{key} is not set"))?;
        expr::setting(raw).map_err(|e| format!("{key}: {e}"))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Connection {
    pub kind: String,
    pub label: String,
    pub source: String,
    pub target: String,
    /// A tMap or tJoin lookup input rather than the main one.
    pub lookup: bool,
}

#[derive(Debug)]
pub(crate) struct Parsed {
    pub nodes: Vec<Node>,
    pub connections: Vec<Connection>,
    /// Name, type and default of each context variable.
    pub context: Vec<(String, String, String)>,
}

fn children<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> {
    e.children.iter().filter(move |c| local(&c.name) == name)
}

fn column(c: &Element) -> Column {
    let number = |key: &str| c.attr(key).and_then(|v| v.parse::<u32>().ok());
    Column {
        name: c.attr("name").unwrap_or_default().to_string(),
        ty: c.attr("type").unwrap_or_default().to_string(),
        pattern: c
            .attr("pattern")
            .unwrap_or_default()
            .trim_matches('"')
            .to_string(),
        length: number("length"),
        precision: number("precision"),
        key: c.attr("key") == Some("true"),
    }
}

fn node(e: &Element) -> Node {
    let mut values = BTreeMap::new();
    let mut tables = BTreeMap::new();
    for p in children(e, "elementParameter") {
        let Some(name) = p.attr("name") else {
            continue;
        };
        if p.attr("field") == Some("TABLE") {
            tables.insert(
                name.to_string(),
                children(p, "elementValue")
                    .filter_map(|v| {
                        Some((
                            v.attr("elementRef")?.to_string(),
                            v.attr("value").unwrap_or_default().to_string(),
                        ))
                    })
                    .collect(),
            );
        } else {
            values.insert(
                name.to_string(),
                p.attr("value").unwrap_or_default().to_string(),
            );
        }
    }
    // Each schema by its name, and the first flow's also as "FLOW".
    let mut schemas: BTreeMap<String, Vec<Column>> = BTreeMap::new();
    for m in children(e, "metadata") {
        let connector = m.attr("connector").unwrap_or("FLOW");
        let columns: Vec<Column> = children(m, "column").map(column).collect();
        if connector == "FLOW" {
            schemas
                .entry("FLOW".into())
                .or_insert_with(|| columns.clone());
        }
        schemas.insert(m.attr("name").unwrap_or(connector).to_string(), columns);
    }
    let position = |k: &str| e.attr(k).and_then(|v| v.parse().ok()).unwrap_or(0);
    Node {
        component: e.attr("componentName").unwrap_or_default().to_string(),
        name: values
            .get("UNIQUE_NAME")
            .cloned()
            .unwrap_or_else(|| "?".to_string()),
        active: values.get("ACTIVATE").map(String::as_str) != Some("false"),
        start_order: (position("posY"), position("posX")),
        values,
        tables,
        schemas,
        data: children(e, "nodeData").next().cloned(),
    }
}

/// Parses a job file. `None` when the file is an item of another kind
/// (metadata, context, routine).
pub(crate) fn parse(bytes: &[u8]) -> Result<Option<Parsed>, String> {
    let root = xml::parse(bytes)?;
    if local(&root.name) != "ProcessType" {
        return Ok(None);
    }
    let nodes: Vec<Node> = children(&root, "node").map(node).collect();
    let mut names = BTreeSet::new();
    for n in &nodes {
        if !names.insert(n.name.as_str()) {
            return Err(format!("two components are both named `{}`", n.name));
        }
    }
    let connections = children(&root, "connection")
        .filter(|c| {
            !children(c, "elementParameter")
                .any(|p| p.attr("name") == Some("ACTIVATE") && p.attr("value") == Some("false"))
        })
        .filter_map(|c| {
            Some(Connection {
                kind: c.attr("connectorName")?.to_string(),
                label: c.attr("label").unwrap_or_default().to_string(),
                source: c.attr("source")?.to_string(),
                target: c.attr("target")?.to_string(),
                lookup: c.attr("lineStyle") == Some("8"),
            })
        })
        .collect();
    let default = root.attr("defaultContext").unwrap_or("Default");
    let context = children(&root, "context")
        .find(|c| c.attr("name") == Some(default))
        .map(|c| {
            children(c, "contextParameter")
                .filter_map(|p| {
                    Some((
                        p.attr("name")?.to_string(),
                        p.attr("type").unwrap_or_default().to_string(),
                        p.attr("value").unwrap_or_default().to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Parsed {
        nodes,
        connections,
        context,
    }))
}

/// The component names of a job, or `None` for another kind of item.
pub fn inventory(bytes: &[u8]) -> Result<Option<Vec<String>>, String> {
    // Routine and template items hold source code, not XML.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = text.trim_ascii_start();
    if !text.starts_with(b"<") || text.starts_with(b"<%") {
        return Ok(None);
    }
    Ok(parse(bytes)?.map(|p| {
        p.nodes
            .into_iter()
            .filter(|n| n.active)
            .map(|n| n.component)
            .collect()
    }))
}

/// Converts a job. `stem` names the output files. Every file is checked
/// with the Hoppin parsers before it is returned.
pub fn convert(bytes: &[u8], stem: &str) -> Result<TalendJob, String> {
    let parsed = parse(bytes)?.ok_or("this is not a Talend job")?;
    let job = job::convert(&parsed, stem, false)?;
    for (name, text) in &job.files {
        let checked = if text.contains("\n[[actions]]") {
            hoppin_engine::workflow::parse(text).map(drop)
        } else {
            hoppin_engine::definition::parse(text).and_then(|d| d.order().map(drop))
        };
        checked.map_err(|e| format!("the converted {name} is not valid: {e}"))?;
    }
    Ok(job)
}

/// A draft of a job that does not convert: what cannot be converted is a
/// `todo` step, so the files do not run until those are replaced by hand.
pub fn convert_draft(bytes: &[u8], stem: &str) -> Result<TalendJob, String> {
    let parsed = parse(bytes)?.ok_or("this is not a Talend job")?;
    job::convert(&parsed, stem, true)
}

/// The file stem for a job file: Talend adds the version (`Name_0.1.item`).
pub fn stem(file_stem: &str) -> &str {
    match file_stem.rsplit_once('_') {
        Some((name, version))
            if !name.is_empty()
                && !version.is_empty()
                && version.chars().all(|c| c.is_ascii_digit() || c == '.')
                && version.contains('.') =>
        {
            name
        }
        _ => file_stem,
    }
}
