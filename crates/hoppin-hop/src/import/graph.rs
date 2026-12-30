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
    /// The `${NEO4J_..._URL}` (or `MEMGRAPH_`, `FALKORDB_`, `AGE_`)
    /// parameter for Hop graph connection `name`.
    pub(crate) fn neo4j_url(
        &mut self,
        name: &str,
        notes: &mut Vec<String>,
    ) -> Result<String, String> {
        let base = connection_parameter(name);
        let base = if base == "DB_URL" { "URL".into() } else { base };
        if let Some((param, _)) = self.urls.iter().find(|(p, _)| {
            ["NEO4J_", "MEMGRAPH_", "FALKORDB_", "AGE_"]
                .iter()
                .any(|k| p.strip_prefix(k) == Some(base.as_str()))
        }) {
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
            Some(json) => Some(("NEO4J".to_string(), json)),
            None => match find("graph-database-connection") {
                Some(json) => {
                    let types = json["graphDatabase"].as_object();
                    let known = ["NEO4J", "MEMGRAPH", "FALKORDB", "AGE"]
                        .iter()
                        .find_map(|k| types?.get(*k).map(|v| (k.to_string(), v.clone())));
                    let Some(known) = known else {
                        let kind = types.and_then(|t| t.keys().next()).map_or("unknown", |k| k);
                        return Err(format!(
                            "graph connection `{name}` is {kind}; Hoppin connects to Neo4j, Memgraph, FalkorDB and Apache AGE"
                        ));
                    };
                    Some(known)
                }
                None => None,
            },
        };
        let Some((kind, json)) = found else {
            let param = format!("NEO4J_{base}");
            notes.push(format!(
                "Neo4j connection `{name}` was not found in the project metadata; set {param} (neo4j+http://user:password@host:7474/database)"
            ));
            self.urls.push((param.clone(), String::new()));
            return Ok(format!("${{{param}}}"));
        };
        let param = format!("{kind}_{base}");
        let url = graph_url(name, &kind, &json, &param, notes)?;
        self.urls.push((param.clone(), url));
        Ok(format!("${{{param}}}"))
    }
}

/// The address of a connection of type `kind`.
fn graph_url(
    name: &str,
    kind: &str,
    json: &Value,
    param: &str,
    notes: &mut Vec<String>,
) -> Result<String, String> {
    // Settings are text, or numbers for some ports.
    let get = |k: &str| match &json[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let or = |value: String, default: &str| {
        if value.is_empty() {
            default.to_string()
        } else {
            value
        }
    };
    let flag = |k: &str| json[k].as_bool().unwrap_or(false);
    let user = get("username");
    let password = get("password");
    let password = if password.starts_with("${") && password.ends_with('}') {
        format!(":{password}")
    } else {
        if !password.is_empty() {
            notes.push(format!(
                "{kind} connection `{name}`: the password is not written to the file; set {param} with the password"
            ));
        }
        String::new()
    };
    let login = if user.is_empty() {
        String::new()
    } else {
        format!("{user}{password}@")
    };
    if json["manualUrls"].as_array().is_some_and(|a| !a.is_empty()) {
        notes.push(format!(
            "{kind} connection `{name}` lists manual URLs; check the address in {param}"
        ));
    }
    let graph = || {
        let graph = get("graphName");
        if graph.is_empty() {
            Err(format!("graph connection `{name}` names no graph"))
        } else {
            Ok(graph)
        }
    };
    Ok(match kind {
        "MEMGRAPH" => {
            let scheme = if flag("usingEncryption") {
                "bolt+s"
            } else {
                "bolt"
            };
            format!(
                "{scheme}://{login}{}:{}",
                get("server"),
                or(get("boltPort"), "7687")
            )
        }
        "FALKORDB" => {
            let scheme = if flag("usingTls") {
                "falkordbs"
            } else {
                "falkordb"
            };
            format!(
                "{scheme}://{login}{}:{}/{}",
                get("hostname"),
                or(get("port"), "6379"),
                graph()?
            )
        }
        "AGE" => {
            let create = if flag("creatingGraph") {
                "?create=true"
            } else {
                ""
            };
            format!(
                "age://{login}{}:{}/{}/{}{create}",
                get("hostname"),
                or(get("port"), "5432"),
                or(get("databaseName"), "postgres"),
                graph()?
            )
        }
        _ => {
            let secure = flag("usingEncryption");
            let port = or(get("browserPort"), if secure { "7473" } else { "7474" });
            notes.push(format!(
                "Neo4j connection `{name}`: Hoppin talks to the HTTP port ({port}), not Bolt; open it on the server"
            ));
            let scheme = if secure { "neo4j+https" } else { "neo4j+http" };
            let mut url = format!("{scheme}://{login}{}:{port}", get("server"));
            let database = get("databaseName");
            if !database.is_empty() {
                url = format!("{url}/{database}");
            }
            url
        }
    })
}

/// Apache AGE has one label to a node and no `FOREACH`.
fn supported_by(url: &str, query: &str) -> Result<(), String> {
    if url.starts_with("${AGE_") && (query.contains("FOREACH (") || query.contains("`:`")) {
        return Err(
            "Apache AGE has one label per node and no FOREACH; this mapping needs both".into(),
        );
    }
    Ok(())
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
            ..CypherOptions::default()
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
                ..CypherOptions::default()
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
    // The graphs go to Generate CSV, which is converted from these settings.
    if yes(e, "returning_graph") && db.graph_feeds.values().any(|(name, _)| *name == s.name) {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    let falkor = match txt(e, "connection") {
        Some(c) => db.neo4j_url(c, notes)?.starts_with("${FALKORDB_"),
        None => false,
    };
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "returning_graph") {
        return Err("returns a graph value; not supported yet".into());
    }
    let connection = txt(e, "connection").ok_or("no Neo4j connection is set")?;
    // `relationship` names a field, `relationship_value` a fixed type.
    let type_field = txt(e, "relationship");
    let type_fixed = txt(e, "relationship_value");
    let relationship = type_field.or(type_fixed);
    let only_relationships = yes(e, "only_create_relationships");
    let default = if yes(e, "use_create") {
        Write::Create
    } else {
        Write::Merge
    };
    let mut params: Vec<(String, String)> = Vec::new();
    let mut param_types: Vec<(String, String)> = Vec::new();
    let mut name_columns: Vec<(String, String)> = Vec::new();
    // Hop splits the text of an `Array` property at this.
    let separator = txt(e, "array_separator").unwrap_or(",");
    let separator = separator.strip_prefix('\\').unwrap_or(separator);
    let list_type = if separator == "," {
        "list".to_string()
    } else {
        format!("list:{separator}")
    };
    // The `pr.pN` expressions of the key and the other properties.
    let mut properties = |list: Vec<&Element>| -> Result<(Vec<_>, Vec<_>), String> {
        let (mut keys, mut others) = (Vec::new(), Vec::new());
        for p in list {
            let field = txt(p, "value").ok_or("a property without a field")?;
            let name = txt(p, "name").unwrap_or(field);
            let parameter = format!("p{}", params.len());
            params.push((parameter.clone(), field.to_string()));
            match txt(p, "type").unwrap_or("String") {
                "Array" if txt(e, "array_enclosure").is_some() => {
                    return Err("array values with an enclosure are not supported yet".into());
                }
                "Array" => param_types.push((parameter.clone(), list_type.clone())),
                "Vector" => param_types.push((parameter.clone(), "vector".into())),
                hop @ ("String" | "Integer" | "Float" | "Boolean") => {
                    param_types.push((parameter.clone(), value_type(hop).0.to_string()));
                }
                hop => note(format!(
                    "{name} is a {hop} in Hop and is stored as text or number"
                )),
            }
            // FalkorDB indexes only what `vecf32` stored.
            let value = if falkor && txt(p, "type") == Some("Vector") {
                format!("vecf32(pr.{parameter})")
            } else {
                format!("pr.{parameter}")
            };
            let entry = (quote(name), value);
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
    let mut label_notes = Vec::new();
    for (tag, read_only, variable) in [
        ("from", "read_only_from_node", "f"),
        ("to", "read_only_to_node", "t"),
    ] {
        let Some(node) = e.child(tag) else { continue };
        let mut labels = String::new();
        // `<label>` names a field, `<value>` a fixed label.
        for (field, fixed) in label_entries(node) {
            match (field, fixed) {
                (Some(field), fixed) => {
                    if let Some(fixed) = fixed {
                        label_notes.push(format!(
                            "a row with no `{field}` stops the run; Hop used the label {fixed}"
                        ));
                    }
                    let name = format!("n{}", name_columns.len());
                    labels.push_str(&format!(":`{{{{{name}}}}}`"));
                    name_columns.push((name, field.to_string()));
                }
                (None, Some(fixed)) => labels.push_str(&format!(":{}", quote(fixed))),
                (None, None) => {}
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
        let kind = match type_field {
            Some(field) => {
                if let Some(fixed) = type_fixed {
                    label_notes.push(format!(
                        "a row with no `{field}` stops the run; Hop used the type {fixed}"
                    ));
                }
                let name = format!("n{}", name_columns.len());
                let placeholder = format!("`{{{{{name}}}}}`");
                name_columns.push((name, field.to_string()));
                placeholder
            }
            None => quote(kind),
        };
        lines.push(format!("{word} (f)-[r:{kind}]->(t)"));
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
    for m in label_notes {
        note(m);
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
    supported_by(&url, &lines.join("\n"))?;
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
                name_columns,
                unwind: Some("props".into()),
                batch_size,
                keep_input: true,
                ..CypherOptions::default()
            })),
            note: None,
        },
    ))
}

/// The label entries of a node of Neo4j Output: field, fixed label.
/// The Generate CSV steps whose graphs come straight from one Neo4j Output
/// that hands them to nothing else.
pub(super) fn graph_feeds(
    file: &crate::HopFile,
) -> std::collections::HashMap<String, (String, crate::xml::Element)> {
    let mut feeds = std::collections::HashMap::new();
    for load in file.steps.iter().filter(|s| s.type_id == "Neo4jLoad") {
        let sources: Vec<_> = file.enabled_hops().filter(|h| h.to == load.name).collect();
        let [hop] = sources[..] else { continue };
        let Some(source) = file.step(&hop.from) else {
            continue;
        };
        if source.type_id == "Neo4JOutput"
            && yes(&source.element, "returning_graph")
            && file
                .enabled_hops()
                .filter(|h| h.from == source.name)
                .count()
                == 1
            && txt(&source.element, "return_graph_field") == txt(&load.element, "graph_field_name")
        {
            feeds.insert(
                load.name.clone(),
                (source.name.clone(), source.element.clone()),
            );
        }
    }
    feeds
}

/// Hop's Neo4j Generate CSV, with the mapping of the Neo4j Output before it.
pub(super) fn generate_csv(s: &Step, db: &mut DbCtx) -> Result<Vec<StepDef>, String> {
    use hoppin_engine::neo4j_csv as csv;
    let e = &s.element;
    let (source, g) = db
        .graph_feeds
        .get(&s.name)
        .ok_or("the graph does not come straight from one Neo4j Output; not supported yet")?;
    let properties = |list: Vec<&Element>| -> Result<Vec<csv::Property>, String> {
        list.into_iter()
            .map(|p| {
                let column = txt(p, "value").ok_or("a property without a field")?;
                let ty = match txt(p, "type").unwrap_or("String") {
                    "String" => csv::PropertyType::String,
                    "Integer" => csv::PropertyType::Integer,
                    "Float" => csv::PropertyType::Float,
                    "Boolean" => csv::PropertyType::Boolean,
                    other => return Err(format!("a {other} property is not supported yet")),
                };
                Ok(csv::Property {
                    name: txt(p, "name").unwrap_or(column).to_string(),
                    column: column.to_string(),
                    ty,
                    primary: yes(p, "primary"),
                })
            })
            .collect()
    };
    let node = |tag: &str| -> Result<Option<csv::Node>, String> {
        let Some(n) = g.child(tag) else {
            return Ok(None);
        };
        let properties = properties(list(n, "properties", "property"))?;
        if properties.is_empty() {
            return Ok(None);
        }
        let mut labels = Vec::new();
        for (column, value) in label_entries(n) {
            // Hop's graph value reads the row's first field here, not this one.
            if column.is_some() {
                return Err("a label from a field in a graph value is not supported".into());
            }
            labels.push(csv::Label {
                column: None,
                value: value.map(str::to_string),
            });
        }
        Ok(Some(csv::Node { labels, properties }))
    };
    let (column, value) = (txt(g, "relationship"), txt(g, "relationship_value"));
    let (from, to) = (node("from")?, node("to")?);
    let relationship = if (column.is_some() || value.is_some()) && from.is_some() && to.is_some() {
        Some(csv::Relationship {
            column: column.map(str::to_string),
            value: value.map(str::to_string),
            properties: properties(list(g, "relprops", "relprop"))?,
        })
    } else {
        None
    };
    let header = match txt(e, "header_format").unwrap_or("") {
        h if h.eq_ignore_ascii_case("PLAIN") || h == "Plain column names" => csv::Header::Plain,
        _ => csv::Header::Neo4jAdmin,
    };
    let unique = match txt(e, "uniqueness_strategy").unwrap_or("") {
        u if u.eq_ignore_ascii_case("First") => csv::Unique::First,
        u if u.eq_ignore_ascii_case("Last") => csv::Unique::Last,
        _ => csv::Unique::None,
    };
    let options = csv::Neo4jCsvOptions {
        folder: txt(e, "base_folder")
            .ok_or("no base folder is set")?
            .to_string(),
        prefix: txt(e, "files_prefix").unwrap_or("").to_string(),
        source: format!("{}-{source}", db.pipeline_name),
        header,
        unique,
        only_relationships: yes(g, "only_create_relationships"),
        filename_column: txt(e, "filename_field").unwrap_or("filename").to_string(),
        file_type_column: txt(e, "file_type_field").unwrap_or("file_type").to_string(),
        from,
        to,
        relationship,
    };
    options.check()?;
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Neo4jCsv(Box::new(options)),
        note: None,
    }])
}

fn label_entries(node: &Element) -> Vec<(Option<&str>, Option<&str>)> {
    let mut entries: Vec<(Option<&Element>, Option<&Element>)> = Vec::new();
    for child in node.child("labels").into_iter().flat_map(|l| &l.children) {
        let field = child.name == "label";
        if !field && child.name != "value" {
            continue;
        }
        match entries.last_mut() {
            Some(last) if field && last.0.is_none() => last.0 = Some(child),
            Some(last) if !field && last.1.is_none() => last.1 = Some(child),
            _ if field => entries.push((Some(child), None)),
            _ => entries.push((None, Some(child))),
        }
    }
    fn text(e: Option<&Element>) -> Option<&str> {
        e.map(|e| e.text.trim()).filter(|t| !t.is_empty())
    }
    entries
        .into_iter()
        .map(|(f, v)| (text(f), text(v)))
        .collect()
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
    let falkor = match txt(e, "connection") {
        Some(c) => db.neo4j_url(c, notes)?.starts_with("${FALKORDB_"),
        None => false,
    };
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
    let mut name_columns: Vec<(String, String)> = Vec::new();
    // Columns that hold the label a `using-value` mapping picks.
    let mut chosen: Vec<(String, String)> = Vec::new();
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
            "Vector" => param_types.push((parameter.clone(), "vector".into())),
            hop => return Err(format!("{hop} properties are not supported yet")),
        }
        // FalkorDB indexes only what `vecf32` stored.
        let value = if falkor && found["type"].as_str() == Some("Vector") {
            format!("vecf32(pr.{parameter})")
        } else {
            format!("pr.{parameter}")
        };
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
                let mut picked: Vec<(String, String, String)> = Vec::new();
                for mapping in list(e, "node_mappings", "node_mapping") {
                    if txt(mapping, "node_name") != Some(target) {
                        continue;
                    }
                    match txt(mapping, "node_mapping_type").unwrap_or("all") {
                        "all" => {}
                        "first" => labels.truncate(1),
                        "using-value" => {
                            let get =
                                |k: &str| txt(mapping, k).ok_or("an incomplete label mapping");
                            picked.push((
                                get("field_name")?.to_string(),
                                get("field_value")?.to_string(),
                                get("target_label")?.to_string(),
                            ));
                        }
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
                if !explicit.is_empty()
                    && explicit
                        .iter()
                        .all(|t| matches!(*t, "add-label" | "using-value"))
                {
                    labels.clear();
                }
                if labels.is_empty() && picked.is_empty() {
                    return Err(format!("node `{target}` has no label to match on"));
                }
                let mut labels: String = labels.iter().map(|l| format!(":{l}")).collect();
                if !picked.is_empty() {
                    let name = format!("n{}", name_columns.len());
                    let column = format!("label of {target} ({name})");
                    let expr = picked.iter().rev().fold(
                        "null".to_string(),
                        |other, (field, value, label)| {
                            format!(
                                "if(to_text({}) = '{}', '{}', {other})",
                                crate::import::column(field),
                                value.replace('\'', "''"),
                                label.replace('\'', "''")
                            )
                        },
                    );
                    labels.push_str(&format!(":`{{{{{name}}}}}`"));
                    chosen.push((column.clone(), expr));
                    name_columns.push((name, column));
                }
                nodes.push(ModelNode {
                    name: target,
                    hint,
                    labels,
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
    supported_by(&url, &lines.join("\n"))?;
    let mut steps = fed_or_once(
        s,
        db,
        StepDef {
            name: s.name.clone(),
            kind: StepKind::Cypher(Box::new(CypherOptions {
                url,
                query: lines.join("\n"),
                params,
                param_types,
                name_columns,
                unwind: Some("props".into()),
                batch_size,
                keep_input: true,
                ..CypherOptions::default()
            })),
            note: None,
        },
    );
    if !chosen.is_empty() {
        let columns: Vec<String> = chosen.iter().map(|(c, _)| c.clone()).collect();
        let at = steps.len() - 1;
        steps.insert(
            at,
            StepDef {
                name: crate::import::named(&s.name, "labels"),
                kind: StepKind::Calc { columns: chosen },
                note: None,
            },
        );
        steps.push(StepDef {
            name: crate::import::named(&s.name, "drop labels"),
            kind: StepKind::Remove { columns },
            note: None,
        });
    }
    Ok(steps)
}

/// Hop's Graph Vector Search: the database's vector index procedure for each
/// row, as the database's dialect in Hop writes it.
pub(super) fn vector_search(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let connection = txt(e, "connection").ok_or("no graph connection is set")?;
    let url = db.neo4j_url(connection, notes)?;
    let relationship = txt(e, "element_type") == Some("RELATIONSHIP");
    let euclidean = txt(e, "similarity") == Some("EUCLIDEAN");
    let literal = |tag: &str, what: &str| -> Result<String, String> {
        let v = txt(e, tag).ok_or_else(|| format!("no {what} is set"))?;
        Ok(format!(
            "'{}'",
            v.replace('\\', "\\\\").replace('\'', "\\'")
        ))
    };
    let k: u32 = txt(e, "top_k")
        .and_then(|k| k.parse().ok())
        .filter(|k| *k > 0)
        .ok_or("the number to find (top_k) is not a whole number above 0")?;
    let kind = if relationship {
        "Relationships"
    } else {
        "Nodes"
    };
    let element = if relationship { "relationship" } else { "node" };
    let (call, variable, score) = if url.starts_with("${MEMGRAPH_") {
        let (procedure, variable) = if relationship {
            ("search_edges", "edge")
        } else {
            ("search", "node")
        };
        let index = literal("index_name", "index name")?;
        (
            format!(
                "CALL vector_search.{procedure}({index}, {k}, $vector) YIELD {variable}, distance"
            ),
            variable,
            if euclidean {
                "1.0 / (1.0 + distance)"
            } else {
                "1.0 - distance"
            },
        )
    } else if url.starts_with("${FALKORDB_") {
        let label = literal("label", "label")?;
        let property = literal("vector_property", "vector property")?;
        (
            format!(
                "CALL db.idx.vector.query{kind}({label}, {property}, {k}, vecf32($vector)) YIELD {element}, score"
            ),
            element,
            if euclidean {
                "1.0 / (1.0 + score * score)"
            } else {
                "1.0 - score"
            },
        )
    } else if url.starts_with("${NEO4J_") {
        let index = literal("index_name", "index name")?;
        (
            format!(
                "CALL db.index.vector.query{kind}({index}, {k}, $vector) YIELD {element}, score"
            ),
            element,
            if euclidean { "score" } else { "2 * score - 1" },
        )
    } else {
        return Err("vector search is supported for Neo4j, Memgraph and FalkorDB".into());
    };
    let mut returns = Vec::new();
    let mut columns = Vec::new();
    if let Some(name) = txt(e, "score_field") {
        returns.push((name.to_string(), "number".to_string()));
        columns.push(format!("similarity AS {}", quote(name)));
    }
    for p in e
        .child("return_properties")
        .map(|p| p.children_named("return_property").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let property = txt(p, "property").ok_or("a returned property without a name")?;
        let name = txt(p, "field_name").unwrap_or(property);
        let ty = match txt(p, "type").unwrap_or("String") {
            "String" => "string",
            "Integer" => "integer",
            "Number" => "number",
            "Boolean" => "boolean",
            other => {
                return Err(format!(
                    "a returned `{other}` property is not supported yet"
                ));
            }
        };
        returns.push((name.to_string(), ty.to_string()));
        columns.push(format!("{variable}.{} AS {}", quote(property), quote(name)));
    }
    if returns.is_empty() {
        return Err("nothing is returned: set a score field or a property".into());
    }
    // The least score applies to what was found: fewer than `top_k` can stay.
    let least = match txt(e, "min_score") {
        Some(v) => {
            let v: f64 = v
                .parse()
                .map_err(|_| format!("the minimum score `{v}` is not a number"))?;
            format!(" WHERE similarity >= {v:?}")
        }
        None => String::new(),
    };
    let query = format!(
        "{call} WITH {variable}, {score} AS similarity{least} RETURN {} ORDER BY similarity DESC",
        columns.join(", ")
    );
    let field = txt(e, "embedding_field").ok_or("no embedding field is set")?;
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Cypher(Box::new(CypherOptions {
            url,
            query,
            params: vec![("vector".into(), field.to_string())],
            param_types: vec![("vector".into(), "vector".into())],
            returns,
            keep_unmatched: !yes(e, "eat_row_on_no_match"),
            batch_size: 1,
            ..CypherOptions::default()
        })),
        note: None,
    }])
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
fn schema_statement(u: &Element, constraint: bool, db: &str) -> Result<String, String> {
    let name = txt(u, "index_name").unwrap_or("");
    let kind = if constraint { "constraint" } else { "index" };
    let create = match txt(u, "update_type").unwrap_or("CREATE") {
        "CREATE" => true,
        "DROP" => false,
        other => return Err(format!("{other} of a {kind} is not supported yet")),
    };
    let vector =
        !constraint && txt(u, "index_type").is_some_and(|t| t.eq_ignore_ascii_case("VECTOR"));
    // Memgraph and FalkorDB name an index by its label and properties.
    if !create && db == "NEO4J" {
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
    if db != "NEO4J" {
        return other_schema(
            u,
            constraint,
            db,
            create,
            name,
            object,
            variable == "r",
            &properties,
        );
    }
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

/// Indexes and constraints in the words of Memgraph and FalkorDB.
#[allow(clippy::too_many_arguments)]
fn other_schema(
    u: &Element,
    constraint: bool,
    db: &str,
    create: bool,
    name: &str,
    object: &str,
    relationship: bool,
    properties: &[String],
) -> Result<String, String> {
    let kind = if constraint { "constraint" } else { "index" };
    let label = quote(object);
    let list = properties.join(", ");
    let names: Vec<&str> = properties
        .iter()
        .filter_map(|p| p.split_once('.').map(|(_, name)| name))
        .collect();
    let verb = if create { "CREATE" } else { "DROP" };
    let pattern = if relationship {
        format!("()-[r:{label}]-()")
    } else {
        format!("(n:{label})")
    };
    let vector =
        !constraint && txt(u, "index_type").is_some_and(|t| t.eq_ignore_ascii_case("VECTOR"));
    if vector {
        if names.len() != 1 {
            return Err("a vector index needs one property".into());
        }
        let dimensions = || txt(u, "vector_dimensions").ok_or("a vector index without dimensions");
        let similarity = txt(u, "vector_similarity")
            .unwrap_or("COSINE")
            .to_ascii_lowercase();
        return match db {
            "MEMGRAPH" if !create => {
                if name.is_empty() {
                    return Err("dropping a vector index needs its name".into());
                }
                Ok(format!("DROP VECTOR INDEX {}", quote(name)))
            }
            "MEMGRAPH" => {
                if name.is_empty() {
                    return Err("a vector index needs a name".into());
                }
                let edge = if relationship { " EDGE" } else { "" };
                let metric = if similarity == "euclidean" {
                    "l2sq"
                } else {
                    "cos"
                };
                Ok(format!(
                    "CREATE VECTOR{edge} INDEX {} ON :{label}({}) WITH CONFIG {{\"dimension\": {}, \"capacity\": 100000, \"metric\": \"{metric}\"}}",
                    quote(name),
                    names[0],
                    dimensions()?
                ))
            }
            "FALKORDB" if !create => Ok(format!("DROP VECTOR INDEX FOR {pattern} ON ({list})")),
            "FALKORDB" => Ok(format!(
                "CREATE VECTOR INDEX FOR {pattern} ON ({list}) OPTIONS {{dimension: {}, similarityFunction: '{similarity}'}}",
                dimensions()?
            )),
            _ => Err(format!("this {kind} cannot be written for this database")),
        };
    }
    let names = names.join(", ");
    match (
        db,
        constraint,
        txt(u, "constraint_type").unwrap_or("UNIQUE"),
    ) {
        ("MEMGRAPH", false, _) if relationship => {
            Ok(format!("{verb} EDGE INDEX ON :{label}({names})"))
        }
        ("MEMGRAPH", false, _) => Ok(format!("{verb} INDEX ON :{label}({names})")),
        ("MEMGRAPH", true, "UNIQUE") if !relationship => Ok(format!(
            "{verb} CONSTRAINT ON {pattern} ASSERT {list} IS UNIQUE"
        )),
        ("MEMGRAPH", true, "NOT_NULL") if !relationship && properties.len() == 1 => Ok(format!(
            "{verb} CONSTRAINT ON {pattern} ASSERT EXISTS ({list})"
        )),
        ("FALKORDB", false, _) => Ok(format!("{verb} INDEX FOR {pattern} ON ({list})")),
        _ => Err(format!("this {kind} cannot be written for this database")),
    }
}

/// The script of the index (`constraint = false`) or constraint action.
pub(crate) fn schema_script(e: &Element, constraint: bool, url: &str) -> Result<String, String> {
    let kind = url
        .trim_start_matches("${")
        .split('_')
        .next()
        .unwrap_or_default();
    let updates = e
        .child("updates")
        .map(|u| u.children_named("update").collect::<Vec<_>>())
        .unwrap_or_default();
    if updates.is_empty() {
        return Err("no index or constraint is listed".into());
    }
    let statements = updates
        .into_iter()
        .map(|u| schema_statement(u, constraint, kind))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(statements.join("\n;\n"))
}

#[cfg(test)]
#[path = "../../tests/unit/import_graph_tests.rs"]
mod tests;
