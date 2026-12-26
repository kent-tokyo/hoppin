//! What each Talend component becomes.

use std::collections::BTreeMap;

use super::job::{Parameters, quote};
use super::{Column, Connection, Node, Parsed};

pub(super) struct Build<'a> {
    pub job: &'a Parsed,
    pub connections: &'a [Connection],
    pub notes: &'a mut Vec<String>,
    pub parameters: &'a mut Parameters,
}

/// The steps and hops of one subjob.
#[derive(Default)]
pub(super) struct Flow {
    steps: Vec<String>,
    hops: Vec<(String, String, &'static str)>,
}

impl Flow {
    pub fn step(&mut self, name: &str, ty: &str, settings: &[String]) {
        let mut out = format!("\n[[steps]]\nname = {}\ntype = \"{ty}\"\n", quote(name));
        for line in settings {
            out.push_str(line);
            out.push('\n');
        }
        self.steps.push(out);
    }

    pub fn hop(&mut self, from: &str, to: &str, when: &'static str) {
        self.hops.push((from.to_string(), to.to_string(), when));
    }

    pub fn toml(&self, name: &str, parameters: &Parameters) -> String {
        let mut body = self.steps.join("");
        for (from, to, when) in &self.hops {
            body.push_str(&format!(
                "\n[[hops]]\nfrom = {}\nto = {}\n",
                quote(from),
                quote(to)
            ));
            if !when.is_empty() {
                body.push_str(&format!("when = \"{when}\"\n"));
            }
        }
        format!(
            "format = 1\nname = {}\n{}{body}",
            quote(name),
            parameters.toml(&body)
        )
    }
}

/// Where a component's rows come from.
pub(super) struct Input<'a> {
    pub connection: &'a Connection,
    pub source: &'a Node,
    /// The step sending these rows and the route of the hop.
    pub step: String,
    pub when: &'static str,
}

impl Input<'_> {
    /// The columns of the rows on this connection.
    pub fn columns(&self) -> &[Column] {
        self.source
            .schemas
            .get(&self.connection.label)
            .map(Vec::as_slice)
            .unwrap_or_else(|| self.source.flow_schema())
    }
}

/// The step (and hop route) for each way out of a component, by
/// connection label or kind.
pub(super) type Outputs = BTreeMap<String, (String, &'static str)>;

pub(super) fn is_session(component: &str) -> bool {
    component.ends_with("Connection")
        || component.ends_with("Commit")
        || component.ends_with("Close")
        || component.ends_with("Rollback")
}

/// Components that are a subjob by themselves and become workflow actions.
pub(super) fn is_action(component: &str) -> bool {
    matches!(
        component,
        "tRunJob" | "tDie" | "tWarn" | "tMsgBox" | "tFileDelete" | "tFileCopy"
    ) || database_kind(component, "Row").is_some()
}

fn database_kind<'a>(component: &'a str, suffix: &str) -> Option<&'a str> {
    let kind = component.strip_prefix('t')?.strip_suffix(suffix)?;
    matches!(
        kind,
        "Mysql" | "Postgresql" | "Oracle" | "MSSql" | "MariaDB" | "SQLite" | "Snowflake"
    )
    .then_some(kind)
}

/// The workflow action keys for a component that stands alone.
pub(super) fn action(node: &Node, build: &mut Build) -> Result<String, Vec<String>> {
    let fail = |e: String| vec![format!("{} ({}): {e}", node.name, node.component)];
    match node.component.as_str() {
        "tRunJob" => {
            let job = node
                .value("PROCESS")
                .ok_or_else(|| fail("the child job is not named".into()))?;
            let job = job.rsplit('.').next().unwrap_or(job);
            let mut params = Vec::new();
            for row in node.rows("CONTEXTPARAMS") {
                let name = row.get("PARAM_NAME_COLUMN").copied().unwrap_or_default();
                let value = row.get("PARAM_VALUE_COLUMN").copied().unwrap_or_default();
                if name.is_empty() || crate::import::is_secret(name) {
                    return Err(fail(format!(
                        "the context value `{name}` passed to the child job is not converted"
                    )));
                }
                let value = super::expr::setting(value).map_err(fail)?;
                params.push((name.to_string(), value));
            }
            build.notes.push(format!(
                "{}: import the child job `{job}` too, into the same folder",
                node.name
            ));
            let mut keys = format!(
                "type = \"workflow\"\nfile = {}\n",
                quote(&format!("{job}.hoppin.toml"))
            );
            if !params.is_empty() {
                keys.push_str(&format!("params = {}\n", table(&params)));
            }
            Ok(keys)
        }
        "tDie" => {
            let message = node.text("MESSAGE").map_err(fail)?;
            Ok(format!("type = \"fail\"\nmessage = {}\n", quote(&message)))
        }
        "tWarn" => {
            let message = node.text("MESSAGE").map_err(fail)?;
            Ok(format!("type = \"log\"\ntext = {}\n", quote(&message)))
        }
        "tMsgBox" => {
            let message = node.text("MESSAGE").map_err(fail)?;
            build
                .notes
                .push(format!("{}: the message box becomes a log line", node.name));
            Ok(format!("type = \"log\"\ntext = {}\n", quote(&message)))
        }
        "tFileDelete" => {
            if node.flag("FOLDER") || node.flag("FOLDER_FILE") {
                return Err(fail("deleting a folder is not converted".into()));
            }
            let file = file_name(node, "FILENAME", build).map_err(fail)?;
            Ok(format!(
                "type = \"delete-files\"\nfiles = {}\n",
                quote(&file)
            ))
        }
        "tFileCopy" => {
            if node.flag("ENABLE_COPY_DIRECTORY") {
                return Err(fail("copying a folder is not converted".into()));
            }
            let file = file_name(node, "FILENAME", build).map_err(fail)?;
            let folder = file_name(node, "DESTINATION", build).map_err(fail)?;
            let ty = if node.flag("REMOVE_FILE") {
                "move-files"
            } else {
                "copy-files"
            };
            let mut keys = format!("type = \"{ty}\"\nfiles = {}\n", quote(&file));
            if node.flag("RENAME") {
                let name = node.text("DESTINATION_RENAME").map_err(fail)?;
                let to = format!("{}/{name}", folder.trim_end_matches('/'));
                keys.push_str(&format!("to = {}\nto-file = true\n", quote(&to)));
            } else {
                keys.push_str(&format!("to = {}\n", quote(&folder)));
            }
            if node.flag("REPLACE_FILE") {
                keys.push_str("overwrite = true\n");
            }
            Ok(keys)
        }
        other => {
            let kind = database_kind(other, "Row").ok_or_else(|| fail("not supported".into()))?;
            let url = connection_url(node, kind, build);
            let query = node.text("QUERY").map_err(fail)?;
            Ok(format!(
                "type = \"sql\"\nurl = {}\nsql = {}\n",
                quote(&url),
                quote(&query)
            ))
        }
    }
}

/// `${NAME_URL}` for the database a component uses; passwords are never
/// copied from the job.
fn connection_url(node: &Node, kind: &str, build: &mut Build) -> String {
    let session = node
        .flag("USE_EXISTING_CONNECTION")
        .then(|| node.value("CONNECTION"))
        .flatten()
        .and_then(|name| build.job.nodes.iter().find(|n| n.name == name));
    let database = session
        .unwrap_or(node)
        .value("DBNAME")
        .map(|v| v.trim_matches('"'))
        .filter(|v| !v.is_empty() && !v.starts_with("context."))
        .unwrap_or(kind);
    let stem: String = database
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim_matches('_');
    let name = if stem.is_empty() {
        "DB_URL".to_string()
    } else {
        format!("{stem}_URL")
    };
    build.parameters.0.entry(name.clone()).or_default();
    let note = format!("set {name} to the URL of the {kind} database; its login is not copied");
    if !build.notes.contains(&note) {
        build.notes.push(note);
    }
    format!("${{{name}}}")
}

/// Converts the components of one subjob, sources before targets.
pub(super) fn pipeline(group: &[&Node], build: &mut Build) -> Result<Flow, Vec<String>> {
    let mut flow = Flow::default();
    let mut problems = Vec::new();
    let mut outputs: BTreeMap<&str, Outputs> = BTreeMap::new();
    let data: Vec<&Connection> = build
        .connections
        .iter()
        .filter(|c| super::job_data(c))
        .collect();
    let mut pending: Vec<&Node> = group.to_vec();
    pending.sort_by_key(|n| n.start_order);
    let mut done: Vec<&str> = Vec::new();
    while !pending.is_empty() {
        let next = pending.iter().position(|n| {
            data.iter()
                .filter(|c| c.target == n.name)
                .all(|c| done.contains(&c.source.as_str()))
        });
        let Some(next) = next else {
            problems.push("the rows of the job form a loop".to_string());
            break;
        };
        let node = pending.remove(next);
        done.push(node.name.as_str());
        let mut inputs = Vec::new();
        for c in data.iter().filter(|c| c.target == node.name) {
            let Some(source) = group.iter().find(|n| n.name == c.source) else {
                continue;
            };
            let found = outputs
                .get(c.source.as_str())
                .and_then(|o| o.get(&c.label).or_else(|| o.get(&c.kind)));
            match found {
                Some((step, when)) => inputs.push(Input {
                    connection: c,
                    source,
                    step: step.clone(),
                    when,
                }),
                // The source failed: its problem is already listed.
                None if !outputs.contains_key(c.source.as_str()) => {}
                None => problems.push(format!(
                    "{} -> {}: the {} output of {} is not supported",
                    c.source, c.target, c.kind, source.component
                )),
            }
        }
        let connected = data.iter().filter(|c| c.target == node.name).count();
        if inputs.len() < connected {
            continue;
        }
        match component(node, &inputs, &mut flow, build) {
            Ok(o) => {
                outputs.insert(node.name.as_str(), o);
            }
            Err(e) => problems.push(format!("{} ({}): {e}", node.name, node.component)),
        }
    }
    if problems.is_empty() {
        Ok(flow)
    } else {
        Err(problems)
    }
}

fn one_out(step: &str) -> Outputs {
    BTreeMap::from([("FLOW".to_string(), (step.to_string(), ""))])
}

fn main_input<'a, 'b>(inputs: &'a [Input<'b>]) -> Result<&'a Input<'b>, String> {
    match inputs {
        [one] => Ok(one),
        [] => Err("no rows reach it".into()),
        _ => Err("more than one input is not supported".into()),
    }
}

/// A step fed by the component's only input.
fn after(
    flow: &mut Flow,
    inputs: &[Input],
    name: &str,
    ty: &str,
    settings: &[String],
) -> Result<(), String> {
    let input = main_input(inputs)?;
    flow.step(name, ty, settings);
    flow.hop(&input.step, name, input.when);
    Ok(())
}

pub(super) fn backtick(name: &str) -> Result<String, String> {
    if name.contains('`') {
        return Err(format!("the column name `{name}` holds a backquote"));
    }
    Ok(format!("`{name}`"))
}

pub(super) fn list(values: impl IntoIterator<Item = String>) -> String {
    let items: Vec<String> = values.into_iter().map(|v| quote(&v)).collect();
    format!("[{}]", items.join(", "))
}

pub(super) fn table(pairs: &[(String, String)]) -> String {
    let items: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{} = {}", quote(k), quote(v)))
        .collect();
    format!("{{ {} }}", items.join(", "))
}

/// Converts the columns of an input, which Hoppin reads as text, to their
/// Talend types. Returns the step the rows leave from.
fn typed(
    flow: &mut Flow,
    from: &str,
    columns: &[Column],
    notes: &mut Vec<String>,
) -> Result<String, String> {
    let mut casts = Vec::new();
    let mut dates = Vec::new();
    for c in columns {
        let ty = match c.ty.as_str() {
            "id_Integer" | "id_Long" | "id_Short" | "id_Byte" => "integer".to_string(),
            "id_Double" | "id_Float" => "float".to_string(),
            "id_Boolean" => "boolean".to_string(),
            "id_BigDecimal" => match (c.length, c.precision) {
                (Some(l), Some(p)) if l > 0 && p <= l && l <= 28 => format!("decimal({l},{p})"),
                _ => {
                    notes.push(format!(
                        "{}: a BigDecimal column without a length and precision stays as written",
                        c.name
                    ));
                    continue;
                }
            },
            "id_Date" => {
                let pattern = if c.pattern.is_empty() {
                    "dd-MM-yyyy"
                } else {
                    &c.pattern
                };
                check_pattern(pattern)?;
                dates.push((
                    c.name.clone(),
                    format!("to_date({}, '{pattern}')", backtick(&c.name)?),
                ));
                continue;
            }
            _ => continue,
        };
        casts.push((c.name.clone(), ty));
    }
    let mut last = from.to_string();
    if !casts.is_empty() {
        let name = format!("{from} (types)");
        flow.step(&name, "cast", &[format!("columns = {}", table(&casts))]);
        flow.hop(&last, &name, "");
        last = name;
    }
    if !dates.is_empty() {
        let name = format!("{from} (dates)");
        flow.step(&name, "calc", &[format!("columns = {}", table(&dates))]);
        flow.hop(&last, &name, "");
        last = name;
    }
    Ok(last)
}

fn check_pattern(pattern: &str) -> Result<(), String> {
    let mut rest = pattern.to_string();
    for part in ["yyyy", "yy", "MM", "dd", "HH", "mm", "ss", "SSS"] {
        rest = rest.replace(part, "");
    }
    if rest.chars().any(|c| c.is_ascii_alphabetic() || c == '\'') {
        return Err(format!("the date pattern `{pattern}` is not supported"));
    }
    Ok(())
}

/// Writes dates in their Talend pattern before a file output.
fn date_text(
    flow: &mut Flow,
    inputs: &[Input],
    name: &str,
    columns: &[Column],
) -> Result<Option<String>, String> {
    let mut formats = Vec::new();
    for c in columns.iter().filter(|c| c.ty == "id_Date") {
        let pattern = if c.pattern.is_empty() {
            "dd-MM-yyyy"
        } else {
            &c.pattern
        };
        check_pattern(pattern)?;
        formats.push((
            c.name.clone(),
            format!("format_date({}, '{pattern}')", backtick(&c.name)?),
        ));
    }
    if formats.is_empty() {
        return Ok(None);
    }
    let step = format!("{name} (dates)");
    after(
        flow,
        inputs,
        &step,
        "calc",
        &[format!("columns = {}", table(&formats))],
    )?;
    Ok(Some(step))
}

fn file_name(node: &Node, key: &str, build: &mut Build) -> Result<String, String> {
    let file = node.text(key)?.replace('\\', "/");
    if file.as_bytes().get(1) == Some(&b':') || file.starts_with('/') {
        build.notes.push(format!(
            "{}: the file path `{file}` is from the Talend machine; change it",
            node.name
        ));
    }
    Ok(file)
}

fn encoding(node: &Node) -> Option<String> {
    let name = node
        .value("ENCODING:ENCODING_TYPE")
        .or_else(|| node.value("ENCODING"))?
        .trim_matches('"')
        .to_ascii_lowercase();
    (!name.is_empty() && name != "custom").then_some(name)
}

fn rows_setting(node: &Node, key: &str) -> Result<u32, String> {
    match node.value(key).map(|v| v.trim_matches('"').trim()) {
        None | Some("") => Ok(0),
        Some(v) => v
            .parse()
            .map_err(|_| format!("{key} `{v}` is not a number")),
    }
}

fn refuse(node: &Node, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        if node.flag(key) {
            return Err(format!("the option {key} is not supported"));
        }
    }
    Ok(())
}

fn separator(node: &Node) -> Result<String, String> {
    let sep = node.text("FIELDSEPARATOR")?;
    if sep.len() != 1 {
        return Err(format!("the field separator `{sep}` is not one character"));
    }
    Ok(sep)
}

fn delimited_input(node: &Node, flow: &mut Flow, build: &mut Build) -> Result<Outputs, String> {
    refuse(node, &["UNCOMPRESS", "RANDOM", "SPLITRECORD"])?;
    if rows_setting(node, "FOOTER")? != 0
        || node
            .value("LIMIT")
            .is_some_and(|v| !v.trim_matches('"').is_empty())
    {
        return Err("a footer or row limit is not supported".into());
    }
    let columns = node.flow_schema();
    if columns.is_empty() {
        return Err("it has no schema".into());
    }
    let header = rows_setting(node, "HEADER")?;
    let mut settings = vec![
        format!("file = {}", quote(&file_name(node, "FILENAME", build)?)),
        format!("delimiter = {}", quote(&separator(node)?)),
        "header = false".to_string(),
    ];
    if header > 0 {
        settings.push(format!("skip-leading = {header}"));
    }
    if let Some(e) = encoding(node) {
        settings.push(format!("encoding = {}", quote(&e)));
    }
    if node.flag("CSV_OPTION") {
        settings.push(format!(
            "enclosure = {}",
            quote(&node.text("TEXT_ENCLOSURE").unwrap_or_else(|_| "\"".into()))
        ));
    } else {
        settings.push("enclosure = \"\"".to_string());
    }
    flow.step(&node.name, "csv-input", &settings);
    let names = format!("{} (names)", node.name);
    let positions: Vec<(String, String)> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| (format!("column_{}", i + 1), c.name.clone()))
        .collect();
    let pick = format!("{} (columns)", node.name);
    flow.step(
        &pick,
        "select",
        &[format!(
            "columns = {}",
            list(positions.iter().map(|p| p.0.clone()))
        )],
    );
    flow.hop(&node.name, &pick, "");
    flow.step(
        &names,
        "rename",
        &[format!("columns = {}", table(&positions))],
    );
    flow.hop(&pick, &names, "");
    let last = typed(flow, &names, columns, build.notes)?;
    let mut out = one_out(&last);
    // Talend rejects a line whose value does not fit its type. With one
    // conversion step, its error route carries the same lines.
    let types = columns.iter().any(|c| !c.is_text() && c.ty != "id_Date");
    let dates = columns.iter().any(|c| c.ty == "id_Date");
    if types != dates && last != names {
        if build
            .connections
            .iter()
            .any(|c| c.source == node.name && c.kind == "REJECT")
        {
            build.notes.push(format!(
                "{}: rejected rows carry error_step, error_column and error_reason instead of Talend's errorCode and errorMessage",
                node.name
            ));
        }
        out.insert("REJECT".to_string(), (last, "error"));
    }
    Ok(out)
}

fn excel_input(node: &Node, flow: &mut Flow, build: &mut Build) -> Result<Outputs, String> {
    let columns = node.flow_schema();
    let header = rows_setting(node, "HEADER")?;
    if header > 1 || rows_setting(node, "FOOTER")? != 0 || rows_setting(node, "FIRST_COLUMN")? > 1 {
        return Err("a footer, a first column or more than one header row is not supported".into());
    }
    if node
        .value("LIMIT")
        .is_some_and(|v| !v.trim_matches('"').is_empty())
    {
        return Err("a row limit is not supported".into());
    }
    let mut settings = vec![
        format!("file = {}", quote(&file_name(node, "FILENAME", build)?)),
        format!("header-row = {header}"),
        format!("columns = {}", list(columns.iter().map(|c| c.name.clone()))),
    ];
    let sheets = node.rows("SHEETLIST");
    if sheets.len() > 1 || node.flag("ALL_SHEETS") {
        return Err("reading several sheets is not supported".into());
    }
    if let Some(sheet) = sheets.first().and_then(|r| r.get("SHEETNAME")) {
        let sheet = super::expr::setting(sheet)?;
        settings.push(format!("sheet = {}", quote(&sheet)));
    }
    flow.step(&node.name, "excel-input", &settings);
    let last = typed(flow, &node.name, columns, build.notes)?;
    Ok(one_out(&last))
}

fn fixed_input(node: &Node, flow: &mut Flow, build: &mut Build) -> Result<Outputs, String> {
    let columns = node.flow_schema();
    let cell = |v: &str| match v {
        "" | "null" => Ok(String::new()),
        v => super::expr::setting(v),
    };
    let mut rows = Vec::new();
    if node.flag("USE_SINGLEMODE") {
        let mut values = BTreeMap::new();
        for row in node.rows("VALUES") {
            if let (Some(column), Some(value)) = (row.get("SCHEMA_COLUMN"), row.get("VALUE")) {
                values.insert(column.to_string(), value.to_string());
            }
        }
        let mut row = Vec::new();
        for c in columns {
            row.push(cell(values.get(&c.name).map_or("", String::as_str))?);
        }
        rows.push(list(row));
    } else if node.flag("USE_INTABLE") {
        for table_row in node.rows("INTABLE") {
            let mut row = Vec::new();
            for c in columns {
                row.push(cell(table_row.get(c.name.as_str()).copied().unwrap_or(""))?);
            }
            rows.push(list(row));
        }
    } else if node.flag("USE_INLINECONTENT") {
        let content = node.value("INLINECONTENT").unwrap_or_default();
        let end = node.text("ROWSEPARATOR")?;
        let sep = node.text("FIELDSEPARATOR")?;
        if end.is_empty() || sep.is_empty() {
            return Err("the inline content has no separators".into());
        }
        for line in content.split(end.as_str()) {
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            let mut fields: Vec<String> = line.split(sep.as_str()).map(str::to_string).collect();
            fields.resize(columns.len(), String::new());
            rows.push(list(fields));
        }
    } else {
        return Err("no values are set".into());
    }
    if rows.is_empty() {
        return Err("no values are set".into());
    }
    let repeat = rows_setting(node, "NB_ROWS")?.max(1);
    let mut settings = vec![
        format!("columns = {}", list(columns.iter().map(|c| c.name.clone()))),
        format!("rows = [{}]", rows.join(", ")),
    ];
    if repeat > 1 && node.flag("USE_SINGLEMODE") {
        settings.push(format!("repeat = {repeat}"));
    }
    flow.step(&node.name, "data-grid", &settings);
    let last = typed(flow, &node.name, columns, build.notes)?;
    Ok(one_out(&last))
}

fn delimited_output(
    node: &Node,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    refuse(node, &["APPEND", "SPLIT", "COMPRESS", "USESTREAM"])?;
    let dates = date_text(flow, inputs, &node.name, node.flow_schema())?;
    let mut settings = vec![
        format!("file = {}", quote(&file_name(node, "FILENAME", build)?)),
        format!("delimiter = {}", quote(&separator(node)?)),
    ];
    if !node.flag("INCLUDEHEADER") {
        settings.push("header = false".to_string());
    }
    if let Some(e) = encoding(node) {
        settings.push(format!("encoding = {}", quote(&e)));
    }
    if !node.flag("CSV_OPTION") {
        build.notes.push(format!(
            "{}: Talend writes values as they are; Hoppin quotes a value that holds the separator, a quote or a line break",
            node.name
        ));
    }
    if node.value("ROWSEPARATOR") == Some("\"\\r\\n\"") {
        settings.push("line-ending = \"crlf\"".to_string());
    }
    match dates {
        Some(step) => {
            flow.step(&node.name, "csv-output", &settings);
            flow.hop(&step, &node.name, "");
        }
        None => after(flow, inputs, &node.name, "csv-output", &settings)?,
    }
    Ok(Outputs::new())
}

fn excel_output(
    node: &Node,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    refuse(
        node,
        &[
            "APPEND_SHEET",
            "APPEND_FILE",
            "USE_SHARED_STRING_TABLE_STREAM",
            "USESTREAM",
        ],
    )?;
    if !node.flag("INCLUDEHEADER") {
        return Err("Hoppin always writes a header row in .xlsx".into());
    }
    let file = file_name(node, "FILENAME", build)?;
    if !file.to_ascii_lowercase().ends_with(".xlsx") {
        return Err("only .xlsx output is supported".into());
    }
    build.notes.push(format!(
        "{}: the sheet name and cell styles are not converted",
        node.name
    ));
    after(
        flow,
        inputs,
        &node.name,
        "excel-output",
        &[format!("file = {}", quote(&file))],
    )?;
    Ok(Outputs::new())
}

fn database_input(
    node: &Node,
    kind: &str,
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    let url = connection_url(node, kind, build);
    let query = node.text("QUERY")?;
    flow.step(
        &node.name,
        "db-input",
        &[
            format!("url = {}", quote(&url)),
            format!("query = {}", quote(&query)),
        ],
    );
    build.notes.push(format!(
        "{}: check the SQL and the column types against the database",
        node.name
    ));
    Ok(one_out(&node.name))
}

fn database_output(
    node: &Node,
    kind: &str,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    let url = connection_url(node, kind, build);
    let table_name = node.text("TABLE")?;
    let mut settings = vec![
        format!("url = {}", quote(&url)),
        format!("table = {}", quote(&table_name)),
    ];
    match node.value("TABLE_ACTION") {
        None | Some("NONE") => {}
        Some("CLEAR" | "TRUNCATE") => settings.push("truncate = true".to_string()),
        Some(other) => return Err(format!("the table action {other} is not supported")),
    }
    let keys: Vec<String> = node
        .flow_schema()
        .iter()
        .filter(|c| c.key)
        .map(|c| c.name.clone())
        .collect();
    let mode = match node.value("DATA_ACTION") {
        None | Some("INSERT") => None,
        Some("UPDATE") => Some("update"),
        Some("DELETE") => Some("delete"),
        Some("INSERT_OR_UPDATE" | "UPDATE_OR_INSERT") => Some("upsert"),
        Some(other) => return Err(format!("the data action {other} is not supported")),
    };
    if let Some(mode) = mode {
        if keys.is_empty() {
            return Err("no key column is marked in the schema".into());
        }
        settings.push(format!("mode = \"{mode}\""));
        settings.push(format!("keys = {}", list(keys)));
    }
    build.notes.push(format!(
        "{}: Hoppin writes all rows in one transaction at the end, not in Talend's commit batches",
        node.name
    ));
    after(flow, inputs, &node.name, "db-output", &settings)?;
    Ok(Outputs::new())
}

fn literal(raw: &str, text: bool) -> Result<String, String> {
    let value = super::expr::setting(raw)?;
    if value.contains("${") {
        return Ok(format!("'{value}'"));
    }
    if text || raw.trim().starts_with('"') {
        return Ok(format!("'{}'", value.replace('\'', "''")));
    }
    value
        .trim_end_matches(['l', 'L', 'd', 'f'])
        .parse::<f64>()
        .map_err(|_| format!("`{raw}` is not a number"))?;
    Ok(value.trim_end_matches(['l', 'L', 'd', 'f']).to_string())
}

fn filter_row(node: &Node, inputs: &[Input], flow: &mut Flow) -> Result<Outputs, String> {
    if node.flag("USE_ADVANCED") {
        return Err("the advanced (Java) condition is not supported".into());
    }
    let input = main_input(inputs)?;
    let joiner = match node.value("LOGICAL_OP") {
        None | Some("&&") => " and ",
        Some("||") => " or ",
        Some(other) => return Err(format!("the operator {other} is not supported")),
    };
    let mut parts = Vec::new();
    for row in node.rows("CONDITIONS") {
        let name = row.get("INPUT_COLUMN").copied().unwrap_or_default();
        if row.get("FUNCTION").is_some_and(|f| !f.is_empty()) {
            return Err("conditions with a function are not supported".into());
        }
        let text = input
            .columns()
            .iter()
            .find(|c| c.name == name)
            .is_none_or(Column::is_text);
        let value = row.get("RVALUE").copied().unwrap_or_default();
        let column = backtick(name)?;
        if value == "null" {
            parts.push(match row.get("OPERATOR").copied() {
                Some("==") => format!("{column} is null"),
                Some("!=") => format!("{column} is not null"),
                _ => return Err("comparing with null needs == or !=".into()),
            });
            continue;
        }
        let value = literal(value, text)?;
        parts.push(match row.get("OPERATOR").copied() {
            Some("==") => format!("{column} = {value}"),
            Some("!=") => format!("({column} != {value} or {column} is null)"),
            Some(op @ (">" | "<" | ">=" | "<=")) => format!("{column} {op} {value}"),
            Some("CONTAINS") => format!("{column} contains {value}"),
            other => return Err(format!("the operator {other:?} is not supported")),
        });
    }
    if parts.is_empty() {
        return Err("it has no conditions".into());
    }
    flow.step(
        &node.name,
        "filter",
        &[format!("condition = {}", quote(&parts.join(joiner)))],
    );
    flow.hop(&input.step, &node.name, input.when);
    Ok(BTreeMap::from([
        ("FILTER".to_string(), (node.name.clone(), "")),
        ("FLOW".to_string(), (node.name.clone(), "")),
        ("REJECT".to_string(), (node.name.clone(), "false")),
    ]))
}

fn sort_row(node: &Node, inputs: &[Input], flow: &mut Flow) -> Result<Outputs, String> {
    let input = main_input(inputs)?;
    let mut columns = Vec::new();
    for row in node.rows("CRITERIA") {
        let name = row.get("COLNAME").copied().unwrap_or_default();
        let numeric = row.get("SORT").copied() == Some("num");
        let text = input
            .columns()
            .iter()
            .find(|c| c.name == name)
            .is_none_or(Column::is_text);
        if numeric && text {
            return Err("a number sort of a text column is not supported".into());
        }
        if row.get("SORT").copied() == Some("alpha") && !text {
            return Err("an alphabetical sort of a number or date column is not supported".into());
        }
        let desc = row.get("ORDER").copied() == Some("desc");
        columns.push(if desc {
            format!("{name} desc")
        } else {
            name.to_string()
        });
    }
    if columns.is_empty() {
        return Err("it has no sort columns".into());
    }
    after(
        flow,
        inputs,
        &node.name,
        "sort",
        &[format!("columns = {}", list(columns))],
    )?;
    Ok(one_out(&node.name))
}

fn aggregate_row(node: &Node, inputs: &[Input], flow: &mut Flow) -> Result<Outputs, String> {
    let mut group = Vec::new();
    let mut renames = Vec::new();
    for row in node.rows("GROUPBYS") {
        let input = row.get("INPUT_COLUMN").copied().unwrap_or_default();
        let output = row.get("OUTPUT_COLUMN").copied().unwrap_or_default();
        group.push(input.to_string());
        if input != output {
            renames.push((input.to_string(), output.to_string()));
        }
    }
    let mut aggregates = Vec::new();
    for row in node.rows("OPERATIONS") {
        let input = backtick(row.get("INPUT_COLUMN").copied().unwrap_or_default())?;
        let output = row.get("OUTPUT_COLUMN").copied().unwrap_or_default();
        let function = row.get("FUNCTION").copied().unwrap_or_default();
        let ignore_null = row.get("IGNORE_NULL").copied() != Some("false");
        let formula = match function {
            "sum" | "min" | "max" | "avg" | "first" | "last" => format!("{function}({input})"),
            "count" if ignore_null => format!("count({input})"),
            "count" => "count()".to_string(),
            "distinct" => format!("count_distinct({input})"),
            other => return Err(format!("the aggregate {other} is not supported")),
        };
        aggregates.push((output.to_string(), formula));
    }
    let mut settings = Vec::new();
    if !group.is_empty() {
        settings.push(format!("group = {}", list(group)));
    }
    settings.push(format!("aggregates = {}", table(&aggregates)));
    after(flow, inputs, &node.name, "group-by", &settings)?;
    let mut last = node.name.clone();
    if !renames.is_empty() {
        let name = format!("{} (names)", node.name);
        flow.step(&name, "rename", &[format!("columns = {}", table(&renames))]);
        flow.hop(&last, &name, "");
        last = name;
    }
    Ok(one_out(&last))
}

fn unique_row(node: &Node, inputs: &[Input], flow: &mut Flow) -> Result<Outputs, String> {
    let mut columns = Vec::new();
    for row in node.rows("UNIQUE_KEY") {
        if row.get("KEY_ATTRIBUTE").copied() == Some("true") {
            if row.get("CASE_SENSITIVE").copied() == Some("false") {
                return Err("ignoring letter case is not supported".into());
            }
            columns.push(
                row.get("SCHEMA_COLUMN")
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
            );
        }
    }
    if columns.is_empty() {
        return Err("no key column is chosen".into());
    }
    after(
        flow,
        inputs,
        &node.name,
        "unique",
        &[format!("columns = {}", list(columns))],
    )?;
    Ok(BTreeMap::from([
        ("UNIQUE".to_string(), (node.name.clone(), "")),
        ("FLOW".to_string(), (node.name.clone(), "")),
    ]))
}

fn join_row(
    node: &Node,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    let main = inputs.iter().find(|i| !i.connection.lookup);
    let lookup = inputs.iter().find(|i| i.connection.lookup);
    let (Some(main), Some(lookup)) = (main, lookup) else {
        return Err("it needs a main and a lookup input".into());
    };
    let mut keys = Vec::new();
    for row in node.rows("JOIN_KEY") {
        keys.push((
            row.get("LEFT_COLUMN")
                .copied()
                .unwrap_or_default()
                .to_string(),
            row.get("RIGHT_COLUMN")
                .copied()
                .unwrap_or_default()
                .to_string(),
        ));
    }
    if keys.is_empty() {
        return Err("it has no join keys".into());
    }
    let mut values = Vec::new();
    if node.flag("USE_LOOKUP_COLS") {
        for row in node.rows("LOOKUP_COLS") {
            values.push((
                row.get("LOOKUP_COLUMN")
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
                row.get("OUTPUT_COLUMN")
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
            ));
        }
    }
    let inner = node.flag("USE_INNER_JOIN");
    let marker = format!("{} matched", node.name);
    if inner {
        let key = lookup
            .columns()
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| keys[0].1.clone());
        values.push((key, marker.clone()));
    }
    flow.step(
        &node.name,
        "lookup",
        &[
            format!("from = {}", quote(&lookup.step)),
            format!("keys = {}", table(&keys)),
            format!("values = {}", table(&values)),
        ],
    );
    flow.hop(&main.step, &node.name, main.when);
    flow.hop(&lookup.step, &node.name, lookup.when);
    let mut last = node.name.clone();
    if inner {
        let filter = format!("{} (inner)", node.name);
        flow.step(
            &filter,
            "filter",
            &[format!(
                "condition = {}",
                quote(&format!("`{marker}` is not null"))
            )],
        );
        flow.hop(&last, &filter, "");
        let remove = format!("{} (columns)", node.name);
        flow.step(
            &remove,
            "remove",
            &[format!("columns = {}", list([marker]))],
        );
        flow.hop(&filter, &remove, "");
        last = remove;
    }
    build.notes.push(format!(
        "{}: a lookup key found twice takes the last row, as in Talend; check this",
        node.name
    ));
    Ok(BTreeMap::from([("FLOW".to_string(), (last, ""))]))
}

fn component(
    node: &Node,
    inputs: &[Input],
    flow: &mut Flow,
    build: &mut Build,
) -> Result<Outputs, String> {
    let kind = node.component.as_str();
    if let Some(db) = database_kind(kind, "Input") {
        return database_input(node, db, flow, build);
    }
    if let Some(db) = database_kind(kind, "Output") {
        return database_output(node, db, inputs, flow, build);
    }
    match kind {
        "tFileInputDelimited" => delimited_input(node, flow, build),
        "tFileInputExcel" => excel_input(node, flow, build),
        "tFixedFlowInput" => fixed_input(node, flow, build),
        "tFileOutputDelimited" => delimited_output(node, inputs, flow, build),
        "tFileOutputExcel" => excel_output(node, inputs, flow, build),
        "tFilterRow" => filter_row(node, inputs, flow),
        "tSortRow" => sort_row(node, inputs, flow),
        "tAggregateRow" => aggregate_row(node, inputs, flow),
        "tUniqRow" => unique_row(node, inputs, flow),
        "tJoin" => join_row(node, inputs, flow, build),
        "tMap" => super::tmap::tmap(node, inputs, flow, build),
        "tFilterColumns" => {
            let columns = list(node.flow_schema().iter().map(|c| c.name.clone()));
            after(
                flow,
                inputs,
                &node.name,
                "select",
                &[format!("columns = {columns}")],
            )?;
            Ok(one_out(&node.name))
        }
        "tMsgBox" => {
            after(flow, inputs, &node.name, "log", &[])?;
            Ok(one_out(&node.name))
        }
        "tLogRow" => {
            after(flow, inputs, &node.name, "log", &[])?;
            Ok(one_out(&node.name))
        }
        "tReplicate" => {
            after(flow, inputs, &node.name, "pass", &[])?;
            let mut out = one_out(&node.name);
            for c in build.connections.iter().filter(|c| c.source == node.name) {
                out.insert(c.label.clone(), (node.name.clone(), ""));
            }
            Ok(out)
        }
        "tUnite" => {
            if inputs.is_empty() {
                return Err("no rows reach it".into());
            }
            flow.step(&node.name, "pass", &[]);
            for i in inputs {
                flow.hop(&i.step, &node.name, i.when);
            }
            build.notes.push(format!(
                "{}: rows are merged as they arrive; add a sort if order matters",
                node.name
            ));
            Ok(one_out(&node.name))
        }
        _ => Err("this component is not supported yet".into()),
    }
}
