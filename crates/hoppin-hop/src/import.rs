//! `hoppin hop import`: converts a Hop pipeline (`.hpl`) to a Hoppin
//! pipeline definition ([`PipelineDef`]).
//!
//! Phase 1 covers pipelines that are one chain from one input to one
//! output, built from the transforms with a Hoppin equivalent. Settings
//! that Hoppin does not carry over are listed as notes, never dropped
//! silently.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use hoppin_engine::definition::{PipelineDef, StepDef, StepKind, parse_type};

use crate::model::{HopFile, Kind, Step};
use crate::project::Project;
use crate::xml::Element;

/// The result of an import.
#[derive(Debug, Clone)]
pub struct Imported {
    pub definition: PipelineDef,
    /// Settings that were not carried over or that behave differently.
    pub notes: Vec<String>,
}

/// Imports `path`. `env_files`: Hop environment files whose variables
/// become parameters (like the project's own variables).
pub fn import(path: &Path, env_files: &[std::path::PathBuf]) -> Result<Imported, String> {
    let file = HopFile::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if file.kind != Kind::Pipeline {
        return Err(format!(
            "{} is a workflow; workflows come with the workflow engine (roadmap Phase 4). Import its pipelines one by one",
            path.display()
        ));
    }
    let mut project = Project::find(path);
    let mut env_vars = Vec::new();
    for f in env_files {
        env_vars.extend(environment_values(f)?);
        project.add_environment_file(f)?;
    }
    let folder = std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    convert(&file, &project, &folder, &env_vars)
}

fn environment_values(path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{}: not valid JSON: {e}", path.display()))?;
    Ok(json
        .get("variables")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| {
                    Some((
                        v.get("name")?.as_str()?.to_string(),
                        v.get("value")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Converts a parsed pipeline. `folder`: the `.hpl` file's folder (for the
/// current-folder variables).
pub fn convert(
    file: &HopFile,
    project: &Project,
    folder: &Path,
    env_values: &[(String, String)],
) -> Result<Imported, String> {
    let order = chain(file)?;
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    let mut steps = Vec::new();
    let config = project_values(project);
    let mut db = DbCtx {
        project,
        urls: Vec::new(),
    };
    for s in order {
        match step(s, &mut notes, &mut db) {
            Ok(mut v) => steps.append(&mut v),
            Err(e) => problems.push(format!("{} ({}): {e}", s.name, s.type_id)),
        }
    }
    if !problems.is_empty() {
        return Err(format!(
            "cannot import yet:\n  {}\nRun `hoppin hop analyze` on the file for what each part needs.",
            problems.join("\n  ")
        ));
    }

    // Parameters: the pipeline's own, then project and environment
    // variables that the steps use, then PROJECT_HOME.
    let mut parameters: Vec<(String, String)> = file
        .parameters
        .iter()
        .map(|p| (p.name.clone(), p.default.clone().unwrap_or_default()))
        .collect();
    let mut used: HashSet<String> = file
        .steps
        .iter()
        .flat_map(|s| s.variables.iter().cloned())
        .collect();
    for (k, v) in &db.urls {
        if !parameters.iter().any(|(p, _)| p == k) {
            parameters.push((k.clone(), v.clone()));
        }
        let mut vars = std::collections::BTreeSet::new();
        crate::model::variables_in(v, &mut vars);
        used.extend(vars);
    }
    // Values that use other values (DB_FILE = "${PROJECT_HOME}/sales.db").
    loop {
        let before = used.len();
        for (k, v) in config.iter().chain(env_values) {
            if used.contains(k) {
                let mut vars = std::collections::BTreeSet::new();
                crate::model::variables_in(v, &mut vars);
                used.extend(vars);
            }
        }
        if used.len() == before {
            break;
        }
    }
    let mut secrets = Vec::new();
    for (k, v) in config.iter().chain(env_values) {
        if used.contains(k) && !parameters.iter().any(|(p, _)| p == k) {
            if is_secret(k) {
                // Never copied into the file: it is read from the
                // environment when the pipeline runs.
                if !secrets.contains(k) {
                    secrets.push(k.clone());
                }
                continue;
            }
            parameters.push((k.clone(), v.clone()));
        }
    }
    for k in secrets {
        notes.push(format!(
            "{k} is not written to the file; set the environment variable {k} before `hoppin run`"
        ));
    }
    if used.contains("PROJECT_HOME") {
        parameters.push((
            "PROJECT_HOME".into(),
            project.root.to_string_lossy().into_owned(),
        ));
        notes.push(format!(
            "PROJECT_HOME is set to {}; change it under [parameters] if the files move",
            project.root.display()
        ));
    }
    // Hop's current-folder variables: the definition is written next to the
    // .hpl file, and relative paths are relative to it.
    let here = |s: &str| {
        let mut s = s.to_string();
        for v in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Pipeline.Filename.Directory}",
        ] {
            s = s.replace(&format!("{v}/"), "").replace(v, ".");
        }
        s
    };
    for st in &mut steps {
        replace_text(&mut st.kind, &here);
    }
    let _ = folder;

    Ok(Imported {
        definition: PipelineDef {
            name: file.name.clone(),
            description: None,
            parameters,
            steps,
            hops: Vec::new(),
        },
        notes,
    })
}

fn project_values(project: &Project) -> Vec<(String, String)> {
    let path = project.root.join("project-config.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    json.pointer("/config/variables")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| {
                    Some((
                        v.get("name")?.as_str()?.to_string(),
                        v.get("value")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn is_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["PASS", "PWD", "SECRET", "TOKEN", "KEY", "CREDENTIAL"]
        .iter()
        .any(|w| n.contains(w))
}

/// Database connections met while converting, as `${NAME_URL}` parameters.
struct DbCtx<'a> {
    project: &'a Project,
    /// (parameter, default URL) in the order met.
    urls: Vec<(String, String)>,
}

impl DbCtx<'_> {
    /// The `${..._URL}` parameter for Hop connection `name`; its default is
    /// built from `metadata/rdbms/<name>.json`, without a password unless the
    /// password is itself a variable.
    fn url(&mut self, name: &str, notes: &mut Vec<String>) -> Result<String, String> {
        let param: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim_matches('_')
            .to_string();
        let param = if param.is_empty() {
            "DB_URL".to_string()
        } else {
            format!("{param}_URL")
        };
        if self.urls.iter().any(|(p, _)| *p == param) {
            return Ok(format!("${{{param}}}"));
        }
        let conn = self.project.connections.iter().find(|c| c.name == name);
        let Some(conn) = conn else {
            notes.push(format!(
                "connection `{name}` was not found under metadata/rdbms; set {param} (for example postgres://user:password@host:5432/db)"
            ));
            self.urls.push((param.clone(), String::new()));
            return Ok(format!("${{{param}}}"));
        };
        let json: serde_json::Value = std::fs::read_to_string(&conn.file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let settings = json
            .get("rdbms")
            .and_then(|r| r.as_object())
            .and_then(|o| o.values().next())
            .cloned()
            .unwrap_or_default();
        let get = |k: &str| {
            settings
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let scheme = match conn.database.as_str() {
            "POSTGRESQL" | "REDSHIFT" | "GREENPLUM" => "postgres",
            "MYSQL" => "mysql",
            "MARIADB" => "mariadb",
            "SQLITE" => "sqlite",
            other => {
                return Err(format!(
                    "connection `{name}` is {other}; Hoppin connects to PostgreSQL, MySQL, MariaDB and SQLite now (more databases: roadmap Phase 5)"
                ));
            }
        };
        if !get("manualUrl").is_empty() {
            notes.push(format!(
                "connection `{name}` uses a manual JDBC URL; check the default of {param}"
            ));
        }
        let db = get("databaseName");
        let url = if scheme == "sqlite" {
            format!("sqlite://{db}")
        } else {
            let user = get("username");
            let password = get("password");
            let password = if password.starts_with("${") && password.ends_with('}') {
                format!(":{password}")
            } else {
                if !password.is_empty() {
                    notes.push(format!(
                        "connection `{name}`: the password is not written to the file; set {param} with the password, for example {scheme}://{user}:PASSWORD@host/{db}"
                    ));
                }
                String::new()
            };
            let port = get("port");
            let port = if port.is_empty() {
                String::new()
            } else {
                format!(":{port}")
            };
            let at = if user.is_empty() {
                String::new()
            } else {
                format!("{user}{password}@")
            };
            format!("{scheme}://{at}{}{port}/{db}", get("hostname"))
        };
        self.urls.push((param.clone(), url));
        Ok(format!("${{{param}}}"))
    }
}

fn replace_text(k: &mut StepKind, f: &dyn Fn(&str) -> String) {
    match k {
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file } => *file = f(file),
        _ => {}
    }
}

/// Transforms in the order rows flow (enabled hops), one chain only.
fn chain(file: &HopFile) -> Result<Vec<&Step>, String> {
    let mut next: HashMap<&str, &str> = HashMap::new();
    let mut has_input = HashSet::new();
    for h in file.enabled_hops() {
        if next.insert(h.from.as_str(), h.to.as_str()).is_some() {
            return Err(format!(
                "`{}` sends rows to more than one transform; branches need the graph engine (roadmap Phase 2)",
                h.from
            ));
        }
        if !has_input.insert(h.to.as_str()) {
            return Err(format!(
                "`{}` gets rows from more than one transform; merges need the graph engine (roadmap Phase 2)",
                h.to
            ));
        }
    }
    if let Some((from, to)) = file.error_routes.first() {
        return Err(format!(
            "error rows from `{from}` go to `{to}`; error routes need the graph engine (roadmap Phase 2)"
        ));
    }
    let starts: Vec<&Step> = file
        .steps
        .iter()
        .filter(|s| !has_input.contains(s.name.as_str()))
        .collect();
    if starts.len() != 1 {
        return Err(format!(
            "the pipeline must be one chain from one input; it starts at: {}",
            starts
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let mut order = vec![starts[0]];
    while let Some(n) = next.get(order[order.len() - 1].name.as_str()) {
        if order.len() > file.steps.len() {
            return Err("the hops form a loop".into());
        }
        order.push(
            file.step(n)
                .ok_or_else(|| format!("a hop goes to `{n}`, which does not exist"))?,
        );
    }
    if order.len() != file.steps.len() {
        return Err("some transforms are not connected to the chain".into());
    }
    Ok(order)
}

fn yes(e: &Element, name: &str) -> Option<bool> {
    e.text_of(name).map(|v| matches!(v, "Y" | "y" | "true"))
}

fn named(name: &str, suffix: &str) -> String {
    if suffix.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({suffix})")
    }
}

fn file_name(e: &Element) -> Option<String> {
    let f = e.child("file")?;
    let name = f.text_of("name")?.to_string();
    Some(
        match f.text_of("extention").or_else(|| f.text_of("extension")) {
            Some(ext) => format!("{name}.{ext}"),
            None => name,
        },
    )
}

/// Hop's type names → Hoppin types.
fn hop_type(t: &str, length: Option<&str>, precision: Option<&str>) -> Option<String> {
    Some(match t {
        "String" => "string".into(),
        "Integer" => "integer".into(),
        "Number" => "float".into(),
        "BigNumber" => match (
            length
                .and_then(|l| l.parse::<i32>().ok())
                .filter(|l| *l > 0),
            precision
                .and_then(|p| p.parse::<i32>().ok())
                .filter(|p| *p >= 0),
        ) {
            (Some(l), Some(p)) if l <= 38 && p <= l => format!("decimal({l},{p})"),
            _ => "decimal".into(),
        },
        "Boolean" => "boolean".into(),
        "Date" => "date".into(),
        "Timestamp" => "timestamp".into(),
        _ => return None,
    })
}

fn step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    match s.type_id.as_str() {
        "CSVInput" | "CsvInput" => {
            let file = e.text_of("filename").ok_or("no file name")?.to_string();
            if e.text_of("filename_field").is_some() {
                return Err("reads file names from a field; not supported yet".into());
            }
            if e.child("fields").is_some_and(|f| {
                f.children_named("field")
                    .any(|x| x.text_of("type").is_some_and(|t| t != "String"))
            }) {
                note("field types are not applied: Hoppin reads text; add a cast step where types matter".into());
            }
            one(StepKind::CsvInput {
                file,
                encoding: e.text_of("encoding").map(str::to_string),
                delimiter: e.text_of("separator").map(str::to_string),
                header: yes(e, "header"),
            })
        }
        "TextFileInput" | "TextFileInput2" => {
            let f = e.child("file").ok_or("no file")?;
            let names: Vec<&str> = f
                .children_named("name")
                .map(|n| n.text.trim())
                .filter(|n| !n.is_empty())
                .collect();
            if names.len() != 1 || f.text_of("filemask").is_some() {
                return Err(
                    "reads several files or a file mask; one file per pipeline for now".into(),
                );
            }
            let ty = e.text_of("file_type").unwrap_or("CSV");
            if ty != "CSV" {
                return Err(format!("file type {ty} (fixed width) is not supported yet"));
            }
            one(StepKind::CsvInput {
                file: names[0].to_string(),
                encoding: e.text_of("encoding").map(str::to_string),
                delimiter: e.text_of("separator").map(str::to_string),
                header: yes(e, "header"),
            })
        }
        "ExcelInput" => {
            let f = e.child("file").ok_or("no file")?;
            let names: Vec<&str> = f
                .children_named("name")
                .map(|n| n.text.trim())
                .filter(|n| !n.is_empty())
                .collect();
            if names.len() != 1 || f.text_of("filemask").is_some() {
                return Err(
                    "reads several files or a file mask; one file per pipeline for now".into(),
                );
            }
            let sheets: Vec<&Element> = e
                .child("sheets")
                .map(|s| s.children_named("sheet").collect())
                .unwrap_or_default();
            if sheets.len() > 1 {
                return Err("reads several sheets; one sheet per pipeline for now".into());
            }
            let sheet = sheets
                .first()
                .and_then(|s| s.text_of("name"))
                .map(str::to_string);
            let start: u32 = sheets
                .first()
                .and_then(|s| s.text_of("startrow"))
                .and_then(|r| r.parse().ok())
                .unwrap_or(0);
            let header = yes(e, "header").unwrap_or(true);
            if sheets
                .first()
                .and_then(|s| s.text_of("startcol"))
                .is_some_and(|c| c != "0")
            {
                note("start column is not applied: Hoppin reads from the first column".into());
            }
            one(StepKind::ExcelInput {
                file: names[0].to_string(),
                sheet,
                header_row: Some(if header { start + 1 } else { 0 }),
            })
        }
        "TextFileOutput" => {
            let file = file_name(e).ok_or("no file name")?;
            let f = e.child("file").expect("file_name found it");
            for (flag, what) in [
                ("append", "appending"),
                ("split", "splitting"),
                ("add_date", "a date in the file name"),
                ("add_time", "a time in the file name"),
                ("haspartno", "part numbers"),
            ] {
                if yes(f, flag) == Some(true) {
                    return Err(format!("{what} is not supported yet"));
                }
            }
            if yes(e, "header") == Some(false) {
                note("Hoppin always writes a header row".into());
            }
            if yes(e, "enclosure_forced") == Some(true) {
                note("quotes are only written where needed".into());
            }
            let mut out = Vec::new();
            let fields: Vec<String> = e
                .child("fields")
                .map(|f| {
                    f.children_named("field")
                        .filter_map(|x| x.text_of("name").map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if !fields.is_empty() {
                note("number and date formats of the output fields are not applied (values are written as read or cast)".into());
                out.push(StepDef {
                    name: named(&s.name, "columns"),
                    kind: StepKind::Select { columns: fields },
                    note: None,
                });
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::CsvOutput {
                    file,
                    encoding: e.text_of("encoding").map(str::to_string),
                    delimiter: e.text_of("separator").map(str::to_string),
                },
                note: None,
            });
            Ok(out)
        }
        "TypeExitExcelWriterTransform" => {
            let file = file_name(e).ok_or("no file name")?;
            if !file.to_ascii_lowercase().ends_with(".xlsx") {
                return Err(format!("{file}: Hoppin writes .xlsx files only"));
            }
            note("templates, sheet names, cell positions and styles are not applied (Hoppin writes a new workbook)".into());
            one(StepKind::ExcelOutput { file })
        }
        "SelectValues" => select_values(s, notes),
        "FilterRows" => {
            let t = e.text_of("send_true_to");
            let f = e.text_of("send_false_to");
            if f.is_some() {
                return Err("sends false rows to another transform; branches need the graph engine (roadmap Phase 2)".into());
            }
            let _ = t;
            let c = e
                .child("compare")
                .and_then(|c| c.child("condition"))
                .ok_or("no condition")?;
            let condition = condition(c)?;
            one(StepKind::Filter { condition })
        }
        "Constant" => {
            let mut columns = Vec::new();
            let mut casts = Vec::new();
            for f in e
                .child("fields")
                .map(|f| f.children_named("field").collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let name = f
                    .text_of("name")
                    .ok_or("a field without a name")?
                    .to_string();
                let value = f.text_of("nullif").unwrap_or("").to_string();
                if let Some(t) = f.text_of("type").filter(|t| *t != "String") {
                    let ty = hop_type(t, f.text_of("length"), f.text_of("precision"))
                        .ok_or_else(|| format!("type {t} is not supported"))?;
                    casts.push((name.clone(), parse_type(&ty)?));
                }
                columns.push((name, value));
            }
            let mut out = vec![StepDef {
                name: s.name.clone(),
                kind: StepKind::Constant { columns },
                note: None,
            }];
            if !casts.is_empty() {
                out.push(StepDef {
                    name: named(&s.name, "types"),
                    kind: StepKind::Cast { columns: casts },
                    note: None,
                });
            }
            Ok(out)
        }
        "Dummy" => one(StepKind::Pass),
        "TableInput" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            if yes(e, "execute_each_row") == Some(true)
                || e.text_of("lookup").is_some_and(|l| !l.is_empty())
            {
                return Err("queries with `?` values from another transform need the graph engine (roadmap Phase 2)".into());
            }
            let sql = e.text_of("sql").unwrap_or("").trim().to_string();
            if sql.is_empty() {
                return Err("the SQL is empty".into());
            }
            if let Some(l) = e.text_of("limit").filter(|l| !matches!(*l, "" | "0")) {
                note(format!(
                    "the row limit ({l}) is not carried over; add LIMIT to the query"
                ));
            }
            if yes(e, "variables_active") == Some(false) && sql.contains("${") {
                note("Hop did not replace variables in this query, Hoppin does".into());
            }
            let url = db.url(conn, notes)?;
            one(StepKind::DbInput {
                url,
                query: Some(sql),
                table: None,
            })
        }
        "TableOutput" => {
            let conn = s
                .connection
                .as_deref()
                .ok_or("no database connection is set")?;
            if yes(e, "tablename_in_field") == Some(true) {
                return Err(
                    "the table name comes from a field; write one table per pipeline".into(),
                );
            }
            if yes(e, "partitioning_enabled") == Some(true) {
                return Err("partitioning over several tables is not supported".into());
            }
            let table = e.text_of("table").unwrap_or("").trim();
            if table.is_empty() {
                return Err("no target table is set".into());
            }
            let table = match e.text_of("schema").map(str::trim).filter(|x| !x.is_empty()) {
                Some(schema) => format!("{schema}.{table}"),
                None => table.to_string(),
            };
            if yes(e, "ignore_errors") == Some(true) {
                note("Hop ignored insert errors; Hoppin loads all rows or none".into());
            }
            if yes(e, "return_keys") == Some(true) {
                note("returning generated keys is not carried over".into());
            }
            let mut out = Vec::new();
            if yes(e, "specify_fields") == Some(true) {
                let mut keep = Vec::new();
                let mut rename = Vec::new();
                for f in e
                    .child("fields")
                    .map(|f| f.children_named("field"))
                    .into_iter()
                    .flatten()
                {
                    let column = f.text_of("column_name").unwrap_or("").to_string();
                    let stream = f.text_of("stream_name").unwrap_or(&column).to_string();
                    if column.is_empty() {
                        continue;
                    }
                    if stream != column {
                        rename.push((stream.clone(), column));
                    }
                    keep.push(stream);
                }
                if !keep.is_empty() {
                    out.push(StepDef {
                        name: named(&s.name, "fields"),
                        kind: StepKind::Select { columns: keep },
                        note: None,
                    });
                }
                if !rename.is_empty() {
                    out.push(StepDef {
                        name: named(&s.name, "column names"),
                        kind: StepKind::Rename { columns: rename },
                        note: None,
                    });
                }
            }
            out.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::DbOutput {
                    url: db.url(conn, notes)?,
                    table,
                    truncate: yes(e, "truncate") == Some(true),
                },
                note: None,
            });
            Ok(out)
        }
        other => Err(match crate::catalog::transform(other).ready_after() {
            Some(p) if p > 1 => format!("planned for roadmap Phase {p}"),
            None => crate::catalog::transform(other).label(),
            _ => "not supported by import yet".into(),
        }),
    }
}

fn select_values(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut out = Vec::new();
    let fields_el = e.child("fields");
    let mut select = Vec::new();
    let mut rename = Vec::new();
    let mut remove = Vec::new();
    let mut casts = Vec::new();
    let mut unspecified = false;
    if let Some(fe) = fields_el {
        unspecified = yes(fe, "select_unspecified").unwrap_or(false);
        for f in fe.children_named("field") {
            let name = f
                .text_of("name")
                .ok_or("a field without a name")?
                .to_string();
            if let Some(r) = f.text_of("rename").filter(|r| *r != name) {
                rename.push((name.clone(), r.to_string()));
            }
            if f.text_of("length").is_some_and(|l| l != "-2" && l != "-1") {
                notes.push(format!("{}: field lengths are not applied", s.name));
            }
            select.push(name);
        }
        for r in fe.children_named("remove") {
            if let Some(n) = r.text_of("name") {
                remove.push(n.to_string());
            }
        }
        for m in fe.children_named("meta") {
            let name = m
                .text_of("rename")
                .or_else(|| m.text_of("name"))
                .ok_or("a type change without a name")?;
            if let Some(t) = m.text_of("type") {
                let ty = hop_type(t, m.text_of("length"), m.text_of("precision"))
                    .ok_or_else(|| format!("type {t} is not supported"))?;
                if m.text_of("conversion_mask").is_some() {
                    notes.push(format!(
                        "{}: format masks of type changes are not applied ({name})",
                        s.name
                    ));
                }
                casts.push((name.to_string(), parse_type(&ty)?));
            }
        }
    }
    let mut push = |suffix: &str, kind: StepKind| {
        out.push(StepDef {
            name: named(&s.name, suffix),
            kind,
            note: None,
        });
    };
    if !select.is_empty() && !unspecified {
        push("", StepKind::Select { columns: select });
    }
    if !remove.is_empty() {
        push("remove", StepKind::Remove { columns: remove });
    }
    if !rename.is_empty() {
        push("rename", StepKind::Rename { columns: rename });
    }
    if !casts.is_empty() {
        push("types", StepKind::Cast { columns: casts });
    }
    // Give the first step the transform's own name.
    if let Some(first) = out.first_mut() {
        first.name = s.name.clone();
    }
    if out.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        });
    }
    Ok(out)
}

/// A Hop condition (`<condition>`) → a Hoppin condition expression.
pub fn condition(c: &Element) -> Result<String, String> {
    let negated = yes(c, "negated").unwrap_or(false);
    let inner = if let Some(list) = c.child("conditions").filter(|l| !l.children.is_empty()) {
        let mut text = String::new();
        for (i, sub) in list.children_named("condition").enumerate() {
            let part = condition(sub)?;
            if i > 0 {
                match sub.text_of("operator").unwrap_or("AND") {
                    "AND" => text.push_str(" and "),
                    "OR" => text.push_str(" or "),
                    "AND NOT" => text.push_str(" and not "),
                    "OR NOT" => text.push_str(" or not "),
                    op => return Err(format!("condition operator {op} is not supported")),
                }
            }
            text.push('(');
            text.push_str(&part);
            text.push(')');
        }
        text
    } else {
        let left = c
            .text_of("leftvalue")
            .ok_or("a condition without a field")?;
        let func = c.text_of("function").unwrap_or("=");
        let right = match c.text_of("rightvalue") {
            Some(f) => column(f),
            None => {
                let v = c.child("value");
                let text = v.and_then(|v| v.text_of("text")).unwrap_or("");
                let ty = v.and_then(|v| v.text_of("type")).unwrap_or("String");
                literal(text, ty)
            }
        };
        let l = column(left);
        match func {
            "=" | "<>" | "<" | "<=" | ">" | ">=" => format!("{l} {func} {right}"),
            "IS NULL" => format!("{l} is null"),
            "IS NOT NULL" => format!("{l} is not null"),
            "CONTAINS" => format!("{l} contains {right}"),
            "STARTS WITH" => format!("{l} starts with {right}"),
            "ENDS WITH" => format!("{l} ends with {right}"),
            "TRUE" => l,
            "IN LIST" => {
                let text = c
                    .child("value")
                    .and_then(|v| v.text_of("text"))
                    .unwrap_or("");
                let items: Vec<String> = text.split(';').map(|t| literal(t, "String")).collect();
                format!("{l} in ({})", items.join(", "))
            }
            other => return Err(format!("condition function {other} is not supported yet")),
        }
    };
    Ok(if negated {
        format!("not ({inner})")
    } else {
        inner
    })
}

fn column(name: &str) -> String {
    let plain = !name.is_empty()
        && !name
            .chars()
            .any(|c| c.is_whitespace() || "=<>!(),\"'`".contains(c))
        && ![
            "and", "or", "not", "is", "in", "null", "true", "false", "contains", "starts", "ends",
            "with",
        ]
        .contains(&name.to_ascii_lowercase().as_str())
        && !name
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-');
    if plain {
        name.to_string()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

fn literal(text: &str, ty: &str) -> String {
    let numeric =
        matches!(ty, "Integer" | "Number" | "BigNumber") && hoppin_core_decimal(text.trim());
    if numeric {
        text.trim().to_string()
    } else {
        format!("\"{}\"", text.replace('"', "\"\""))
    }
}

fn hoppin_core_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_digit() || c == '.')
        && s.chars().filter(|c| *c == '.').count() <= 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml;

    #[test]
    fn secrets_stay_out() {
        assert!(is_secret("DWH_PASSWORD") && is_secret("api_token") && is_secret("DB_PWD"));
        assert!(!is_secret("DB_FILE") && !is_secret("PROJECT_HOME"));
    }

    #[test]
    fn conditions() {
        let c = xml::parse(
            r#"<condition><negated>N</negated><conditions>
              <condition><negated>N</negated><leftvalue>count</leftvalue><function>&lt;&gt;</function><rightvalue/><value><type>Integer</type><text>1</text></value></condition>
              <condition><negated>Y</negated><operator>OR</operator><leftvalue>status code</leftvalue><function>IN LIST</function><value><type>String</type><text>200;201</text></value></condition>
              <condition><operator>AND</operator><leftvalue>備考</leftvalue><function>IS NOT NULL</function></condition>
            </conditions></condition>"#
                .as_bytes(),
        )
        .unwrap();
        let text = condition(&c).unwrap();
        assert_eq!(
            text,
            r#"(count <> 1) or (not (`status code` in ("200", "201"))) and (備考 is not null)"#
        );
        hoppin_engine::expr::parse(&text).unwrap();
        let bad = xml::parse(
            b"<condition><leftvalue>a</leftvalue><function>REGEXP</function></condition>",
        )
        .unwrap();
        assert!(condition(&bad).unwrap_err().contains("REGEXP"));
    }
}
