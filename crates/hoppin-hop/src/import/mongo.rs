//! Hop's MongoDB Input, Output and Delete.

use hoppin_engine::definition::{StepDef, StepKind};
use hoppin_engine::mongo::{
    COMPARATORS, MongoCondition, MongoDeleteOptions, MongoField, MongoInputOptions,
    MongoOutputOptions, MongoTarget, When,
};

use super::context::DbCtx;
use super::finish::hop_type;
use crate::model::Step;
use crate::xml::Element;

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).map(str::trim).filter(|t| !t.is_empty())
}

fn yes(e: &Element, name: &str) -> bool {
    matches!(txt(e, name), Some("Y" | "y" | "true"))
}

fn list<'a>(e: &'a Element, outer: &'a str, inner: &'a str) -> Vec<&'a Element> {
    e.child(outer)
        .map(|c| c.children_named(inner).collect())
        .unwrap_or_default()
}

/// The server, login and database of the transform's connection. A
/// connection named by a variable or missing from the project becomes the
/// `MONGODB_URL` and `MONGODB_DATABASE` parameters.
fn target(
    e: &Element,
    collection_tag: &str,
    db: &DbCtx,
    note: &mut impl FnMut(String),
) -> Result<MongoTarget, String> {
    let name = txt(e, "connection").ok_or("no MongoDB connection is set")?;
    let collection = txt(e, collection_tag)
        .ok_or("no collection is set")?
        .to_string();
    let found = std::fs::read_dir(db.project.metadata_folder.join("mongodb-connection"))
        .into_iter()
        .flatten()
        .filter_map(|f| f.ok().map(|f| f.path()))
        .filter_map(|p| crate::project::read_json(&p).ok())
        .find(|j| j["name"].as_str() == Some(name));
    let Some(json) = found else {
        note(format!(
            "MongoDB connection `{name}` was not found in the project metadata; set MONGODB_URL and MONGODB_DATABASE"
        ));
        return Ok(MongoTarget {
            url: "${MONGODB_URL}".into(),
            database: "${MONGODB_DATABASE}".into(),
            collection,
            ..MongoTarget::default()
        });
    };
    let get = |k: &str| json[k].as_str().unwrap_or("").trim().to_string();
    let host = get("hostname");
    if host.is_empty() {
        return Err(format!(
            "MongoDB connection `{name}` has no host name (a connection string is not read)"
        ));
    }
    if !get("connectionString").is_empty() {
        note(format!(
            "MongoDB connection `{name}`: the connection string is not used, only the host name and port"
        ));
    }
    if !matches!(
        get("authenticationMechanism").as_str(),
        "" | "SCRAM_SHA_1" | "SCRAM_SHA_256" | "PLAIN"
    ) {
        return Err(format!(
            "MongoDB connection `{name}` uses {}; only a password login is supported",
            get("authenticationMechanism")
        ));
    }
    if !matches!(
        get("readPreference").to_ascii_lowercase().as_str(),
        "" | "primary"
    ) {
        note(format!(
            "MongoDB connection `{name}`: the read preference is not carried over"
        ));
    }
    let srv = get("connectionType").eq_ignore_ascii_case("SRV");
    let port = get("port");
    let mut url = if srv {
        format!("mongodb+srv://{host}")
    } else if port.is_empty() || host.contains(',') {
        format!("mongodb://{host}")
    } else {
        format!("mongodb://{host}:{port}")
    };
    if json["usingSslSocketFactory"].as_bool() == Some(true) {
        url.push_str("/?tls=true");
    }
    let user = get("authenticationUser");
    let password = get("authenticationPassword");
    let password = if user.is_empty() {
        String::new()
    } else if password.starts_with("${") && password.ends_with('}') {
        password
    } else {
        note(format!(
            "MongoDB connection `{name}`: the password is not written to the file; set MONGODB_PASSWORD"
        ));
        "${MONGODB_PASSWORD}".into()
    };
    Ok(MongoTarget {
        url,
        user,
        password,
        auth_database: get("authenticationDatabaseName"),
        database: get("dbName"),
        collection,
    })
}

/// A filter written in the transform; Hop's `?{field}` is filled per row.
fn static_json(e: &Element, tag: &str) -> Result<String, String> {
    let text = e.raw_text_of(tag).map(str::trim).unwrap_or("");
    if text.contains("?{") {
        return Err("fills the query from fields of each row; not supported yet".into());
    }
    Ok(text.to_string())
}

pub(super) fn input(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if yes(e, "execute_for_each_row") {
        return Err("runs the query for each row; not supported yet".into());
    }
    let target = target(e, "collection", db, &mut note)?;
    let (mut columns, mut casts, mut document) = (Vec::new(), Vec::new(), String::new());
    if yes(e, "output_json") {
        document = txt(e, "json_field_name").unwrap_or("json").to_string();
    } else {
        for f in list(e, "mongo_fields", "mongo_field") {
            let name = txt(f, "field_name").ok_or("a field without a name")?;
            let path = txt(f, "field_path").ok_or("a field without a path")?;
            if path.contains("[*]") {
                return Err(format!(
                    "field {name} gives a row per array element; not supported yet"
                ));
            }
            match txt(f, "field_type").unwrap_or("String") {
                "String" | "JSON" => {}
                kind => {
                    let ty = hop_type(kind, None, None)
                        .ok_or_else(|| format!("field {name} is a {kind}; not supported yet"))?;
                    casts.push((
                        name.to_string(),
                        hoppin_engine::definition::parse_type(&ty)?,
                    ));
                }
            }
            columns.push((name.to_string(), path.to_string()));
        }
        if columns.is_empty() {
            return Err("no field is listed".into());
        }
    }
    let mut steps = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::MongoInput(Box::new(MongoInputOptions {
            target,
            query: static_json(e, "json_query")?,
            pipeline: yes(e, "query_is_pipeline"),
            projection: static_json(e, "fields_name")?,
            columns,
            document,
        })),
        note: None,
    }];
    if !casts.is_empty() {
        steps.push(StepDef {
            name: format!("{} (types)", s.name),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(steps)
}

pub(super) fn output(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if !db.fed.contains(&s.name) {
        return Err("has no rows to write".into());
    }
    let target = target(e, "mongo_collection", db, &mut note)?;
    let update = yes(e, "update");
    let modifier = update && yes(e, "modifier_update");
    let mut fields = Vec::new();
    for f in list(e, "mongo_fields", "mongo_field") {
        let column = txt(f, "incoming_field_name").ok_or("a field without a column")?;
        let mut path = txt(f, "mongo_doc_path").unwrap_or("").to_string();
        if yes(f, "use_incoming_field_name_as_mongo_field_name") {
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(column);
        }
        let matching = update && yes(f, "update_match_field");
        let operator = match txt(f, "modifier_update_operation") {
            Some(op) if modifier && !matching && op != "N/A" => op.to_string(),
            _ => String::new(),
        };
        // With operators, Hop changes only the fields that have one.
        if modifier && !matching && operator.is_empty() {
            continue;
        }
        if !operator.is_empty() && path.contains('[') {
            return Err(format!(
                "`{path}`: changing array elements is not supported yet"
            ));
        }
        let when = match txt(f, "modifier_policy") {
            Some("Insert") if modifier => When::Insert,
            Some("Update") if modifier => When::Update,
            _ => When::Always,
        };
        let declared = db.typed_fields.get(column).map(String::as_str);
        if declared == Some("UUID") {
            note(format!(
                "{column}: a UUID is stored as text, not as a binary UUID"
            ));
        }
        fields.push(MongoField {
            column: column.to_string(),
            path,
            matching,
            operator,
            when,
            // Hop's JSON values go in as documents.
            json: yes(f, "json_field") || declared == Some("JSON"),
            null: yes(f, "allow_null"),
        });
    }
    if fields.is_empty() {
        return Err("no field is listed".into());
    }
    if e.child("mongo_indexes")
        .is_some_and(|i| i.children_named("mongo_index").next().is_some())
    {
        note("indexes are not created; create them once".into());
    }
    let batch_size = txt(e, "batch_insert_size")
        .map(|n| {
            n.parse::<usize>()
                .map_err(|_| format!("batch size `{n}` is not a number"))
        })
        .transpose()?
        .unwrap_or(100)
        .max(1);
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::MongoOutput(Box::new(MongoOutputOptions {
            target,
            truncate: yes(e, "truncate"),
            update,
            upsert: update && yes(e, "upsert"),
            multi: update && yes(e, "multi"),
            batch_size,
            fields,
        })),
        note: None,
    }])
}

pub(super) fn delete(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |m: String| notes.push(format!("{}: {m}", s.name));
    if !db.fed.contains(&s.name) {
        return Err("has no rows to delete by".into());
    }
    let target = target(e, "collection", db, &mut note)?;
    let (mut conditions, mut query) = (Vec::new(), String::new());
    if yes(e, "use_json_query") {
        query = static_json(e, "json_query")?;
        if query.is_empty() {
            return Err("no query is set".into());
        }
    } else {
        for f in list(e, "fields", "field") {
            let operator = txt(f, "comparator").unwrap_or("=").to_ascii_lowercase();
            if !COMPARATORS.contains(&operator.as_str()) {
                return Err(format!("the `{operator}` comparison is not supported"));
            }
            let json = txt(f, "incoming_field_1")
                .and_then(|c| db.typed_fields.get(c))
                .is_some_and(|t| t == "JSON");
            conditions.push(MongoCondition {
                json,
                path: txt(f, "doc_path")
                    .ok_or("a condition without a path")?
                    .to_string(),
                operator,
                column: txt(f, "incoming_field_1").unwrap_or("").to_string(),
                column2: txt(f, "incoming_field_2").unwrap_or("").to_string(),
            });
        }
        if conditions.is_empty() {
            return Err("no condition is listed".into());
        }
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::MongoDelete(Box::new(MongoDeleteOptions {
            target,
            conditions,
            query,
        })),
        note: None,
    }])
}
