//! KNIME workflows (a folder with `workflow.knime`): inventory and
//! conversion into one pipeline.
//!
//! A node or setting without an exact equivalent stops the conversion and is
//! named; nothing is dropped silently.

use crate::xml::{self, Element};

mod nodes;

/// Reads a file of the workflow folder by its path inside it, with `/`.
pub type ReadFile<'a> = dyn Fn(&str) -> Result<Vec<u8>, String> + 'a;

/// The pipeline a workflow becomes and what to check in it.
#[derive(Debug)]
pub struct KnimeWorkflow {
    pub pipeline: String,
    pub notes: Vec<String>,
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// One `<config>` or `<entry>` of KNIME's settings XML.
#[derive(Clone, Copy)]
pub(crate) struct Config<'a>(&'a Element);

impl<'a> Config<'a> {
    pub fn key(self) -> &'a str {
        self.0.attr("key").unwrap_or_default()
    }

    pub fn children(self) -> impl Iterator<Item = Config<'a>> {
        self.0.children.iter().map(Config)
    }

    /// The child at a dotted path.
    pub fn at(self, path: &str) -> Option<Config<'a>> {
        path.split('.')
            .try_fold(self, |c, key| c.children().find(|x| x.key() == key))
    }

    fn entry_value(self) -> Option<String> {
        if local(&self.0.name) != "entry" || self.0.attr("isnull") == Some("true") {
            return None;
        }
        Some(decode(self.0.attr("value").unwrap_or_default()))
    }

    pub fn value(self, path: &str) -> Option<String> {
        self.at(path)?.entry_value()
    }

    pub fn flag(self, path: &str) -> bool {
        self.value(path).as_deref() == Some("true")
    }

    /// A KNIME string array: `array-size` and entries `0`, `1`, ...
    pub fn array(self, path: &str) -> Vec<String> {
        let Some(array) = self.at(path) else {
            return Vec::new();
        };
        let size: usize = array
            .value("array-size")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        (0..size)
            .filter_map(|i| array.value(&i.to_string()))
            .collect()
    }
}

/// KNIME writes control characters as `%%00009`.
fn decode(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find("%%") {
        out.push_str(&rest[..at]);
        let code = rest
            .get(at + 2..at + 7)
            .filter(|c| c.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|c| c.parse().ok())
            .and_then(char::from_u32);
        match code {
            Some(c) => {
                out.push(c);
                rest = &rest[at + 7..];
            }
            None => {
                out.push_str("%%");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub(crate) struct Node {
    pub id: String,
    /// The node's folder name, such as `CSV Reader (#1)`.
    pub name: String,
    /// The factory class without its package, or `metanode`.
    pub factory: String,
    settings: Option<Element>,
}

impl Node {
    pub fn model(&self) -> Option<Config<'_>> {
        Config(self.settings.as_ref()?).at("model")
    }

    /// Whether settings are overwritten by flow variables.
    pub fn has_variables(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| {
            Config(s)
                .at("variables")
                .is_some_and(|v| v.children().any(|c| c.key() == "tree"))
        })
    }
}

pub(crate) struct Connection {
    pub source: String,
    pub target: String,
    pub source_port: u32,
    pub target_port: u32,
}

pub(crate) struct Workflow {
    pub nodes: Vec<Node>,
    pub connections: Vec<Connection>,
}

fn parse(read: &ReadFile) -> Result<Workflow, String> {
    let root = xml::parse(&read("workflow.knime")?)?;
    let root = Config(&root);
    let mut nodes = Vec::new();
    for entry in root.at("nodes").into_iter().flat_map(Config::children) {
        let id = entry.value("id").ok_or("a node has no id")?;
        let file = entry
            .value("node_settings_file")
            .ok_or("a node has no settings file")?
            .replace('\\', "/");
        if file.split('/').any(|p| p == "..") || file.starts_with('/') {
            return Err("a node's settings file is outside the workflow".into());
        }
        let name = file.split('/').next().unwrap_or_default().to_string();
        let (factory, settings) = if entry.flag("node_is_meta") || file.ends_with("workflow.knime")
        {
            ("metanode".to_string(), None)
        } else {
            let settings = xml::parse(&read(&file)?).map_err(|e| format!("{name}: {e}"))?;
            let factory = Config(&settings).value("factory").unwrap_or_default();
            match factory.rsplit_once('.') {
                Some((_, class)) => (class.to_string(), Some(settings)),
                None => ("metanode".to_string(), None),
            }
        };
        nodes.push(Node {
            id,
            name,
            factory,
            settings,
        });
    }
    let port = |c: Config, key: &str| c.value(key).and_then(|v| v.parse().ok()).unwrap_or(0);
    let connections = root
        .at("connections")
        .into_iter()
        .flat_map(Config::children)
        .filter_map(|c| {
            Some(Connection {
                source: c.value("sourceID")?,
                target: c.value("destID")?,
                source_port: port(c, "sourcePort"),
                target_port: port(c, "destPort"),
            })
        })
        // `-1` is the workflow itself: the ports of a metanode.
        .filter(|c: &Connection| c.source != "-1" && c.target != "-1")
        .collect();
    Ok(Workflow { nodes, connections })
}

/// The node types of a workflow.
pub fn inventory(read: &ReadFile) -> Result<Vec<String>, String> {
    Ok(parse(read)?.nodes.into_iter().map(|n| n.factory).collect())
}

/// Converts a workflow. `name` names the pipeline. The pipeline is checked
/// with the Hoppin parser before it is returned.
pub fn convert(read: &ReadFile, name: &str) -> Result<KnimeWorkflow, String> {
    let workflow = parse(read)?;
    let converted = nodes::convert(&workflow, name)?;
    hoppin_engine::definition::parse(&converted.pipeline)
        .and_then(|d| d.order().map(drop))
        .map_err(|e| format!("the converted pipeline is not valid: {e}"))?;
    Ok(converted)
}
