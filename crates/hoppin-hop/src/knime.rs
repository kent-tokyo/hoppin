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

/// One end of a connection. An id with a trailing `/` is the inner or outer
/// side of a metanode's or component's ports.
#[derive(Clone, PartialEq, Eq, Hash)]
enum End {
    Node(String, u32),
}

/// Metanodes and components nested deeper than this are refused.
const DEEPEST: usize = 20;

/// The workflow with every metanode and component replaced by the nodes in
/// it.
fn parse(read: &ReadFile) -> Result<Workflow, String> {
    let mut nodes = Vec::new();
    let mut links = Vec::new();
    level(read, "", "", "", None, &mut nodes, &mut links, 0)?;
    // Follow each connection into a node back through the ports.
    let mut connections = Vec::new();
    for (from, End::Node(target, target_port)) in &links {
        if target.ends_with('/') {
            continue;
        }
        let mut from = from.clone();
        for _ in 0..links.len() + 1 {
            let End::Node(id, port) = &from;
            match id.ends_with('/') {
                true => {
                    let boundary = End::Node(id.clone(), *port);
                    match links.iter().find(|(_, to)| *to == boundary) {
                        Some((source, _)) => from = source.clone(),
                        None => break,
                    }
                }
                false => {
                    connections.push(Connection {
                        source: id.clone(),
                        target: target.clone(),
                        source_port: *port,
                        target_port: *target_port,
                    });
                    break;
                }
            }
        }
    }
    Ok(Workflow { nodes, connections })
}

/// Reads one workflow file. `folder` is its folder, `ids` the prefix of its
/// node ids and `label` that of its node names. Inside a metanode or
/// component (`owner`), its ports are the nodes `owner/in` and `owner/out`,
/// written with a trailing `/`.
#[allow(clippy::too_many_arguments)]
fn level(
    read: &ReadFile,
    folder: &str,
    ids: &str,
    label: &str,
    owner: Option<&str>,
    nodes: &mut Vec<Node>,
    links: &mut Vec<(End, End)>,
    depth: usize,
) -> Result<(), String> {
    if depth > DEEPEST {
        return Err("metanodes are nested too deeply".into());
    }
    let root = xml::parse(&read(&format!("{folder}workflow.knime"))?)?;
    let root = Config(&root);
    // The metanodes and components that were replaced by their nodes.
    let mut expanded: Vec<String> = Vec::new();
    // The ids of a component's own input and output nodes.
    let (mut inside_in, mut inside_out) = (None, None);
    for entry in root.at("nodes").into_iter().flat_map(Config::children) {
        let id = entry.value("id").ok_or("a node has no id")?;
        let file = entry
            .value("node_settings_file")
            .ok_or("a node has no settings file")?
            .replace('\\', "/");
        if file.split('/').any(|p| p == "..") || file.starts_with('/') {
            return Err("a node's settings file is outside the workflow".into());
        }
        let directory = file.split('/').next().unwrap_or_default().to_string();
        let name = format!("{label}{directory}");
        let full = format!("{ids}{id}");
        let inner = if entry.flag("node_is_meta") || file.ends_with("workflow.knime") {
            Some(None)
        } else {
            let settings = xml::parse(&read(&format!("{folder}{file}"))?)
                .map_err(|e| format!("{name}: {e}"))?;
            // Old versions of KNIME keep the node's own settings in the file
            // that `node_file` names.
            let mut settings = settings;
            if Config(&settings).at("model").is_none()
                && let Some(other) = Config(&settings)
                    .value("node_file")
                    .filter(|f| f != "settings.xml" && !f.contains(['/', '\\']) && f != "..")
            {
                let node = read(&format!("{folder}{directory}/{other}"))
                    .and_then(|b| xml::parse(&b))
                    .map_err(|e| format!("{name}: {e}"))?;
                settings.children.extend(
                    node.children
                        .into_iter()
                        .filter(|c| c.attr("key") == Some("model")),
                );
            }
            let factory = Config(&settings).value("factory").unwrap_or_default();
            let component = Config(&settings).value("workflow-file").is_some();
            match factory.rsplit_once('.') {
                Some((_, "VirtualSubNodeInputNodeFactory")) if owner.is_some() => {
                    inside_in = Some(id.clone());
                    None
                }
                Some((_, "VirtualSubNodeOutputNodeFactory")) if owner.is_some() => {
                    inside_out = Some(id.clone());
                    None
                }
                Some((_, class)) if !component => {
                    nodes.push(Node {
                        id: full.clone(),
                        name: name.clone(),
                        factory: class.to_string(),
                        settings: Some(settings),
                    });
                    None
                }
                _ => Some(Some(())),
            }
        };
        if inner.is_some() {
            let below = format!("{folder}{directory}/");
            if read(&format!("{below}workflow.knime")).is_err() {
                nodes.push(Node {
                    id: full,
                    name,
                    factory: "metanode".to_string(),
                    settings: None,
                });
                continue;
            }
            expanded.push(full.clone());
            level(
                read,
                &below,
                &format!("{full}:"),
                &format!("{name} / "),
                Some(&full),
                nodes,
                links,
                depth + 1,
            )?;
        }
    }
    let port = |c: Config, key: &str| c.value(key).and_then(|v| v.parse().ok()).unwrap_or(0);
    for c in root
        .at("connections")
        .into_iter()
        .flat_map(Config::children)
    {
        let (Some(source), Some(target)) = (c.value("sourceID"), c.value("destID")) else {
            continue;
        };
        let (source_port, target_port) = (port(c, "sourcePort"), port(c, "destPort"));
        let from = match owner {
            Some(owner) if source == "-1" || inside_in.as_ref() == Some(&source) => {
                End::Node(format!("{owner}/in/"), source_port)
            }
            _ => {
                let id = format!("{ids}{source}");
                if expanded.contains(&id) {
                    End::Node(format!("{id}/out/"), source_port)
                } else {
                    End::Node(id, source_port)
                }
            }
        };
        let to = match owner {
            Some(owner) if target == "-1" || inside_out.as_ref() == Some(&target) => {
                End::Node(format!("{owner}/out/"), target_port)
            }
            _ => {
                let id = format!("{ids}{target}");
                if expanded.contains(&id) {
                    End::Node(format!("{id}/in/"), target_port)
                } else {
                    End::Node(id, target_port)
                }
            }
        };
        links.push((from, to));
    }
    Ok(())
}

/// The node types of a workflow.
pub fn inventory(read: &ReadFile) -> Result<Vec<String>, String> {
    Ok(parse(read)?.nodes.into_iter().map(|n| n.factory).collect())
}

/// Converts a workflow. `name` names the pipeline. The pipeline is checked
/// with the Hoppin parser before it is returned.
pub fn convert(read: &ReadFile, name: &str) -> Result<KnimeWorkflow, String> {
    let workflow = parse(read)?;
    let converted = nodes::convert(&workflow, name, false)?;
    hoppin_engine::definition::parse(&converted.pipeline)
        .and_then(|d| d.order().map(drop))
        .map_err(|e| format!("the converted pipeline is not valid: {e}"))?;
    Ok(converted)
}

/// A draft of a workflow that does not convert: a node that cannot be
/// converted is a `todo` step, so the file does not run until those are
/// replaced by hand.
pub fn convert_draft(read: &ReadFile, name: &str) -> Result<KnimeWorkflow, String> {
    nodes::convert(&parse(read)?, name, true)
}
