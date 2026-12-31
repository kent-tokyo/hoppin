//! Properties, file lists, web requests, variables and scripts.

use super::*;

/// Properties input (`.properties` files): `properties-input`, then the
/// key and value columns kept and renamed as Hop's fields say.
pub(super) fn property_input(s: &Step) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let yes = |k: &str| t(k).is_some_and(|v| v.eq_ignore_ascii_case("y"));
    if t("file_type").is_some_and(|f| !f.eq_ignore_ascii_case("property")) {
        return Err("reads .ini files; only .properties files for now".into());
    }
    if yes("filefield") {
        return Err("reads the files named in an incoming field; not supported yet".into());
    }
    for (k, what) in [
        ("include", "adds the file name"),
        ("rownum", "adds a row number"),
        ("resolvevaluevariable", "resolves variables in the values"),
    ] {
        if yes(k) {
            return Err(format!("{what}; not supported yet"));
        }
    }
    let entries: Vec<&Element> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    let [file] = entries[..] else {
        return Err(format!("{} file entries; one file for now", entries.len()));
    };
    if file
        .text_of("filemask")
        .is_some_and(|m| !m.trim().is_empty())
    {
        return Err("reads files by a mask; one file for now".into());
    }
    let name = file
        .text_of("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("no file")?;
    let mut cols = Vec::new();
    let mut renames = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let fname = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?;
        let col = match f.text_of("column").map(str::trim).unwrap_or("key") {
            "value" => "value",
            "key" => "key",
            other => return Err(format!("field {fname} reads {other}; only key and value")),
        };
        if cols.contains(&col.to_string()) {
            return Err(format!("two fields read the {col}; not supported yet"));
        }
        if f.text_of("type").is_some_and(|ty| ty.trim() != "String") {
            return Err(format!(
                "field {fname} is not a String; add a cast after it"
            ));
        }
        cols.push(col.to_string());
        if col != fname {
            renames.push((col.to_string(), fname.to_string()));
        }
    }
    if cols.is_empty() {
        return Err("no fields are read".into());
    }
    let mut out = vec![StepDef {
        name: named(&s.name, "file"),
        kind: StepKind::PropertiesInput {
            file: name.to_string(),
            required: file
                .text_of("file_required")
                .is_none_or(|v| v.trim() == "Y"),
        },
        note: None,
    }];
    out.push(StepDef {
        name: if renames.is_empty() {
            s.name.clone()
        } else {
            named(&s.name, "columns")
        },
        kind: StepKind::Select {
            columns: cols,
            keep_unspecified: false,
        },
        note: None,
    });
    if !renames.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Rename { columns: renames },
            note: None,
        });
    }
    Ok(out)
}

/// Load file content in memory: a `file-list` with `content`, keeping and
/// renaming the columns Hop's fields ask for.
pub(super) fn load_file_input(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let yes = |k: &str| t(k).is_some_and(|v| v.eq_ignore_ascii_case("y"));
    if yes("IsInFields") {
        return Err("reads the files named in an incoming field; not supported yet".into());
    }
    if yes("rownum") {
        return Err("adds a row number; not supported yet".into());
    }
    if let Some(enc) = t("encoding")
        && !enc.eq_ignore_ascii_case("UTF-8")
    {
        return Err(format!(
            "encoding {enc}: Hoppin reads file content as UTF-8 only"
        ));
    }
    let entries: Vec<&Element> = match e.child("files") {
        Some(fs) => fs.children_named("file").collect(),
        None => e.child("file").into_iter().collect(),
    };
    let [file] = entries[..] else {
        return Err(format!(
            "{} file entries; one file or one folder with a mask for now",
            entries.len()
        ));
    };
    let name = file
        .text_of("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("no file")?;
    if name.contains("://") || name.contains(":${") || name.starts_with("zip:") {
        return Err(format!(
            "{name}: files inside archives or at URLs are not supported yet"
        ));
    }
    let mask = file
        .text_of("filemask")
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let (folder, pattern, regex) = match mask {
        Some(mask) => {
            let (pattern, regex) = name_match(mask)?;
            (
                name.trim_end_matches(['/', '\\']).to_string(),
                pattern,
                regex,
            )
        }
        None => match name.rsplit_once(['/', '\\']) {
            Some((dir, f)) => (dir.to_string(), f.to_string(), None),
            None => (".".to_string(), name.to_string(), None),
        },
    };
    if file
        .text_of("exclude_filemask")
        .is_some_and(|m| !m.trim().is_empty())
    {
        return Err("an exclude mask is set; not supported yet".into());
    }
    // (Hoppin column, Hop field name), in Hop's order.
    let mut keep: Vec<(&str, String)> = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let fname = f
            .text_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("a field without a name")?;
        if f.text_of("type").is_some_and(|ty| ty.trim() == "Binary") {
            return Err(format!(
                "field {fname} reads the file as binary; Hoppin reads file content as text only"
            ));
        }
        let col = match f
            .text_of("element_type")
            .map(str::trim)
            .unwrap_or("content")
        {
            "size" => "size",
            _ => "content",
        };
        keep.push((col, fname.to_string()));
    }
    if yes("include")
        && let Some(f) = t("include_field")
    {
        keep.push(("filename", f.to_string()));
    }
    for (k, col) in [
        ("shortFileFieldName", "short_filename"),
        ("extensionFieldName", "extension"),
        ("pathFieldName", "path"),
        ("lastModificationTimeFieldName", "lastmodifiedtime"),
    ] {
        if let Some(f) = t(k) {
            keep.push((col, f.to_string()));
        }
    }
    for k in [
        "hiddenFieldName",
        "uriNameFieldName",
        "rootUriNameFieldName",
    ] {
        if let Some(f) = t(k) {
            notes.push(format!("{}: field {f} ({k}) is not added", s.name));
        }
    }
    let mut out = vec![StepDef {
        name: named(&s.name, "files"),
        kind: StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex: None,
            subfolders: file
                .text_of("include_subfolders")
                .is_some_and(|v| v.trim() == "Y"),
            types: hoppin_engine::flow::ListTypes::Files,
            fail_if_none: file
                .text_of("file_required")
                .is_some_and(|v| v.trim() == "Y"),
            content: true,
            hop_columns: false,
        },
        note: None,
    }];
    if keep.is_empty() {
        return Err("no fields are read (add a content field)".into());
    }
    let mut cols: Vec<String> = Vec::new();
    let mut renames = Vec::new();
    for (col, hop) in &keep {
        if cols.iter().any(|c| c == col) {
            return Err(format!("two fields read the same {col}; not supported yet"));
        }
        cols.push(col.to_string());
        if col != hop {
            renames.push((col.to_string(), hop.clone()));
        }
    }
    out.push(StepDef {
        name: if renames.is_empty() {
            s.name.clone()
        } else {
            named(&s.name, "columns")
        },
        kind: StepKind::Select {
            columns: cols,
            keep_unspecified: false,
        },
        note: None,
    });
    if !renames.is_empty() {
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Rename { columns: renames },
            note: None,
        });
    }
    Ok(out)
}

pub(super) fn get_file_names(
    s: &Step,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let yes = |e: &crate::xml::Element, k: &str| {
        matches!(
            e.text_of(k)
                .map(|t| t.trim().to_ascii_uppercase())
                .as_deref(),
            Some("Y" | "YES" | "TRUE")
        )
    };
    if yes(e, "filefield") {
        return Err(
            "the folder names come from an incoming field; Hoppin lists folders written in the definition only"
                .into(),
        );
    }
    // Hop skips an entry without a folder.
    let files: Vec<_> = e
        .children_named("file")
        .filter(|f| f.text_of("name").is_some_and(|n| !n.trim().is_empty()))
        .collect();
    if files.is_empty() {
        return Err("no folder is set".into());
    }
    if files.len() > 1 && yes(e, "raiseAnExceptionIfNoFile") {
        return Err(
            "several folders are listed and the run fails only when all are empty; not supported yet"
                .into(),
        );
    }
    let folders: Vec<FolderList> = files
        .iter()
        .map(|file| folder_list(file, &yes))
        .collect::<Result<_, _>>()?;
    let types = match e
        .child("filter")
        .and_then(|f| f.text_of("filterfiletype"))
        .map(str::trim)
    {
        Some("only_folders") => hoppin_engine::flow::ListTypes::Folders,
        Some("all_files") => hoppin_engine::flow::ListTypes::All,
        _ => hoppin_engine::flow::ListTypes::Files,
    };
    if yes(e, "rownum") {
        note("the row number field is not added; add a `sequence` step after it".into());
    }
    if e.text_of("limit")
        .map(str::trim)
        .is_some_and(|l| !l.is_empty() && l != "0")
    {
        note("the row limit is not applied; all matching files are listed".into());
    }
    let count = folders.len();
    let mut out: Vec<StepDef> = folders
        .into_iter()
        .enumerate()
        .map(|(i, list)| StepDef {
            name: if count == 1 {
                s.name.clone()
            } else {
                named(&s.name, &format!("folder {}", i + 1))
            },
            kind: StepKind::FileList {
                folder: list.folder,
                pattern: list.pattern,
                regex: list.regex,
                exclude_regex: list.exclude_regex,
                subfolders: list.subfolders,
                types,
                fail_if_none: yes(e, "raiseAnExceptionIfNoFile") || list.required,
                content: false,
                hop_columns: true,
            },
            note: None,
        })
        .collect();
    if count > 1 {
        // Hop sorts the files of all folders together.
        let mut head = out[0].name.clone();
        for i in 1..count {
            let name = named(&s.name, &format!("joined {i}"));
            let tail = out[i].name.clone();
            out.push(StepDef {
                name: name.clone(),
                kind: StepKind::Append {
                    head,
                    tail,
                    memory: None,
                },
                note: None,
            });
            head = name;
        }
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Sort {
                columns: vec!["filename".into()],
                memory: None,
            },
            note: None,
        });
    }
    Ok(out)
}

/// One `<file>` entry of Get file names.
struct FolderList {
    folder: String,
    pattern: String,
    regex: Option<String>,
    exclude_regex: Option<String>,
    subfolders: bool,
    required: bool,
}

fn folder_list(
    file: &crate::xml::Element,
    yes: &dyn Fn(&crate::xml::Element, &str) -> bool,
) -> Result<FolderList, String> {
    let folder = file
        .text_of("name")
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let mask = file.text_of("filemask").map(str::trim).unwrap_or("");
    let (pattern, regex) = name_match(mask)?;
    let exclude_regex = file
        .text_of("exclude_filemask")
        .filter(|m| !m.is_empty())
        .map(|m| {
            if !m.contains("${") {
                regex::Regex::new(&format!(r"\A(?:{m})\z")).map_err(|e| {
                    format!("the exclude mask `{m}` is not a regular expression Hoppin reads: {e}")
                })?;
            }
            Ok::<String, String>(m.to_string())
        })
        .transpose()?;
    Ok(FolderList {
        folder,
        pattern,
        regex,
        exclude_regex,
        subfolders: yes(file, "include_subfolders"),
        required: yes(file, "file_required"),
    })
}

/// REST client as an `http` step.
pub(super) fn rest(
    s: &Step,
    project: &crate::project::Project,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |e: &crate::xml::Element, k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let yes = |e: &crate::xml::Element, k: &str| {
        matches!(
            e.text_of(k)
                .map(|v| v.trim().to_ascii_uppercase())
                .as_deref(),
            Some("Y" | "YES" | "TRUE")
        )
    };
    let pairs = |list: &str, item: &str| -> Vec<(String, String)> {
        e.child(list)
            .map(|l| {
                l.children_named(item)
                    .filter_map(|p| Some((t(p, "name")?, t(p, "field")?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    if !pairs("matrixParameters", "matrixParameter").is_empty() {
        return Err("matrix parameters are set; put them in the URL column instead".into());
    }
    let base = match t(e, "connection_name") {
        Some(name) => Some(rest_base(&name, project, note)?),
        None => None,
    };
    let (url, url_column) = if yes(e, "urlInField") {
        if base.is_some() {
            return Err(
                "URLs from a column relative to a REST connection are not supported".into(),
            );
        }
        (
            None,
            Some(t(e, "urlField").ok_or("the URL comes from a field, but no field is set")?),
        )
    } else {
        let url = t(e, "url").ok_or("no URL is set")?;
        let url = match base {
            Some(base) if !url.contains("://") => format!("{base}{url}"),
            _ => url,
        };
        (Some(url), None)
    };
    let (method, method_column) = if yes(e, "dynamicMethod") {
        (
            None,
            Some(
                t(e, "methodFieldName")
                    .ok_or("the method comes from a field, but no field is set")?,
            ),
        )
    } else {
        (t(e, "method").filter(|m| m != "GET"), None)
    };
    if let Some(m) = &method
        && !hoppin_engine::http::is_method(m)
    {
        return Err(format!("the method {m} is not a valid HTTP method"));
    }
    let content_type = match t(e, "applicationType").as_deref() {
        None | Some("JSON") => None,
        Some("TEXT PLAIN") => Some("text/plain; charset=utf-8".to_string()),
        Some("XML") => Some("application/xml".to_string()),
        Some("TEXT XML") => Some("text/xml".to_string()),
        Some("XHTML") => Some("application/xhtml+xml".to_string()),
        Some("FORM URLENCODED") => Some("application/x-www-form-urlencoded".to_string()),
        Some("OCTET STREAM") => Some("application/octet-stream".to_string()),
        Some("ATOM XML") => Some("application/atom+xml".to_string()),
        Some("SVG XML") => Some("application/svg+xml".to_string()),
        Some("TEXT HTML") => Some("text/html".to_string()),
        Some(other) => {
            note(format!(
                "application type {other} is sent as application/json"
            ));
            None
        }
    };
    if t(e, "httpLogin").is_some() {
        note("the HTTP login and password are not carried over; send them in `headers`, for example headers = { Authorization = \"Basic ${API_BASIC}\" }".into());
    }
    if t(e, "proxyHost").is_some() {
        note("the proxy is not carried over; set HTTPS_PROXY in the environment".into());
    }
    if t(e, "trustStoreFile").is_some() || yes(e, "ignoreSsl") {
        note("trust store and ignore-SSL settings are not carried over; Hoppin checks certificates against the system's".into());
    }
    let r = e.child("result");
    let rt = |k: &str| r.and_then(|r| t(r, k));
    if r.is_some_and(|r| yes(r, "binary")) {
        note("the response is read as text, not binary".into());
    }
    let timeout = |key: &str| -> Result<Option<u64>, String> {
        Ok(Some(match t(e, key) {
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|ms| *ms <= i64::MAX as u64)
                .ok_or_else(|| format!("{key} must be a literal non-negative millisecond value"))?,
            None => 10_000,
        }))
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Http(Box::new(hoppin_engine::http::HttpOptions {
            url,
            url_column,
            method,
            method_column,
            headers: Vec::new(),
            header_columns: pairs("headers", "header"),
            form_columns: Vec::new(),
            params: pairs("parameters", "parameter"),
            body_column: t(e, "bodyField"),
            content_type,
            result: rt("fieldname")
                .or_else(|| rt("name"))
                .filter(|n| n != "result"),
            status: rt("code"),
            time: rt("response_time"),
            response_headers: rt("response_header"),
            connect_timeout_ms: timeout("connectionTimeout")?,
            read_timeout_ms: timeout("readTimeout")?,
            no_retry: true,
            hide_endpoint: true,
            fail_on_error: false,
            require_body: false,
        })),
        note: None,
    }])
}

/// The address a REST connection of the project puts before a URL.
fn rest_base(
    name: &str,
    project: &crate::project::Project,
    note: &mut dyn FnMut(String),
) -> Result<String, String> {
    let json = std::fs::read_dir(project.metadata_folder.join("restconnection"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| crate::project::read_json(&p).ok())
        .find(|j| j["name"].as_str() == Some(name))
        .ok_or_else(|| format!("REST connection `{name}` is not in the project metadata"))?;
    let set = |k: &str| json[k].as_str().is_some_and(|v| !v.trim().is_empty());
    if set("auth_header_name") || set("auth_header_value") {
        note(format!(
            "the authorization of REST connection `{name}` is not carried over; send it in `headers`"
        ));
    }
    Ok(json["base_url"].as_str().unwrap_or("").trim().to_string())
}

/// Set variables as `set-variables`: the values reach the actions after
/// the pipeline in its workflow.
pub(super) fn set_variable(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let mut columns = Vec::new();
    let mut defaults = Vec::new();
    let mut scopes = Vec::new();
    for f in s
        .element
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let t = |k: &str| {
            f.text_of(k)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let field = t("field_name").ok_or("a variable without a field")?;
        let var =
            t("variable_name").ok_or_else(|| format!("field `{field}` has no variable name"))?;
        if let Some(d) = t("default_value") {
            defaults.push((var.clone(), d));
        }
        if let Some(scope) = t("variable_type")
            && !matches!(scope.as_str(), "PARENT_WORKFLOW" | "CURRENT_WORKFLOW")
            && !scopes.contains(&scope)
        {
            scopes.push(scope);
        }
        columns.push((field, var));
    }
    if columns.is_empty() {
        return Err("no variables are set".into());
    }
    if !scopes.is_empty() {
        note(format!(
            "variable scope {} becomes the workflow that runs the pipeline",
            scopes.join(", ")
        ));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::SetVariables { columns, defaults },
        note: None,
    }])
}

/// Hop's older HTTP client (GET) and HTTP post transforms as `http`.
pub(super) fn http_client(
    s: &Step,
    post: bool,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |e: &crate::xml::Element, k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let (url, url_column) = if yes(e, "urlInField") == Some(true) {
        (
            None,
            Some(t(e, "urlField").ok_or("the URL comes from a field, but no field is set")?),
        )
    } else {
        (Some(t(e, "url").ok_or("no URL is set")?), None)
    };
    let mut params = Vec::new();
    let mut header_columns = Vec::new();
    let mut form_columns = Vec::new();
    let entity = t(e, "requestEntity").filter(|_| post);
    if let Some(l) = e.child("lookup") {
        for a in l.children_named("arg") {
            let (Some(field), Some(name)) = (t(a, "name"), t(a, "parameter")) else {
                continue;
            };
            if yes(a, "header") == Some(true) {
                header_columns.push((name, field));
            } else if post && entity.is_none() {
                form_columns.push((name, field));
            } else if post {
                note(format!(
                    "body parameter {name} is not sent: the request body field is used instead, as in Hop"
                ));
            } else {
                params.push((name, field));
            }
        }
        for q in l.children_named("query") {
            if let (Some(field), Some(name)) = (t(q, "name"), t(q, "parameter")) {
                params.push((name, field));
            }
        }
    }
    if post && yes(e, "postafile") == Some(true) {
        return Err("posts a file named in a field; not supported yet".into());
    }
    if t(e, "httpLogin").is_some() {
        note("the HTTP login and password are not carried over; send them in `headers`, for example headers = { Authorization = \"Basic ${API_BASIC}\" }".into());
    }
    if t(e, "proxyHost").is_some() {
        note("the proxy is not carried over; set HTTPS_PROXY in the environment".into());
    }
    if yes(e, "ignoreSsl") == Some(true) {
        note(
            "ignore-SSL is not carried over; Hoppin checks certificates against the system's"
                .into(),
        );
    }
    let r = e.child("result");
    let rt = |k: &str| r.and_then(|r| t(r, k));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Http(Box::new(hoppin_engine::http::HttpOptions {
            url,
            url_column,
            method: post.then(|| "POST".to_string()),
            method_column: None,
            headers: Vec::new(),
            header_columns,
            params,
            body_column: entity,
            form_columns,
            content_type: None,
            result: rt("name").filter(|n| n != "result"),
            status: rt("code"),
            time: rt("response_time"),
            response_headers: rt("response_header"),
            ..Default::default()
        })),
        note: None,
    }])
}

/// Modified JavaScript value with plain assignments as `calc` (+ `cast`).
pub(super) fn script_values(
    s: &Step,
    note: &mut dyn FnMut(String),
) -> Result<Vec<StepDef>, String> {
    let mut notes = Vec::new();
    let truth = || {
        let scripts: String = s
            .element
            .child("jsScripts")
            .into_iter()
            .flat_map(|l| l.children_named("jsScript"))
            .filter_map(|x| x.text_of("jsScript_script"))
            .collect::<Vec<_>>()
            .join("\n;\n");
        let names = crate::js::truth_tested(&scripts, true);
        (!names.is_empty()).then(|| {
            format!(
                "`{}` is used as true or false: Hop counts 0 and empty text from a column as true, here they are false; compare with a value instead (for example != null)",
                names.join("`, `")
            )
        })
    };
    match translated_script(s, &mut |n| notes.push(n)) {
        Ok(steps) => {
            notes.extend(truth());
            notes.into_iter().for_each(note);
            Ok(steps)
        }
        // What does not translate into expressions runs as JavaScript.
        Err(why) => match javascript_step(s) {
            Ok(steps) => {
                note(
                    "runs as a javascript step (QuickJS; Hop uses Rhino, so compare the results)"
                        .into(),
                );
                Ok(steps)
            }
            Err(Some(also)) => Err(format!("{why}; as JavaScript: {also}")),
            Err(None) => Err(why),
        },
    }
}

/// Functions Hop adds to JavaScript; only `replace` and `truncDate` are there
/// in a javascript step.
const HOP_JS_FUNCTIONS: &[&str] = &[
    "Alert",
    "LoadScriptFile",
    "LoadScriptFromTab",
    "LuhnCheck",
    "abs",
    "appendToFile",
    "ceil",
    "copyFile",
    "createFolder",
    "createRowCopy",
    "date2str",
    "dateAdd",
    "dateDiff",
    "decode",
    "deleteFile",
    "escapeHtml",
    "escapeSql",
    "escapeXml",
    "execProcess",
    "fileExists",
    "fillString",
    "fireToDB",
    "floor",
    "getDayNumber",
    "getDigitsOnly",
    "getEnvironmentVar",
    "getFileExtension",
    "getFileSize",
    "getFiscalDate",
    "getInputRowMeta",
    "getLastModifiedTime",
    "getNextWorkingDay",
    "getOcuranceString",
    "getOutputRowMeta",
    "getParentFoldername",
    "getPipelineName",
    "getProcessCount",
    "getShortFilename",
    "getVariable",
    "indexOf",
    "initCap",
    "isCodepage",
    "isDate",
    "isEmpty",
    "isFile",
    "isFolder",
    "isMailValid",
    "isNum",
    "isRegExp",
    "isWorkingDay",
    "loadFileContent",
    "lower",
    "lpad",
    "ltrim",
    "month",
    "moveFile",
    "num2str",
    "print",
    "println",
    "protectXmlCdata",
    "putRow",
    "quarter",
    "removeCRLF",
    "removeDigits",
    "resolveIP",
    "resolveVariable",
    "rpad",
    "rtrim",
    "setEnvironmentVar",
    "setVariable",
    "str2RegExp",
    "str2date",
    "str2num",
    "substr",
    "touch",
    "trim",
    "trunc",
    "unEscapeHtml",
    "unEscapeXml",
    "upper",
    "week",
    "writeToLog",
    "year",
];

/// Whether `code` calls the bare function `name` (not a method of a value).
fn calls(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$'))
            && code[at + name.len()..].trim_start().starts_with('(')
    })
}

/// The script as it is, in a javascript step. `Err(None)` when there is
/// nothing to add to why it was not translated.
fn javascript_step(s: &Step) -> Result<Vec<StepDef>, Option<String>> {
    use hoppin_engine::javascript::{JavaScriptConfig, JsOutput};
    let e = &s.element;
    if yes(e, "compatible") == Some(true) {
        return Err(Some("the compatibility mode is not supported".into()));
    }
    let (mut script, mut start) = (None, String::new());
    let mut tabs = Vec::new();
    for js in e
        .child("jsScripts")
        .map(|j| j.children_named("jsScript").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let text = js.text_of("jsScript_script").unwrap_or("").to_string();
        match js.text_of("jsScript_type").map(str::trim) {
            Some("0") => script = Some(text),
            Some("1") => start = text,
            Some("2") if !text.trim().is_empty() => {
                return Err(Some("end scripts are not supported".into()));
            }
            _ => tabs.push((js.text_of("jsScript_name").unwrap_or(""), text)),
        }
    }
    let script = script.ok_or(None)?;
    // A tab loaded by name is written where it is loaded.
    for (name, text) in &tabs {
        for quoted in [format!("\"{name}\""), format!("'{name}'")] {
            let load = format!("LoadScriptFromTab({quoted});");
            start = start.replace(&load, text);
        }
    }
    let code = format!("{start}\n{script}");
    for word in [
        "Packages.",
        "java.",
        "org.apache",
        "_transform_",
        "_step_",
        "_Status",
        "_TRANSFORMATION",
        "rowMeta",
        "row.",
        ".equals(",
        ".length()",
    ] {
        if code.contains(word) {
            return Err(Some(format!("it uses `{word}`, which only Hop's Java has")));
        }
    }
    if let Some(name) = HOP_JS_FUNCTIONS.iter().find(|name| calls(&code, name)) {
        return Err(Some(format!("the Hop function {name}() is not there")));
    }
    let mut outputs = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let variable = f.text_of("name").map(str::trim).unwrap_or("").to_string();
        if variable.is_empty() {
            continue;
        }
        let kind = match f.text_of("type").map(str::trim).unwrap_or("") {
            "String" => "string",
            "Integer" => "integer",
            "Number" => "number",
            "Boolean" => "boolean",
            // A Hop date holds the time of day too.
            "Date" | "Timestamp" => "timestamp",
            other => return Err(Some(format!("a `{other}` result is not supported"))),
        };
        let column = f
            .text_of("rename")
            .map(str::trim)
            .filter(|r| !r.is_empty() && *r != variable)
            .unwrap_or("")
            .to_string();
        outputs.push(JsOutput {
            replace: f.text_of("replace").map(str::trim) == Some("Y"),
            column,
            kind: kind.into(),
            variable,
        });
    }
    if outputs.is_empty() {
        return Err(Some("it makes no column".into()));
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::JavaScript(Box::new(JavaScriptConfig {
            time_limit: None,
            hop_columns: true,
            script,
            start,
            outputs,
        })),
        note: None,
    }])
}

/// The script as expressions, when it is made of plain assignments.
fn translated_script(s: &Step, note: &mut dyn FnMut(String)) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut script = None;
    for js in e
        .child("jsScripts")
        .map(|j| j.children_named("jsScript").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let text = js.text_of("jsScript_script").unwrap_or("");
        match js.text_of("jsScript_type").map(str::trim) {
            Some("0") => script = Some(text.to_string()),
            Some("1" | "2") if !text.trim().is_empty() => {
                return Err(
                    "has a start or end script; rewrite it (Hoppin translates only the row script)"
                        .into(),
                );
            }
            _ => {}
        }
    }
    let script = script.ok_or("no script is set")?;
    if let Some(control) = crate::js::row_status(&script)? {
        if !e.child("fields").is_none_or(|fields| {
            fields.children_named("field").all(|field| {
                let name = field.text_of("name");
                yes(field, "replace") == Some(true)
                    && field
                        .text_of("rename")
                        .is_none_or(|rename| Some(rename) == name)
                    && matches!(field.text_of("type"), None | Some("String") | Some("None"))
            })
        }) {
            return Err(
                "row status script with field additions, renames or casts is not translated".into(),
            );
        }
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::HopRowStatus {
                cases: control.cases,
                otherwise: control.otherwise,
                string_fields: control.string_fields,
            },
            note: None,
        }]);
    }
    let (assignments, notes) = crate::js::translate(&script)?;
    for n in notes {
        note(n);
    }
    let mut columns = Vec::new();
    let mut casts = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let var = f.text_of("name").map(str::trim).unwrap_or("");
        if var.is_empty() {
            continue;
        }
        let out = f
            .text_of("rename")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or(var)
            .to_string();
        let replace = f.text_of("replace").map(str::trim) == Some("Y");
        let expr = match assignments.iter().find(|a| a.name == var) {
            Some(a) => Some(a.expr.clone()),
            // Not assigned and replacing a field: Hop leaves the field as
            // it is.
            None if replace => None,
            // Not assigned: the input field, under its new name.
            None if out != var => Some(format!("`{var}`")),
            // Declared and never set: Hop adds an empty column.
            None if script.contains(&format!("var {var}")) => {
                return Err(format!("`{var}` is declared and never set"));
            }
            None => None,
        };
        let mut expr = expr;
        let typed = f
            .text_of("type")
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "None");
        match typed {
            Some("String") => {
                expr = expr.map(|v| format!("hop_js('to_string', {v})"));
            }
            None => {}
            Some(t) => {
                // A JavaScript date keeps its time of day.
                let ty = if t == "Date" {
                    "timestamp".to_string()
                } else {
                    hop_type(t, f.text_of("length"), f.text_of("precision"))
                        .ok_or_else(|| format!("field `{out}`: type {t} is not supported"))?
                };
                casts.push((out.clone(), parse_type(&ty)?));
                match t {
                    // A script's number becomes an Integer by dropping its
                    // fraction; a field the script leaves alone is rounded.
                    "Integer" => {
                        let v = match expr {
                            Some(v) => format!("hop_js('to_integer', {v})"),
                            None => format!("round(to_number({}), 0)", column(&out)),
                        };
                        columns.push((out, v));
                        continue;
                    }
                    "Number" | "BigNumber" => {
                        expr = expr.map(|v| format!("hop_js('to_number', {v})"));
                    }
                    _ => {}
                }
            }
        }
        if let Some(expr) = expr {
            columns.push((out, expr));
        }
    }
    note("the JavaScript was translated into calc expressions; compare the results with `hoppin hop compare`".into());
    let mut v = vec![StepDef {
        name: s.name.clone(),
        kind: if columns.is_empty() {
            StepKind::Pass
        } else {
            StepKind::Calc { columns }
        },
        note: None,
    }];
    if !casts.is_empty() {
        v.push(StepDef {
            name: named(&s.name, "types"),
            kind: StepKind::Cast { columns: casts },
            note: None,
        });
    }
    Ok(v)
}
