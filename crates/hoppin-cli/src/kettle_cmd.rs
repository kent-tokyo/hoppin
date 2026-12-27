//! Inventory of Pentaho Data Integration transformation and job files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hoppin_hop::xml::{self, Element};

fn files(path: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_file() {
        found.push(path.to_path_buf());
    } else {
        let entries =
            std::fs::read_dir(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            if ty.is_dir() {
                files(&path, found)?;
            } else if ty.is_file()
                && path
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("ktr") || s.eq_ignore_ascii_case("kjb"))
            {
                found.push(path);
            }
        }
    }
    Ok(())
}

fn inventory(root: &Element) -> Result<(&'static str, Vec<String>), String> {
    let (kind, nodes): (&str, Vec<&Element>) = match root.name.as_str() {
        "transformation" => ("transformation", root.children_named("step").collect()),
        "job" => (
            "job",
            root.child("entries")
                .map(|e| e.children_named("entry").collect())
                .unwrap_or_default(),
        ),
        other => return Err(format!("unexpected root element <{other}>")),
    };
    let mut types = Vec::with_capacity(nodes.len());
    for node in nodes {
        let kind = node
            .text_of("type")
            .ok_or("a step or job entry has no type")?;
        types.push(kind.to_string());
    }
    Ok((kind, types))
}

/// Identifies file-based child jobs and transformations without disclosing
/// repository credentials or attempting to run the referenced assets.
fn dependencies(root: &Element, file: &Path) -> Vec<serde_json::Value> {
    let nodes: Vec<&Element> = match root.name.as_str() {
        "transformation" => root.children_named("step").collect(),
        "job" => root
            .child("entries")
            .map(|entries| entries.children_named("entry").collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let folder = file
        .canonicalize()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let mut result = Vec::new();
    for node in nodes {
        let kind = node.text_of("type").unwrap_or("");
        if !matches!(
            kind,
            "TRANS" | "JOB" | "TransExecutor" | "JobExecutor" | "Mapping" | "SimpleMapping"
        ) {
            continue;
        }
        let name = node.text_of("name").unwrap_or("");
        if node
            .text_of("specification_method")
            .is_some_and(|method| !method.eq_ignore_ascii_case("filename"))
        {
            result.push(serde_json::json!({"step": name, "type": kind, "status": "repository"}));
            continue;
        }
        let Some(filename) = node.text_of("filename") else {
            result.push(serde_json::json!({"step": name, "type": kind, "status": "repository_or_unspecified"}));
            continue;
        };
        if filename.contains("://") {
            result.push(serde_json::json!({"step": name, "type": kind, "status": "remote"}));
            continue;
        }
        let Some(folder) = &folder else {
            result.push(serde_json::json!({"step": name, "type": kind, "status": "unresolved"}));
            continue;
        };
        let mut target = filename.to_string();
        for variable in [
            "${Internal.Job.Filename.Directory}",
            "${Internal.Transformation.Filename.Directory}",
            "${Internal.Entry.Current.Directory}",
        ] {
            target = target.replace(variable, &folder.to_string_lossy());
        }
        if target.contains("${") || target.contains("%%") {
            result.push(serde_json::json!({"step": name, "type": kind, "status": "variable", "filename": filename}));
            continue;
        }
        // Canonical Windows paths may have a verbatim `\\?\` prefix,
        // which does not accept forward slashes in the remaining path.
        if cfg!(windows) {
            target = target.replace('/', "\\");
        } else {
            target = target.replace('\\', "/");
        }
        let target = PathBuf::from(target);
        let target = if target.is_absolute() {
            target
        } else {
            folder.join(target)
        };
        let status = if target.is_file() {
            "available"
        } else {
            "missing"
        };
        result.push(
            serde_json::json!({"step": name, "type": kind, "status": status, "filename": filename}),
        );
    }
    result
}

/// Load only the explicitly supplied shared-objects file; never inspect a user's
/// default Pentaho home. Keep credentials in memory only and never report them.
fn read_shared(path: Option<&Path>) -> Result<Option<Element>, String> {
    let Some(path) = path else { return Ok(None) };
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read shared objects: {e}"))?;
    let root = xml::parse(&bytes).map_err(|_| "invalid shared objects XML")?;
    if root.name != "sharedobjects" {
        return Err("expected a <sharedobjects> file".into());
    }
    Ok(Some(root))
}

/// Only a plain, absolute SQLite path is safe to turn into a URL without
/// changing path resolution, interpreting URL escapes or copying credentials.
fn sqlite_default(connection: &Element) -> Option<String> {
    if !cfg!(unix)
        || !connection.text_of("type")?.eq_ignore_ascii_case("SQLITE")
        || connection
            .text_of("access")
            .is_some_and(|v| !v.eq_ignore_ascii_case("native"))
        || connection.text_of("username").is_some()
        || connection.text_of("password").is_some()
        || connection
            .text_of("read_only")
            .is_some_and(|v| !matches!(v.to_ascii_lowercase().as_str(), "n" | "false" | "0"))
        || connection
            .child("attributes")
            .is_some_and(|a| !a.children.is_empty())
    {
        return None;
    }
    let path = connection.text_of("database")?;
    if !path.starts_with('/')
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        return None;
    }
    Some(format!("sqlite://{path}"))
}

/// Why a file cannot be imported, without the values it holds: those can be
/// passwords or addresses with credentials. Names of steps and settings stay.
fn safe_reason(error: &str) -> String {
    if error.contains("cyclic Pentaho job dependency") {
        return "cyclic dependency".into();
    }
    if error.contains("multiple imports target") {
        return "child output name collision".into();
    }
    let mut lines = Vec::new();
    for line in error.lines().map(str::trim) {
        if line.is_empty() || line == "cannot import yet:" || line.starts_with("Run `hoppin") {
            continue;
        }
        lines.push(hide_values(line));
    }
    if lines.is_empty() {
        "conversion or dependency could not be resolved".into()
    } else {
        lines.join("\n")
    }
}

/// Replaces quoted text and addresses in a message.
fn hide_values(line: &str) -> String {
    let mut out = String::new();
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(end) if c == end => {
                out.push('…');
                out.push(c);
                quote = None;
            }
            Some(_) => {}
            None => {
                out.push(c);
                if matches!(c, '`' | '"') {
                    quote = Some(c);
                }
            }
        }
    }
    out.split(' ')
        .map(|word| {
            if word.contains("://") || word.contains('/') || word.contains('\\') {
                "…"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

type Assessment = (
    Vec<serde_json::Value>,
    BTreeMap<String, usize>,
    BTreeMap<String, usize>,
);

/// Trial converts every file below `input`: one record each, the step type
/// counts and the status counts.
pub fn assess(input: &Path, shared: Option<&Element>) -> Result<Assessment, String> {
    let mut paths = Vec::new();
    files(input, &mut paths)?;
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no .ktr or .kjb files in {}", input.display()));
    }
    let mut types = BTreeMap::<String, usize>::new();
    let mut statuses = BTreeMap::<String, usize>::new();
    let mut records = Vec::new();
    for path in paths {
        let record = (|| {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let root = xml::parse(&bytes)?;
            let (kind, steps) = inventory(&root)?;
            for ty in &steps {
                *types.entry(ty.clone()).or_default() += 1;
            }
            let dependencies = dependencies(&root, &path);
            Ok::<_, String>((kind, steps, dependencies))
        })();
        let label = if input.is_file() {
            path.file_name().unwrap_or_default().to_string_lossy()
        } else {
            path.strip_prefix(input).unwrap_or(&path).to_string_lossy()
        };
        match record {
            Ok((kind, steps, dependencies)) => {
                // The same planner used by import checks every child without
                // creating files. Do not emit raw conversion errors or notes:
                // arbitrary source values can contain passwords or URL secrets.
                let mut planned = Vec::new();
                let assessment = plan_import(
                    &path,
                    &crate::hop_cmd::default_output(&path),
                    &mut Vec::new(),
                    &mut planned,
                    &mut Vec::new(),
                    shared,
                    false,
                );
                let (status, reason, notes) = match assessment {
                    Ok(()) => {
                        let notes = planned
                            .iter()
                            .map(|(_, text)| {
                                text.lines()
                                    .take_while(|line| line.starts_with("# "))
                                    .count()
                            })
                            .sum::<usize>();
                        (
                            if notes == 0 {
                                "importable"
                            } else {
                                "importable_with_notes"
                            },
                            None,
                            notes,
                        )
                    }
                    Err(error) => ("not_importable", Some(safe_reason(&error)), 0),
                };
                *statuses.entry(status.to_string()).or_default() += 1;
                records.push(serde_json::json!({"path": label, "kind": kind, "steps": steps.len(), "step_types": steps, "status": status, "reason": reason, "note_lines": notes, "dependencies": dependencies}))
            }
            Err(error) => {
                *statuses.entry("unreadable".to_string()).or_default() += 1;
                records.push(
                    serde_json::json!({"path": label, "status": "unreadable", "error": error}),
                );
            }
        }
    }
    Ok((records, types, statuses))
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty()
        || args == ["--help"]
        || args == ["analyze", "--help"]
        || args == ["import", "--help"]
    {
        println!(
            "Usage: hoppin kettle analyze [--json] [--shared-objects FILE] <file.ktr | file.kjb | directory>\n       hoppin kettle import [--shared-objects FILE] [--draft | -o FILE] <file.ktr | file.kjb>"
        );
        return Ok(0);
    }
    if args[0] == "import" {
        return import(&args[1..]);
    }
    if args[0] != "analyze" {
        return Err("commands: hoppin kettle analyze or hoppin kettle import (see --help)".into());
    }
    let mut json = false;
    let mut input = None;
    let mut shared_path = None;
    let mut args = args[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--shared-objects" => {
                if shared_path
                    .replace(PathBuf::from(
                        args.next().ok_or("--shared-objects needs a file")?,
                    ))
                    .is_some()
                {
                    return Err("give one shared objects file".into());
                }
            }
            arg if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            arg if input.is_none() => input = Some(PathBuf::from(arg)),
            _ => return Err("give one file or directory".into()),
        }
    }
    let shared = read_shared(shared_path.as_deref())?;
    let input = input.ok_or("give a .ktr, .kjb or directory")?;
    let (records, types, statuses) = assess(&input, shared.as_ref())?;
    let report = serde_json::json!({"assessment": "trial_conversion", "files": records, "types": types, "summary": statuses});
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        println!("Pentaho inventory: {}", input.display());
        for file in report["files"].as_array().expect("files") {
            if let Some(error) = file.get("error") {
                println!(
                    "  {}: error: {}",
                    file["path"].as_str().unwrap_or(""),
                    error.as_str().unwrap_or("")
                );
            } else {
                println!(
                    "  {}: {} ({} steps): {}{}",
                    file["path"].as_str().unwrap_or(""),
                    file["kind"].as_str().unwrap_or(""),
                    file["steps"],
                    file["status"].as_str().unwrap_or(""),
                    file["reason"]
                        .as_str()
                        .map(|s| format!(" ({s})"))
                        .unwrap_or_default()
                );
            }
            if let Some(dependencies) = file["dependencies"].as_array() {
                for dep in dependencies {
                    println!(
                        "    {}: {}",
                        dep["step"].as_str().unwrap_or(""),
                        dep["status"].as_str().unwrap_or("")
                    );
                }
            }
        }
        if let Some(summary) = report["summary"].as_object() {
            let counts = summary
                .iter()
                .map(|(status, count)| format!("{status}: {count}"))
                .collect::<Vec<_>>()
                .join(", ");
            println!("Summary: {counts}");
        }
        println!("Trial conversion only; verify behavior against Pentaho before use.");
    }
    Ok(0)
}

fn import(args: &[String]) -> Result<u8, String> {
    use std::io::Write;

    let mut input = None;
    let mut output = None;
    let mut shared_path = None;
    let mut draft = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-o" => output = Some(PathBuf::from(iter.next().ok_or("-o needs a file")?)),
            "--draft" => draft = true,
            "--shared-objects" => {
                if shared_path
                    .replace(PathBuf::from(
                        iter.next().ok_or("--shared-objects needs a file")?,
                    ))
                    .is_some()
                {
                    return Err("give one shared objects file".into());
                }
            }
            value if value.starts_with('-') => return Err(format!("unknown option {value}")),
            value if input.is_none() => input = Some(PathBuf::from(value)),
            _ => return Err("give one .ktr or .kjb file".into()),
        }
    }
    let input = input.ok_or("give a .ktr or .kjb file")?;
    if draft && output.is_some() {
        return Err("a draft is named after its input; leave out -o".into());
    }
    let output = output.unwrap_or_else(|| crate::hop_cmd::default_output(&input));
    let shared = read_shared(shared_path.as_deref())?;
    let mut planned = Vec::new();
    let mut active = Vec::new();
    plan_import(
        &input,
        &output,
        &mut active,
        &mut planned,
        &mut Vec::new(),
        shared.as_ref(),
        draft,
    )?;
    if draft {
        for (path, text) in &mut planned {
            *path = crate::draft_name(path);
            *text = hoppin_hop::draft::mark(&crate::draft_text(text));
        }
        if let Some((_, main)) = planned.first_mut() {
            hoppin_hop::draft::guard(main);
        }
    }
    // Create all destinations exclusively. Roll back only files created by this
    // invocation if any destination exists or a write fails.
    let mut created = Vec::new();
    for (path, text) in &planned {
        let result = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path);
        let mut destination = match result {
            Ok(file) => file,
            Err(error) => {
                for created_path in &created {
                    let _ = std::fs::remove_file(created_path);
                }
                return Err(format!("{}: {error}", path.display()));
            }
        };
        created.push(path.clone());
        if let Err(error) = destination.write_all(text.as_bytes()) {
            drop(destination);
            for created_path in &created {
                let _ = std::fs::remove_file(created_path);
            }
            return Err(format!("{}: {error}", path.display()));
        }
    }
    for (path, _) in &planned {
        println!("created {}", path.display());
    }

    Ok(0)
}

fn plan_import(
    input: &Path,
    output: &Path,
    active: &mut Vec<PathBuf>,
    planned: &mut Vec<(PathBuf, String)>,
    done: &mut Vec<PathBuf>,
    shared: Option<&Element>,
    draft: bool,
) -> Result<(), String> {
    let absolute = input
        .canonicalize()
        .map_err(|e| format!("{}: {e}", input.display()))?;
    if active.contains(&absolute) {
        return Err(format!(
            "cyclic Pentaho job dependency: {}",
            input.display()
        ));
    }
    // A file that several entries run is converted once.
    if done.contains(&absolute) {
        return Ok(());
    }
    let folder = absolute.parent().ok_or("input has no parent folder")?;
    let output_parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let output_folder = output_parent
        .canonicalize()
        .map_err(|e| format!("{}: {e}", output_parent.display()))?;
    if folder != output_folder {
        return Err(
            "the output must be in the input folder so relative paths retain their meaning".into(),
        );
    }
    let output = output_folder.join(output.file_name().ok_or("output has no filename")?);
    if planned.iter().any(|(path, _)| *path == output) {
        return Err(format!("multiple imports target {}", output.display()));
    }
    let bytes = std::fs::read(&absolute).map_err(|e| format!("{}: {e}", input.display()))?;
    let root = xml::parse(&bytes)?;
    let mut file = if draft {
        hoppin_hop::HopFile::parse_kettle_draft(&bytes)?
    } else {
        hoppin_hop::HopFile::parse_kettle(&bytes)?
    };
    let mut cleared_secrets = Vec::new();
    for parameter in &mut file.parameters {
        if hoppin_hop::import::is_secret(&parameter.name) && parameter.default.take().is_some() {
            cleared_secrets.push(parameter.name.clone());
        }
    }
    // PDI connections are not Hop metadata. Require explicit URL parameters,
    // avoiding accidental use of an unrelated Hop project or copied credentials.
    let project = hoppin_hop::Project {
        root: folder.to_path_buf(),
        ..Default::default()
    };
    let mut db_params = BTreeMap::<String, String>::new();
    for step in file
        .steps
        .iter()
        .filter(|s| matches!(s.type_id.as_str(), "TableInput" | "TableOutput"))
    {
        let name = step
            .connection
            .as_deref()
            .ok_or("Pentaho database step has no connection")?;
        let stem = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let stem = stem.trim_matches('_');
        let param = if stem.is_empty() {
            "DB_URL".to_string()
        } else {
            format!("{stem}_URL")
        };
        if db_params
            .get(&param)
            .is_some_and(|existing| existing != name)
            || file.parameters.iter().any(|p| p.name == param)
        {
            return Err(format!(
                "Pentaho connection URL parameter {param} collides with another connection or parameter"
            ));
        }
        db_params.insert(param, name.to_string());
    }
    active.push(absolute.clone());
    let (definition, notes, children) = match file.kind {
        hoppin_hop::model::Kind::Pipeline => {
            let imported = hoppin_hop::import::convert(&file, &project, folder, &[])?;
            let mut definition = imported.definition;
            let mut notes = imported.notes;
            for (param, name) in &db_params {
                let matches: Vec<_> = root
                    .children_named("connection")
                    .chain(
                        shared
                            .into_iter()
                            .flat_map(|s| s.children_named("connection")),
                    )
                    .filter(|c| {
                        c.text_of("name")
                            .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    })
                    .collect();
                if matches.len() == 1 {
                    if let Some(url) = sqlite_default(matches[0]) {
                        if let Some((_, value)) =
                            definition.parameters.iter_mut().find(|(p, _)| p == param)
                        {
                            *value = url;
                            let prefix =
                                format!("connection `{name}` was not found under metadata/rdbms;");
                            notes.retain(|note| !note.starts_with(&prefix));
                            notes.push(format!(
                                "connection `{name}`: verify the imported SQLite path and settings"
                            ));
                        }
                    } else {
                        notes.push(format!("connection `{name}`: shared or inline settings require manual URL configuration; credentials are not copied"));
                    }
                } else if matches.len() > 1 {
                    notes.push(format!("connection `{name}`: multiple inline/shared definitions found; set {param} explicitly"));
                }
            }
            for note in &mut notes {
                *note = note.replace(
                    "was not found under metadata/rdbms; set",
                    "requires a database URL; set",
                );
            }
            for step in file.steps.iter().filter(|s| s.type_id == "YamlInput") {
                notes.push(format!("{}: a list inside a YAML document becomes one row per item; Pentaho keeps the list as one value", step.name));
            }
            for step in file.steps.iter().filter(|s| s.type_id == "TableInput") {
                notes.push(format!("{}: verify the connection URL, SQL dialect, data types and NULL handling against Pentaho", step.name));
            }
            for step in file.steps.iter().filter(|s| s.type_id == "TableOutput") {
                notes.push(format!("{}: verify the connection URL, column types and transaction behavior. Hoppin commits at the end rather than using Pentaho's commit size", step.name));
            }
            for step in file.steps.iter().filter(|s| s.type_id == "FilterRows") {
                notes.push(format!("{}: verify conditions against Pentaho, especially NULL comparisons and typed constants", step.name));
            }
            for step in file.steps.iter().filter(|s| s.type_id == "CsvInput") {
                notes.push(format!("{}: verify quoted newlines, NULL values and CSV type/format conversions against Pentaho", step.name));
                if step
                    .element
                    .text_of("add_filename_result")
                    .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
                {
                    notes.push(format!(
                        "{}: the input filename is not added to the job result",
                        step.name
                    ));
                }
            }
            for step in file.steps.iter().filter(|s| s.type_id == "GroupBy") {
                notes.push(format!("{}: Pentaho groups consecutive rows; Hoppin groups all rows by key and sorts the output. Sort the input by the group fields before migrating and verify downstream row order", step.name));
                notes.push(format!("{}: verify empty-input behavior: Pentaho's give_back_row setting and Hoppin's global aggregate may produce a different number of rows", step.name));
                notes.push(format!("{}: verify aggregate types, NULL values, rounding and standard deviation against Pentaho", step.name));
            }
            (definition.to_toml(), notes, Vec::new())
        }
        hoppin_hop::model::Kind::Workflow => {
            let imported = hoppin_hop::import_wf::convert(&file, &project, folder, &[])?;
            (imported.definition.to_toml(), imported.notes, imported.runs)
        }
    };
    let mut notes = notes;
    notes.push(
        "converted from Pentaho with the Hop importer; compare the output with Pentaho's before relying on it".into(),
    );
    for name in cleared_secrets {
        notes.push(format!(
            "{name}: sensitive parameter default omitted; provide its value at runtime"
        ));
    }
    let mut text = String::new();
    for note in notes {
        for line in note.lines() {
            text.push_str("# ");
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str(&definition);
    planned.push((output, text));
    for child in children {
        let child_output = crate::hop_cmd::default_output(&child);
        plan_import(&child, &child_output, active, planned, done, shared, draft)?;
    }
    active.pop();
    done.push(absolute);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pentaho_group_by_reports_semantic_differences() {
        let dir =
            std::env::temp_dir().join(format!("hoppin-kettle-group-notes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("group.ktr");
        std::fs::write(&input, r#"<transformation><info><name>groups</name></info>
<order><hop><from>source</from><to>group</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type><fields><field><name>n</name><type>Integer</type></field></fields><data><line><item>1</item></line></data></step>
<step><name>group</name><type>GroupBy</type><group/><fields><field><aggregate>total</aggregate><subject>n</subject><type>SUM</type></field></fields></step>
</transformation>"#).unwrap();
        let mut planned = Vec::new();
        plan_import(
            &input,
            &dir.join("group.hoppin.toml"),
            &mut Vec::new(),
            &mut planned,
            &mut Vec::new(),
            None,
            false,
        )
        .unwrap();
        assert!(planned[0].1.contains("Pentaho groups consecutive rows"));
        assert!(planned[0].1.contains("verify empty-input behavior"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn job_dependencies_resolve_local_paths_with_either_separator() {
        let dir = std::env::temp_dir().join(format!("hoppin-kettle-deps-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        let job = dir.join("job.kjb");
        std::fs::write(&job, "<job/>").unwrap();
        std::fs::write(dir.join("nested/child.ktr"), "<transformation/>").unwrap();
        let xml = r#"<job><entries>
<entry><name>slash</name><type>TRANS</type><filename>${Internal.Job.Filename.Directory}/nested/child.ktr</filename></entry>
<entry><name>backslash</name><type>TRANS</type><filename>${Internal.Job.Filename.Directory}\nested\child.ktr</filename></entry>
</entries></job>"#;
        let root = xml::parse(xml.as_bytes()).unwrap();
        let values = dependencies(&root, &job);
        assert_eq!(
            values
                .iter()
                .map(|v| v["status"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["available", "available"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shared_sqlite_defaults_exclude_ambiguous_or_sensitive_settings() {
        let parse = |inner: &str| {
            xml::parse(format!("<connection>{inner}</connection>").as_bytes()).unwrap()
        };
        let valid = "<type>SQLITE</type><access>Native</access><database>/tmp/source.db</database>";
        if cfg!(unix) {
            assert_eq!(
                sqlite_default(&parse(valid)).as_deref(),
                Some("sqlite:///tmp/source.db")
            );
        } else {
            assert!(sqlite_default(&parse(valid)).is_none());
        }
        for extra in [
            "<password>secret</password>",
            "<username>user</username>",
            "<read_only>true</read_only>",
            "<attributes><attribute/></attributes>",
        ] {
            assert!(sqlite_default(&parse(&format!("{valid}{extra}"))).is_none());
        }
        for database in [
            "relative.db",
            "/tmp/file?mode=rwc",
            "/tmp/日本語.db",
            ":memory:",
            "/tmp/${DB}",
        ] {
            assert!(
                sqlite_default(&parse(&format!(
                    "<type>SQLITE</type><database>{database}</database>"
                )))
                .is_none()
            );
        }
        assert!(
            sqlite_default(&parse(
                "<type>SQLITE</type><access>JNDI</access><database>/tmp/x.db</database>"
            ))
            .is_none()
        );
    }

    #[test]
    fn recognizes_pentaho_xml_roots() {
        let ktr = xml::parse(
            br#"<transformation><step><name>x</name><type>Dummy</type></step></transformation>"#,
        )
        .unwrap();
        assert_eq!(
            inventory(&ktr).unwrap(),
            ("transformation", vec!["Dummy".into()])
        );
        let kjb = xml::parse(
            br#"<job><entries><entry><name>s</name><type>SPECIAL</type></entry></entries></job>"#,
        )
        .unwrap();
        assert_eq!(inventory(&kjb).unwrap(), ("job", vec!["SPECIAL".into()]));
        let malformed = xml::parse(b"<transformation><step/></transformation>").unwrap();
        assert!(inventory(&malformed).is_err());
    }
}
