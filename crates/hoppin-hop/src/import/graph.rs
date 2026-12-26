//! Hop's Neo4j transforms and actions: connections from the project
//! metadata, the Neo4j Cypher transform as a
//! `neo4j-cypher` step, and Cypher scripts, indexes and constraints as
//! Cypher statements for a `sql` action on a Neo4j address.

use hoppin_engine::definition::{StepDef, StepKind};
use hoppin_engine::neo4j::CypherOptions;
use serde_json::Value;

use super::context::{DbCtx, connection_parameter};
use crate::model::Step;
use crate::xml::Element;

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).map(str::trim).filter(|t| !t.is_empty())
}

fn yes(e: &Element, name: &str) -> bool {
    matches!(txt(e, name), Some("Y" | "y" | "true"))
}

impl DbCtx<'_> {
    /// The `${NEO4J_..._URL}` parameter for Hop Neo4j connection `name`.
    pub(crate) fn neo4j_url(
        &mut self,
        name: &str,
        notes: &mut Vec<String>,
    ) -> Result<String, String> {
        let base = connection_parameter(name);
        let param = format!(
            "NEO4J_{}",
            if base == "DB_URL" { "URL".into() } else { base }
        );
        if self.urls.iter().any(|(p, _)| *p == param) {
            return Ok(format!("${{{param}}}"));
        }
        // Hop 2.20 keeps `neo4j-connection`; newer versions keep every graph
        // database under `graph-database-connection`, by type.
        let find = |folder: &str| {
            std::fs::read_dir(self.project.metadata_folder.join(folder))
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .filter_map(|p| crate::project::read_json(&p).ok())
                .find(|j| j["name"].as_str() == Some(name))
        };
        let found = match find("neo4j-connection") {
            Some(json) => Some(json),
            None => match find("graph-database-connection") {
                Some(json) => match json["graphDatabase"].as_object() {
                    Some(types) if types.contains_key("NEO4J") => Some(types["NEO4J"].clone()),
                    types => {
                        let kind = types.and_then(|t| t.keys().next()).map_or("unknown", |k| k);
                        return Err(format!(
                            "graph connection `{name}` is {kind}; Hoppin connects to Neo4j only"
                        ));
                    }
                },
                None => None,
            },
        };
        let Some(json) = found else {
            notes.push(format!(
                "Neo4j connection `{name}` was not found in the project metadata; set {param} (neo4j+http://user:password@host:7474/database)"
            ));
            self.urls.push((param.clone(), String::new()));
            return Ok(format!("${{{param}}}"));
        };
        let get = |k: &str| json[k].as_str().unwrap_or("").trim().to_string();
        let flag = |k: &str| json[k].as_bool().unwrap_or(false);
        let secure = flag("usingEncryption");
        let port = match get("browserPort") {
            p if p.is_empty() && secure => "7473".into(),
            p if p.is_empty() => "7474".into(),
            p => p,
        };
        if json["manualUrls"].as_array().is_some_and(|a| !a.is_empty()) {
            notes.push(format!(
                "Neo4j connection `{name}` lists manual URLs; check the address in {param}"
            ));
        }
        notes.push(format!(
            "Neo4j connection `{name}`: Hoppin talks to the HTTP port ({port}), not Bolt; open it on the server"
        ));
        let user = get("username");
        let password = get("password");
        let password = if password.starts_with("${") && password.ends_with('}') {
            format!(":{password}")
        } else {
            if !password.is_empty() {
                notes.push(format!(
                    "Neo4j connection `{name}`: the password is not written to the file; set {param} with the password"
                ));
            }
            String::new()
        };
        let login = if user.is_empty() {
            String::new()
        } else {
            format!("{user}{password}@")
        };
        let scheme = if secure { "neo4j+https" } else { "neo4j+http" };
        let mut url = format!("{scheme}://{login}{}:{port}", get("server"));
        let database = get("databaseName");
        if !database.is_empty() {
            url = format!("{url}/{database}");
        }
        self.urls.push((param.clone(), url));
        Ok(format!("${{{param}}}"))
    }
}

/// The type name of `param-types` / `returns` for a Hop type, and whether
/// the values differ from Hop's.
fn value_type(hop: &str) -> (&'static str, bool) {
    match hop {
        "String" => ("string", false),
        "Integer" => ("integer", false),
        "Float" | "Number" => ("number", false),
        "Boolean" => ("boolean", false),
        "BigNumber" => ("number", true),
        _ => ("string", true),
    }
}

/// The `inner` elements of `outer`.
fn list<'a>(e: &'a Element, outer: &'a str, inner: &'a str) -> Vec<&'a Element> {
    e.child(outer)
        .map(|c| c.children_named(inner).collect())
        .unwrap_or_default()
}

/// Hop's Neo4j Cypher transform.
pub(super) fn cypher(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "returning_graph") {
        return Err("returns a graph value; not supported yet (return properties instead)".into());
    }
    let connection = txt(e, "connection").ok_or("no Neo4j connection is set")?;
    let query_column = if yes(e, "cypher_from_field") {
        Some(
            txt(e, "cypher_field")
                .ok_or("no field with the Cypher is set")?
                .to_string(),
        )
    } else {
        None
    };
    let query = if query_column.is_some() {
        String::new()
    } else {
        e.raw_text_of("cypher")
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or("no Cypher statement is set")?
            .to_string()
    };
    let (mut params, mut param_types) = (Vec::new(), Vec::new());
    for m in list(e, "mappings", "mapping") {
        let name = txt(m, "parameter").ok_or("a parameter without a name")?;
        let field = txt(m, "field").ok_or("a parameter without a field")?;
        params.push((name.to_string(), field.to_string()));
        let hop = txt(m, "type").unwrap_or("String");
        match hop {
            "String" | "Integer" | "Float" | "Number" | "Boolean" => {
                param_types.push((name.to_string(), value_type(hop).0.to_string()));
            }
            _ => note(format!(
                "parameter {name} is a {hop} in Hop and is sent as text or number; wrap it in the statement (for example datetime(${name}))"
            )),
        }
    }
    let mut returns = Vec::new();
    for r in list(e, "returns", "return") {
        let name = txt(r, "name").ok_or("a returned value without a name")?;
        let hop = txt(r, "type").unwrap_or("String");
        let (ty, differs) = value_type(hop);
        let graph_value = matches!(
            txt(r, "source_type"),
            Some("Node" | "Relationship" | "Path" | "List" | "Map")
        );
        if differs || graph_value {
            note(format!(
                "{name} is returned as {ty}; its text can differ from Hop's"
            ));
        }
        returns.push((name.to_string(), ty.to_string()));
    }
    let unwind = if yes(e, "unwind") {
        if query_column.is_some() {
            return Err("unwind with the Cypher from a field is not supported yet".into());
        }
        if !returns.is_empty() {
            note("with unwind, only the returned values are passed on".into());
        }
        Some(
            txt(e, "unwind_map")
                .ok_or("unwind without a map name")?
                .to_string(),
        )
    } else {
        None
    };
    let batch_size = match txt(e, "batch_size") {
        Some(n) if unwind.is_some() => n
            .parse::<usize>()
            .map_err(|_| format!("batch size `{n}` is not a number"))?
            .max(1),
        Some(n) => {
            if n.parse::<usize>().is_ok_and(|n| n > 1) {
                note(
                    "each row's statement is committed on its own (Hop commits a batch of rows)"
                        .into(),
                );
            }
            1
        }
        None => 1,
    };
    let url = db.neo4j_url(connection, notes)?;
    let step = StepDef {
        name: s.name.clone(),
        kind: StepKind::Cypher(Box::new(CypherOptions {
            url,
            query,
            query_column,
            params,
            param_types,
            returns,
            unwind,
            batch_size,
            keep_input: false,
        })),
        note: None,
    };
    Ok(fed_or_once(s, db, step))
}

/// Texts of the `name` elements of `e`.
fn texts<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a str> {
    e.children_named(name)
        .map(|c| c.text.trim())
        .filter(|t| !t.is_empty())
}

/// The statement Hop's Cypher Builder writes from its operations, and the
/// columns its RETURN gives with their Hop types. `rows` is the unwind
/// alias (empty: one statement per row).
fn built_cypher(e: &Element, rows: &str) -> Result<(String, Vec<(String, String)>), String> {
    let value = |parameter: &str| {
        if rows.is_empty() {
            format!("${parameter}")
        } else {
            format!("{rows}.{parameter}")
        }
    };
    let mut lines = Vec::new();
    if !rows.is_empty() {
        lines.push(format!("UNWIND $rows AS {rows}"));
    }
    let mut returns = Vec::new();
    for op in list(e, "operations", "operation") {
        let kind = txt(op, "operationType").ok_or("an operation without a type")?;
        let need =
            |k: &str| txt(op, k).ok_or_else(|| format!("a {kind} operation without its {k}"));
        let node = || -> Result<String, String> {
            let mut out = need("alias")?.to_string();
            for label in texts(op, "labels") {
                out = format!("{out}:{label}");
            }
            let mut keys = Vec::new();
            for key in op.children_named("keys") {
                let name = txt(key, "name").ok_or("a key without a name")?;
                let parameter = txt(key, "parameter").ok_or("a key without a parameter")?;
                keys.push(format!("{name}:{}", value(parameter)));
            }
            if !keys.is_empty() {
                out = format!("{out} {{{}}}", keys.join(", "));
            }
            Ok(format!("({out})"))
        };
        // `alias.name=value` of each property; `alias` when the property
        // names none.
        let assignments = |alias: Option<&str>| -> Result<String, String> {
            let mut out = Vec::new();
            for p in op.children_named("properties") {
                let name = txt(p, "name").ok_or("a property without a name")?;
                let alias = match alias {
                    Some(a) => a,
                    None => txt(p, "alias").ok_or("a property without an alias")?,
                };
                let v = match txt(p, "expression") {
                    Some(x) => x.to_string(),
                    None => value(txt(p, "parameter").ok_or("a property without a value")?),
                };
                out.push(format!("{alias}.{name}={v}"));
            }
            Ok(out.join(", "))
        };
        match kind {
            "MATCH" => lines.push(format!("MATCH {}", node()?)),
            "MERGE" | "CREATE" => {
                let set = assignments(Some(need("alias")?))?;
                let set = if set.is_empty() {
                    String::new()
                } else {
                    format!(" SET {set}")
                };
                lines.push(format!("{kind} {}{set}", node()?));
            }
            "SET" => lines.push(format!("SET {}", assignments(None)?)),
            "DELETE" => {
                let detach = if yes(op, "detach") { "DETACH " } else { "" };
                let what = need("alias")?;
                lines.push(format!("{detach}DELETE {what}"));
            }
            "EDGE_MATCH" | "EDGE_MERGE" | "EDGE_CREATE" => {
                let word = kind.trim_start_matches("EDGE_");
                lines.push(format!(
                    "{word} ({})-[{}:{}]->({})",
                    need("sourceAlias")?,
                    need("edgeAlias")?,
                    need("edgeLabel")?,
                    need("targetAlias")?
                ));
            }
            "ORDER_BY" => {
                let mut by = Vec::new();
                for p in op.children_named("properties") {
                    let mut x = match txt(p, "expression") {
                        Some(x) => x.to_string(),
                        None => format!(
                            "{}.{}",
                            txt(p, "alias").ok_or("an ORDER BY without an alias")?,
                            txt(p, "name").ok_or("an ORDER BY without a property")?
                        ),
                    };
                    if yes(p, "descending") {
                        x.push_str(" DESC");
                    }
                    by.push(x);
                }
                lines.push(format!("ORDER BY {}", by.join(", ")));
            }
            "RETURN" => {
                let mut out = Vec::new();
                for r in op.children_named("returnValues") {
                    let property = txt(r, "property");
                    let x = match (txt(r, "expression"), txt(r, "parameter")) {
                        (Some(_), Some(parameter)) => format!("${parameter}"),
                        (Some(x), None) => x.to_string(),
                        (None, _) => format!(
                            "{}.{}",
                            txt(r, "alias").ok_or("a returned value without an alias")?,
                            property.ok_or("a returned value without a property")?
                        ),
                    };
                    let name = txt(r, "rename")
                        .or(property)
                        .ok_or("name the returned expression (rename)")?;
                    out.push(format!("{x} AS {name}"));
                    returns.push((
                        name.to_string(),
                        txt(r, "hopType").unwrap_or("String").to_string(),
                    ));
                }
                lines.push(format!("RETURN {}", out.join(", ")));
            }
            other => return Err(format!("the {other} operation is not supported yet")),
        }
    }
    if lines.is_empty() {
        return Err("no operations are listed".into());
    }
    Ok((lines.join("\n"), returns))
}

/// Hop's Neo4j Cypher Builder: the statement it would write, as a
/// `neo4j-cypher` step.
pub(super) fn builder(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    let connection = txt(e, "connectionName").ok_or("no Neo4j connection is set")?;
    let rows = txt(e, "unwindAlias").unwrap_or("");
    let (query, returned) = built_cypher(e, rows)?;
    let (mut params, mut param_types) = (Vec::new(), Vec::new());
    for p in list(e, "parameters", "parameter") {
        let name = txt(p, "name").ok_or("a parameter without a name")?;
        let field = txt(p, "inputFieldName").ok_or("a parameter without a field")?;
        params.push((name.to_string(), field.to_string()));
        let hop = txt(p, "neoType").unwrap_or("String");
        match hop {
            "String" | "Integer" | "Float" | "Number" | "Boolean" => {
                param_types.push((name.to_string(), value_type(hop).0.to_string()));
            }
            _ => note(format!(
                "parameter {name} is a {hop} in Hop and is sent as text or number; wrap it in the statement"
            )),
        }
    }
    let mut returns = Vec::new();
    for (name, hop) in returned {
        let (ty, differs) = value_type(&hop);
        if differs {
            note(format!(
                "{name} is returned as {ty}; its text can differ from Hop's"
            ));
        }
        returns.push((name, ty.to_string()));
    }
    let unwind = (!rows.is_empty()).then(|| "rows".to_string());
    if unwind.is_some() && !returns.is_empty() {
        note("with unwind, only the returned values are passed on".into());
    }
    let batch_size = match txt(e, "batchSize") {
        Some(n) if unwind.is_some() => n
            .parse::<usize>()
            .map_err(|_| format!("batch size `{n}` is not a number"))?
            .max(1),
        _ => {
            if unwind.is_none() {
                note("each row's statement is committed on its own".into());
            }
            1
        }
    };
    let url = db.neo4j_url(connection, notes)?;
    Ok(fed_or_once(
        s,
        db,
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Cypher(Box::new(CypherOptions {
                url,
                query,
                query_column: None,
                params,
                param_types,
                returns,
                unwind,
                batch_size,
                keep_input: false,
            })),
            note: None,
        },
    ))
}

/// What Hop's Neo4j Output does with a node or the relationship.
#[derive(Clone, Copy, PartialEq)]
enum Write {
    Create,
    Merge,
    Match,
}

/// Hop's Neo4j Output: nodes and a relationship written from fields, as
/// the statement Hop sends for each batch of rows.
pub(super) fn output(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "returning_graph") {
        return Err("returns a graph value; not supported yet".into());
    }
    let connection = txt(e, "connection").ok_or("no Neo4j connection is set")?;
    if txt(e, "relationship_value").is_some() {
        return Err("takes the relationship type from a field; not supported yet".into());
    }
    let relationship = txt(e, "relationship");
    let only_relationships = yes(e, "only_create_relationships");
    let default = if yes(e, "use_create") {
        Write::Create
    } else {
        Write::Merge
    };
    let mut params: Vec<(String, String)> = Vec::new();
    let mut param_types: Vec<(String, String)> = Vec::new();
    // The `pr.pN` expressions of the key and the other properties.
    let mut properties = |list: Vec<&Element>| -> Result<(Vec<_>, Vec<_>), String> {
        let (mut keys, mut others) = (Vec::new(), Vec::new());
        for p in list {
            let field = txt(p, "value").ok_or("a property without a field")?;
            let name = txt(p, "name").unwrap_or(field);
            let parameter = format!("p{}", params.len());
            params.push((parameter.clone(), field.to_string()));
            match txt(p, "type").unwrap_or("String") {
                "Array" => return Err("array properties are not supported yet".into()),
                hop @ ("String" | "Integer" | "Float" | "Boolean") => {
                    param_types.push((parameter.clone(), value_type(hop).0.to_string()));
                }
                hop => note(format!(
                    "{name} is a {hop} in Hop and is stored as text or number"
                )),
            }
            let entry = (quote(name), format!("pr.{parameter}"));
            if yes(p, "primary") {
                keys.push(entry);
            } else {
                others.push(entry);
            }
        }
        Ok((keys, others))
    };
    let mut lines = vec!["UNWIND $props AS pr".to_string()];
    let mut nodes = 0;
    for (tag, read_only, variable) in [
        ("from", "read_only_from_node", "f"),
        ("to", "read_only_to_node", "t"),
    ] {
        let Some(node) = e.child(tag) else { continue };
        let mut labels = String::new();
        for label in node.child("labels").into_iter().flat_map(|l| &l.children) {
            let text = label.text.trim();
            match label.name.as_str() {
                "value" if !text.is_empty() => labels.push_str(&format!(":{}", quote(text))),
                "label" if !text.is_empty() => {
                    return Err("takes a node label from a field; not supported yet".into());
                }
                _ => {}
            }
        }
        if labels.is_empty() {
            continue;
        }
        nodes += 1;
        let (keys, others) = properties(list(node, "properties", "property"))?;
        if relationship.is_some() && keys.is_empty() {
            return Err(format!(
                "the `{tag}` node of a relationship needs a primary property"
            ));
        }
        let write = if yes(node, read_only) || only_relationships {
            Write::Match
        } else {
            default
        };
        let word = match write {
            Write::Create => "CREATE",
            Write::Merge => "MERGE",
            Write::Match => "MATCH",
        };
        let keys: Vec<String> = keys.iter().map(|(n, v)| format!("{n}: {v}")).collect();
        let keys = if keys.is_empty() {
            String::new()
        } else {
            format!(" {{ {} }}", keys.join(", "))
        };
        lines.push(format!("{word} ({variable}{labels}{keys})"));
        if write != Write::Match && !others.is_empty() {
            let set: Vec<String> = others
                .iter()
                .map(|(n, v)| format!("{variable}.{n} = {v}"))
                .collect();
            lines.push(format!("SET {}", set.join(", ")));
        }
    }
    if nodes == 0 {
        return Err("no node has a label".into());
    }
    if let Some(kind) = relationship {
        if nodes < 2 {
            return Err("a relationship needs both nodes".into());
        }
        let word = if default == Write::Create || only_relationships {
            "CREATE"
        } else {
            "MERGE"
        };
        lines.push(format!("{word} (f)-[r:{}]->(t)", quote(kind)));
        let (keys, others) = properties(list(e, "relprops", "relprop"))?;
        let set: Vec<String> = keys
            .iter()
            .chain(&others)
            .map(|(n, v)| format!("r.{n} = {v}"))
            .collect();
        if !set.is_empty() {
            lines.push(format!("SET {}", set.join(", ")));
        }
    }
    if yes(e, "create_indexes") {
        note("indexes on the primary properties are not created; create them once".into());
    }
    let batch_size = txt(e, "batch_size")
        .map(|n| {
            n.parse::<usize>()
                .map_err(|_| format!("batch size `{n}` is not a number"))
        })
        .transpose()?
        .unwrap_or(1)
        .max(1);
    let url = db.neo4j_url(connection, notes)?;
    Ok(fed_or_once(
        s,
        db,
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Cypher(Box::new(CypherOptions {
                url,
                query: lines.join("\n"),
                params,
                param_types,
                unwind: Some("props".into()),
                batch_size,
                keep_input: true,
                ..CypherOptions::default()
            })),
            note: None,
        },
    ))
}

/// A model node written by a row. A self-relationship uses one node twice,
/// told apart by the hint.
struct ModelNode<'a> {
    name: &'a str,
    hint: &'a str,
    labels: String,
    keys: Vec<(String, String)>,
    others: Vec<(String, String)>,
    /// Labels set only for rows whose value matches: condition, label.
    added: Vec<(String, String)>,
}

/// A statement run only for the rows where `condition` holds.
fn only_when(condition: &str, statement: &str) -> String {
    format!("FOREACH (_ IN CASE WHEN {condition} THEN [1] ELSE [] END | {statement})")
}

/// A Cypher text literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Hop's Neo4j Graph Output: fields mapped onto the nodes and relationships
/// of a graph model, as the statement Hop sends for each batch of rows.
pub(super) fn graph_output(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "returning_graph") {
        return Err("returns a graph value; not supported yet".into());
    }
    let connection = txt(e, "connection").ok_or("no Neo4j connection is set")?;
    let model_name = txt(e, "model").ok_or("no graph model is set")?;
    let model = std::fs::read_dir(db.project.metadata_folder.join("neo4j-graph-model"))
        .into_iter()
        .flatten()
        .filter_map(|f| f.ok().map(|f| f.path()))
        .filter_map(|p| crate::project::read_json(&p).ok())
        .find(|j| j["name"].as_str() == Some(model_name))
        .ok_or_else(|| {
            format!("graph model `{model_name}` was not found in the project metadata")
        })?;
    let items = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let model_nodes = items(&model["nodes"]);
    let model_relationships = items(&model["relationships"]);
    let named = |list: &[Value], name: &str| {
        list.iter()
            .find(|v| v["name"].as_str() == Some(name))
            .cloned()
    };

    let mut params: Vec<(String, String)> = Vec::new();
    let mut param_types: Vec<(String, String)> = Vec::new();
    let mut nodes: Vec<ModelNode> = Vec::new();
    // Relationship name and `property = value`.
    let mut relationship_sets: Vec<(&str, String)> = Vec::new();
    for m in list(e, "mappings", "mapping") {
        let field = txt(m, "source_field").ok_or("a mapping without a field")?;
        let target = txt(m, "target_name").ok_or("a mapping without a target")?;
        let property = txt(m, "target_property").ok_or("a mapping without a property")?;
        let relationship = txt(m, "target_type") == Some("Relationship");
        let of = if relationship {
            named(&model_relationships, target)
        } else {
            named(&model_nodes, target)
        }
        .ok_or_else(|| format!("`{target}` is not in graph model `{model_name}`"))?;
        let found = named(&items(&of["properties"]), property)
            .ok_or_else(|| format!("`{target}` has no property `{property}` in the model"))?;
        let parameter = format!("p{}", params.len());
        params.push((parameter.clone(), field.to_string()));
        match found["type"].as_str().unwrap_or("String") {
            hop @ ("String" | "Integer" | "Float" | "Boolean") => {
                param_types.push((parameter.clone(), value_type(hop).0.to_string()));
            }
            hop @ ("Date" | "LocalDateTime" | "DateTime") => note(format!(
                "{property} is a {hop} in Hop and is stored as text"
            )),
            hop => return Err(format!("{hop} properties are not supported yet")),
        }
        let value = format!("pr.{parameter}");
        if relationship {
            relationship_sets.push((target, format!("r.{} = {value}", quote(property))));
            continue;
        }
        let hint = txt(m, "target_hint").unwrap_or("None");
        let index = match nodes
            .iter()
            .position(|n| n.name == target && n.hint == hint)
        {
            Some(i) => i,
            None => {
                let mut labels: Vec<String> = items(&of["labels"])
                    .iter()
                    .filter_map(|l| l.as_str().map(quote))
                    .collect();
                let mut added = Vec::new();
                for mapping in list(e, "node_mappings", "node_mapping") {
                    if txt(mapping, "node_name") != Some(target) {
                        continue;
                    }
                    match txt(mapping, "node_mapping_type").unwrap_or("all") {
                        "all" => {}
                        "first" => labels.truncate(1),
                        "add-label" => {
                            let field = txt(mapping, "field_name")
                                .ok_or("a label mapping without a field")?;
                            let value = txt(mapping, "field_value")
                                .ok_or("a label mapping without a value")?;
                            let label = txt(mapping, "target_label")
                                .ok_or("a label mapping without a label")?;
                            let parameter = choice(field, &mut params, &mut param_types);
                            added.push((
                                format!("pr.{parameter} = {}", literal(value)),
                                quote(label),
                            ));
                        }
                        _ => {
                            return Err(
                                "picks the labels to match from a field; not supported yet".into(),
                            );
                        }
                    }
                }
                let explicit: Vec<&str> = list(e, "node_mappings", "node_mapping")
                    .into_iter()
                    .filter(|m| txt(m, "node_name") == Some(target))
                    .map(|m| txt(m, "node_mapping_type").unwrap_or("all"))
                    .collect();
                if !explicit.is_empty() && explicit.iter().all(|t| *t == "add-label") {
                    labels.clear();
                }
                if labels.is_empty() {
                    return Err(format!("node `{target}` has no label to match on"));
                }
                nodes.push(ModelNode {
                    name: target,
                    hint,
                    labels: labels.iter().map(|l| format!(":{l}")).collect(),
                    keys: Vec::new(),
                    others: Vec::new(),
                    added,
                });
                nodes.len() - 1
            }
        };
        let entry = (quote(property), value);
        if found["primary"].as_bool() == Some(true) {
            nodes[index].keys.push(entry);
        } else {
            nodes[index].others.push(entry);
        }
    }
    if nodes.is_empty() {
        return Err("no field is mapped to a node".into());
    }
    if let Some(n) = nodes.iter().find(|n| n.keys.is_empty()) {
        return Err(format!("node `{}` has no primary property mapped", n.name));
    }

    // Which relationships of the model join the nodes written.
    let mut links: Vec<(usize, usize, Value, Vec<String>)> = Vec::new();
    for (a, source) in nodes.iter().enumerate() {
        for (b, target) in nodes.iter().enumerate() {
            if a == b
                || source.hint == "SelfRelationshipTarget"
                || target.hint == "SelfRelationshipSource"
            {
                continue;
            }
            let same =
                |v: &Value, name: &str| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(name));
            for r in &model_relationships {
                if !same(&r["nodeSource"], source.name) || !same(&r["nodeTarget"], target.name) {
                    continue;
                }
                let (mut add, mut avoid) = (false, false);
                let mut when = Vec::new();
                for mapping in list(e, "relationship_mappings", "relationship_mapping") {
                    let between = txt(mapping, "source_node") == Some(source.name)
                        && txt(mapping, "target_node") == Some(target.name);
                    match txt(mapping, "relationship_mapping_type") {
                        Some("using-value")
                            if txt(mapping, "relationship_name") == r["name"].as_str() =>
                        {
                            let field = txt(mapping, "field_name")
                                .ok_or("a relationship mapping without a field")?;
                            let value = txt(mapping, "field_value")
                                .ok_or("a relationship mapping without a value")?;
                            let parameter = choice(field, &mut params, &mut param_types);
                            when.push(format!("pr.{parameter} = {}", literal(value)));
                        }
                        Some("all") => add |= between,
                        Some("no-relationship") => avoid |= between,
                        _ => {}
                    }
                }
                if add {
                    links.push((a, b, r.clone(), Vec::new()));
                } else if !avoid {
                    links.push((a, b, r.clone(), when));
                }
            }
        }
    }

    let mut lines = vec!["UNWIND $props AS pr".to_string()];
    let written: Vec<usize> = (0..nodes.len())
        .filter(|i| links.is_empty() || links.iter().any(|(a, b, ..)| a == i || b == i))
        .collect();
    // Hop leaves out a node whose primary property is null.
    if written.len() == 1 {
        let present: Vec<String> = nodes[written[0]]
            .keys
            .iter()
            .map(|(_, v)| format!("{v} IS NOT NULL"))
            .collect();
        lines.push(format!("WITH pr WHERE {}", present.join(" AND ")));
    } else {
        note("a null primary property stops the run (Hop leaves that node out)".into());
    }
    for &i in &written {
        let n = &nodes[i];
        let keys: Vec<String> = n.keys.iter().map(|(n, v)| format!("{n}: {v}")).collect();
        lines.push(format!(
            "MERGE (n{i}{} {{ {} }})",
            n.labels,
            keys.join(", ")
        ));
        if !n.others.is_empty() {
            let set: Vec<String> = n
                .others
                .iter()
                .map(|(p, v)| format!("n{i}.{p} = {v}"))
                .collect();
            lines.push(format!("SET {}", set.join(", ")));
        }
        for (condition, label) in &n.added {
            lines.push(only_when(condition, &format!("SET n{i}:{label}")));
        }
    }
    for (number, (a, b, r, when)) in links.iter().enumerate() {
        let name = r["name"].as_str().unwrap_or("");
        let label = r["label"]
            .as_str()
            .ok_or("a relationship without a label")?;
        let alias = format!("r{number}");
        let mut statement = format!("MERGE (n{a})-[{alias}:{}]->(n{b})", quote(label));
        let set: Vec<String> = relationship_sets
            .iter()
            .filter(|(of, _)| *of == name)
            .map(|(_, s)| format!("{alias}{}", &s[1..]))
            .collect();
        if !set.is_empty() {
            statement.push_str(&format!(" SET {}", set.join(", ")));
        }
        lines.push(if when.is_empty() {
            statement
        } else {
            only_when(&when.join(" OR "), &statement)
        });
    }
    if yes(e, "create_indexes") {
        note("indexes on the primary properties are not created; create them once".into());
    }
    if yes(e, "validate_against_model") {
        note("rows are not validated against the graph model".into());
    }
    let batch_size = txt(e, "batch_size")
        .map(|n| {
            n.parse::<usize>()
                .map_err(|_| format!("batch size `{n}` is not a number"))
        })
        .transpose()?
        .unwrap_or(1)
        .max(1);
    let url = db.neo4j_url(connection, notes)?;
    Ok(fed_or_once(
        s,
        db,
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Cypher(Box::new(CypherOptions {
                url,
                query: lines.join("\n"),
                params,
                param_types,
                unwind: Some("props".into()),
                batch_size,
                keep_input: true,
                ..CypherOptions::default()
            })),
            note: None,
        },
    ))
}

/// The parameter holding `field` as text, to choose labels or relationships.
fn choice(
    field: &str,
    params: &mut Vec<(String, String)>,
    param_types: &mut Vec<(String, String)>,
) -> String {
    let parameter = format!("p{}", params.len());
    params.push((parameter.clone(), field.to_string()));
    param_types.push((parameter.clone(), "string".into()));
    parameter
}

/// Without input rows Hop runs the statement once.
fn fed_or_once(s: &Step, db: &DbCtx, step: StepDef) -> Vec<StepDef> {
    if db.fed.contains(&s.name) {
        return vec![step];
    }
    vec![
        StepDef {
            name: crate::import::named(&s.name, "start"),
            kind: StepKind::DataGrid {
                columns: vec!["start".into()],
                rows: vec![vec!["1".into()]],
                repeat: 1,
            },
            note: None,
        },
        step,
    ]
}

fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// The statement for one `<update>` of the index or constraint action, as
/// Hop's Neo4j dialect writes it.
fn schema_statement(u: &Element, constraint: bool) -> Result<String, String> {
    let name = txt(u, "index_name").unwrap_or("");
    let kind = if constraint { "constraint" } else { "index" };
    let create = match txt(u, "update_type").unwrap_or("CREATE") {
        "CREATE" => true,
        "DROP" => false,
        other => return Err(format!("{other} of a {kind} is not supported yet")),
    };
    let vector =
        !constraint && txt(u, "index_type").is_some_and(|t| t.eq_ignore_ascii_case("VECTOR"));
    if !create {
        if name.is_empty() {
            return Err(format!("dropping a {kind} needs its name"));
        }
        let what = if constraint { "CONSTRAINT" } else { "INDEX" };
        return Ok(format!("DROP {what} {} IF EXISTS", quote(name)));
    }
    let object = txt(u, "object_name").ok_or(format!("a {kind} without a label"))?;
    let variable = if txt(u, "object_type") == Some("RELATIONSHIP") {
        "r"
    } else {
        "n"
    };
    let pattern = if variable == "r" {
        format!("()-[r:{}]-()", quote(object))
    } else {
        format!("(n:{})", quote(object))
    };
    let properties: Vec<String> = txt(u, "object_properties")
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("{variable}.{}", quote(p)))
        .collect();
    if properties.is_empty() {
        return Err(format!("a {kind} without properties"));
    }
    let list = properties.join(", ");
    if vector {
        if name.is_empty() || properties.len() != 1 {
            return Err("a vector index needs a name and one property".into());
        }
        let dimensions = txt(u, "vector_dimensions").ok_or("a vector index without dimensions")?;
        let similarity = txt(u, "vector_similarity").unwrap_or("COSINE");
        return Ok(format!(
            "CREATE VECTOR INDEX {} IF NOT EXISTS FOR {pattern} ON ({list}) OPTIONS {{indexConfig: {{`vector.dimensions`: {dimensions}, `vector.similarity_function`: '{}'}}}}",
            quote(name),
            similarity.to_ascii_lowercase()
        ));
    }
    if !constraint {
        let name = if name.is_empty() {
            String::new()
        } else {
            format!("{} ", quote(name))
        };
        return Ok(format!(
            "CREATE INDEX {name}IF NOT EXISTS FOR {pattern} ON ({list})"
        ));
    }
    if name.is_empty() {
        return Err("creating a constraint needs a name".into());
    }
    let require = match txt(u, "constraint_type").unwrap_or("UNIQUE") {
        "UNIQUE" if properties.len() > 1 => format!("({list}) IS UNIQUE"),
        "UNIQUE" => format!("{list} IS UNIQUE"),
        "NOT_NULL" if properties.len() == 1 => format!("{list} IS NOT NULL"),
        "NODE_KEY" => format!("({list}) IS NODE KEY"),
        other => return Err(format!("a {other} constraint on {list} is not supported")),
    };
    Ok(format!(
        "CREATE CONSTRAINT {} IF NOT EXISTS FOR {pattern} REQUIRE {require}",
        quote(name)
    ))
}

/// The script of the index (`constraint = false`) or constraint action.
pub(crate) fn schema_script(e: &Element, constraint: bool) -> Result<String, String> {
    let updates = e
        .child("updates")
        .map(|u| u.children_named("update").collect::<Vec<_>>())
        .unwrap_or_default();
    if updates.is_empty() {
        return Err("no index or constraint is listed".into());
    }
    let statements = updates
        .into_iter()
        .map(|u| schema_statement(u, constraint))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(statements.join("\n;\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_graph_databases_are_not_neo4j() {
        let dir = std::env::temp_dir().join(format!("hoppin-graphdb-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("metadata/graph-database-connection")).unwrap();
        for (file, kind) in [("a", "NEO4J"), ("b", "FALKORDB")] {
            std::fs::write(
                dir.join(format!("metadata/graph-database-connection/{file}.json")),
                format!(r#"{{"name":"{file}","graphDatabase":{{"{kind}":{{"server":"h"}}}}}}"#),
            )
            .unwrap();
        }
        let project = crate::project::Project::load(&dir);
        let mut ctx = DbCtx {
            project: &project,
            folder: std::path::Path::new(""),
            urls: vec![],
            connection_variables: Vec::new(),
            fed: Default::default(),
            once_triggers: Default::default(),
            incoming: Default::default(),
            integer_fields: Default::default(),
            typed_fields: Default::default(),
            declared: Default::default(),
            formats: Default::default(),
            mapping_paths: Vec::new(),
        };
        ctx.neo4j_url("a", &mut vec![]).unwrap();
        assert_eq!(ctx.urls[0].1, "neo4j+http://h:7474");
        let err = ctx.neo4j_url("b", &mut vec![]).unwrap_err();
        assert!(err.contains("FALKORDB"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn neo4j_output_writes_the_batch_statement() {
        let project = crate::project::Project::default();
        let mut db = DbCtx {
            project: &project,
            folder: std::path::Path::new(""),
            urls: vec![],
            connection_variables: Vec::new(),
            fed: ["out".to_string()].into(),
            once_triggers: Default::default(),
            incoming: Default::default(),
            integer_fields: Default::default(),
            typed_fields: Default::default(),
            declared: Default::default(),
            formats: Default::default(),
            mapping_paths: Vec::new(),
        };
        let step = Step {
            name: "out".into(),
            type_id: "Neo4JOutput".into(),
            connection: None,
            runs: Vec::new(),
            variables: Default::default(),
            sets_variables: Default::default(),
            element: crate::xml::parse(
                "<transform><connection>g</connection><batch_size>2</batch_size><from><labels><label/><value>P</value></labels><properties><property><name>id</name><value>ID</value><type>Integer</type><primary>Y</primary></property><property><name>name</name><value>NAME</value><type>String</type><primary>N</primary></property></properties></from><to><labels/></to></transform>".as_bytes(),
            )
            .unwrap(),
        };
        let steps = output(&step, &mut Vec::new(), &mut db).unwrap();
        let StepKind::Cypher(c) = &steps[0].kind else {
            panic!()
        };
        assert_eq!(
            c.query,
            "UNWIND $props AS pr\nMERGE (f:`P` { `id`: pr.p0 })\nSET f.`name` = pr.p1"
        );
        assert_eq!(c.params[1], ("p1".to_string(), "NAME".to_string()));
        assert!(c.keep_input);
    }

    #[test]
    fn builder_operations_become_cypher() {
        let e = crate::xml::parse(
            "<transform><operations><operation><operationType>MERGE</operationType><labels>P</labels><alias>n</alias><keys><name>id</name><parameter>pId</parameter></keys><properties><name>name</name><parameter>pName</parameter></properties></operation><operation><operationType>EDGE_CREATE</operationType><sourceAlias>a</sourceAlias><edgeAlias>r</edgeAlias><edgeLabel>NEXT</edgeLabel><targetAlias>b</targetAlias></operation><operation><operationType>RETURN</operationType><returnValues><alias>n</alias><property>id</property><hopType>Integer</hopType></returnValues></operation></operations></transform>".as_bytes(),
        )
        .unwrap();
        let (cypher, returns) = built_cypher(&e, "row").unwrap();
        assert_eq!(
            cypher,
            "UNWIND $rows AS row\nMERGE (n:P {id:row.pId}) SET n.name=row.pName\nCREATE (a)-[r:NEXT]->(b)\nRETURN n.id AS id"
        );
        assert_eq!(returns, [("id".to_string(), "Integer".to_string())]);
    }

    #[test]
    fn indexes_and_constraints_become_cypher() {
        let action = |xml: &str| crate::xml::parse(xml.as_bytes()).unwrap();
        let index = action(
            "<action><updates><update><index_name>i</index_name><object_name>Person</object_name><object_properties>id, name</object_properties><object_type>NODE</object_type><update_type>CREATE</update_type></update><update><index_name>old</index_name><update_type>DROP</update_type></update></updates></action>",
        );
        assert_eq!(
            schema_script(&index, false).unwrap(),
            "CREATE INDEX `i` IF NOT EXISTS FOR (n:`Person`) ON (n.`id`, n.`name`)\n;\nDROP INDEX `old` IF EXISTS"
        );
        let unique = action(
            "<action><updates><update><index_name>u</index_name><object_name>KNOWS</object_name><object_properties>since</object_properties><object_type>RELATIONSHIP</object_type><constraint_type>UNIQUE</constraint_type><update_type>CREATE</update_type></update></updates></action>",
        );
        assert_eq!(
            schema_script(&unique, true).unwrap(),
            "CREATE CONSTRAINT `u` IF NOT EXISTS FOR ()-[r:`KNOWS`]-() REQUIRE r.`since` IS UNIQUE"
        );
        let vector = action(
            "<action><updates><update><index_name>v</index_name><object_name>Doc</object_name><object_properties>embedding</object_properties><index_type>VECTOR</index_type><vector_dimensions>3</vector_dimensions><vector_similarity>EUCLIDEAN</vector_similarity><update_type>CREATE</update_type></update></updates></action>",
        );
        assert_eq!(
            schema_script(&vector, false).unwrap(),
            "CREATE VECTOR INDEX `v` IF NOT EXISTS FOR (n:`Doc`) ON (n.`embedding`) OPTIONS {indexConfig: {`vector.dimensions`: 3, `vector.similarity_function`: 'euclidean'}}"
        );
    }

    #[test]
    fn neo4j_graph_output_maps_the_model() {
        let dir = std::env::temp_dir().join(format!("hoppin-graphmodel-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("metadata/neo4j-graph-model")).unwrap();
        std::fs::write(
            dir.join("metadata/neo4j-graph-model/m.json"),
            r#"{"name":"m",
            "nodes":[
              {"name":"A","labels":["A"],"properties":[{"name":"id","type":"Integer","primary":true},{"name":"n","type":"String","primary":false}]},
              {"name":"B","labels":["B"],"properties":[{"name":"id","type":"Integer","primary":true}]}],
            "relationships":[{"name":"ab","label":"HAS","nodeSource":"A","nodeTarget":"B","properties":[]}]}"#,
        )
        .unwrap();
        let project = crate::project::Project::load(&dir);
        let mut db = DbCtx {
            project: &project,
            folder: std::path::Path::new(""),
            urls: vec![("NEO4J_C".into(), "neo4j+http://h".into())],
            connection_variables: Vec::new(),
            fed: ["g".to_string()].into_iter().collect(),
            once_triggers: Default::default(),
            incoming: Default::default(),
            integer_fields: Default::default(),
            typed_fields: Default::default(),
            declared: Default::default(),
            formats: Default::default(),
            mapping_paths: Vec::new(),
        };
        let mapping = |field: &str, node: &str, property: &str| {
            format!(
                "<mapping><source_field>{field}</source_field><target_hint>None</target_hint><target_name>{node}</target_name><target_property>{property}</target_property><target_type>Node</target_type></mapping>"
            )
        };
        let xml = format!(
            "<transform><name>g</name><type>Neo4jGraphOutput</type><connection>c</connection><model>m</model><batch_size>10</batch_size><mappings>{}{}{}</mappings><relationship_mappings><relationship_mapping><field_name>t</field_name><field_value>it's</field_value><relationship_name>ab</relationship_name><relationship_mapping_type>using-value</relationship_mapping_type></relationship_mapping></relationship_mappings></transform>",
            mapping("aid", "A", "id"),
            mapping("name", "A", "n"),
            mapping("bid", "B", "id"),
        );
        let step = Step {
            name: "g".into(),
            type_id: "Neo4jGraphOutput".into(),
            element: crate::xml::parse(xml.as_bytes()).unwrap(),
            connection: None,
            runs: Vec::new(),
            variables: Default::default(),
            sets_variables: Default::default(),
        };
        let mut notes = Vec::new();
        let steps = graph_output(&step, &mut notes, &mut db).unwrap();
        let StepKind::Cypher(c) = &steps[0].kind else {
            panic!("not a Cypher step")
        };
        assert_eq!(
            c.query,
            "UNWIND $props AS pr\nMERGE (n0:`A` { `id`: pr.p0 })\nSET n0.`n` = pr.p1\nMERGE (n1:`B` { `id`: pr.p2 })\nFOREACH (_ IN CASE WHEN pr.p3 = 'it\\'s' THEN [1] ELSE [] END | MERGE (n0)-[r0:`HAS`]->(n1))"
        );
        assert_eq!(c.params.len(), 4);
        std::fs::remove_dir_all(&dir).ok();
    }
}
