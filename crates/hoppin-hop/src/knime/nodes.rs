//! What each KNIME node becomes.

use std::collections::BTreeMap;

mod rules;

use super::{Config, KnimeWorkflow, Node, Workflow};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Type {
    Text,
    Integer,
    Float,
    Boolean,
    Other,
}

fn java_type(name: &str) -> Type {
    // Old nodes write `STRING`, `INTEGER` and so on.
    match name
        .rsplit('.')
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
        .as_str()
    {
        "string" | "stringcell" => Type::Text,
        "int" | "integer" | "long" | "intcell" | "longcell" => Type::Integer,
        "double" | "doublecell" => Type::Float,
        "boolean" | "booleancell" => Type::Boolean,
        _ => Type::Other,
    }
}

/// The columns of a node's output, when they are known.
type Schema = Option<Vec<(String, Type)>>;

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list<S: AsRef<str>>(values: &[S]) -> String {
    let items: Vec<String> = values.iter().map(|v| quote(v.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

fn table(pairs: &[(String, String)]) -> String {
    let items: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{} = {}", quote(k), quote(v)))
        .collect();
    format!("{{ {} }}", items.join(", "))
}

fn backtick(name: &str) -> Result<String, String> {
    if name.contains('`') {
        return Err(format!("the column name `{name}` holds a backquote"));
    }
    Ok(format!("`{name}`"))
}

#[derive(Default)]
struct Pipeline {
    steps: String,
    hops: String,
    notes: Vec<String>,
}

impl Pipeline {
    fn step(&mut self, name: &str, ty: &str, settings: &[String]) {
        self.steps.push_str(&format!(
            "\n[[steps]]\nname = {}\ntype = \"{ty}\"\n",
            quote(name)
        ));
        for line in settings {
            self.steps.push_str(line);
            self.steps.push('\n');
        }
    }

    fn hop(&mut self, from: &str, to: &str) {
        self.hops.push_str(&format!(
            "\n[[hops]]\nfrom = {}\nto = {}\n",
            quote(from),
            quote(to)
        ));
    }

    /// A step reading the rows of `from`.
    fn after(&mut self, from: &str, name: &str, ty: &str, settings: &[String]) -> String {
        self.step(name, ty, settings);
        self.hop(from, name);
        name.to_string()
    }
}

struct Input {
    step: String,
    schema: Schema,
}

type Output = (Option<String>, Schema);

/// The path of a file chooser, with workflow-relative paths made relative to
/// the folder of the pipeline, which is the workflow folder.
fn file_path(node: &Node, chooser: Config, out: &mut Pipeline) -> Result<String, String> {
    if chooser
        .value("filter_mode.filter_mode")
        .or_else(|| chooser.value("filterMode"))
        .is_some_and(|m| m != "FILE")
    {
        return Err("reading a folder of files is not converted".into());
    }
    let path = chooser.at("path").ok_or("no file is chosen")?;
    let text = path
        .value("path")
        .filter(|p| !p.is_empty())
        .ok_or("no file is chosen")?
        .replace('\\', "/");
    let system = path.value("file_system_type").unwrap_or_default();
    let specifier = path.value("file_system_specifier").unwrap_or_default();
    match (system.as_str(), specifier.as_str()) {
        ("LOCAL", _) => {
            out.notes.push(format!(
                "{}: the file path `{text}` is from the KNIME machine; change it",
                node.name
            ));
            Ok(text)
        }
        ("RELATIVE", "knime.workflow") => Ok(format!("${{HOPPIN_DIR}}/{text}")),
        ("RELATIVE", "knime.workflow.data") => Ok(format!("${{HOPPIN_DIR}}/data/{text}")),
        _ => Err(format!(
            "the file system {system} {specifier} is not converted"
        )),
    }
}

/// The path of an old node's URL or file name.
fn url_path(node: &Node, url: &str, out: &mut Pipeline) -> Result<String, String> {
    let url = url.replace('\\', "/");
    if let Some(rest) = url.strip_prefix("knime://knime.workflow/") {
        return Ok(format!("${{HOPPIN_DIR}}/{}", rest.replace("%20", " ")));
    }
    if url.starts_with("knime:") || url.starts_with("http") {
        return Err(format!("the location `{url}` is not converted"));
    }
    let path = url
        .strip_prefix("file:")
        .unwrap_or(&url)
        .replace("%20", " ");
    out.notes.push(format!(
        "{}: the file path `{path}` is from the KNIME machine; change it",
        node.name
    ));
    Ok(path)
}

/// The first setting with this key anywhere below `config`.
fn find(config: Config, key: &str) -> Option<String> {
    config.value(key).or_else(|| {
        config
            .children()
            .filter(|c| !c.key().starts_with("table_spec") && c.key() != "transformationParameters")
            .find_map(|c| find(c, key))
    })
}

fn either(config: Config, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| find(config, k))
}

/// One column of a reader's stored table specification.
struct SpecColumn {
    name: String,
    rename: String,
    include: bool,
    ty: Type,
}

fn spec(model: Config) -> Result<Vec<SpecColumn>, String> {
    let mut columns = Vec::new();
    let numbered = |c: Config| c.key().parse::<usize>().ok();
    if let Some(all) = model.at("transformationParameters.columnTransformation") {
        for c in all.children().filter(|c| numbered(*c).is_some()) {
            let Some(name) = c.value("columnName") else {
                continue;
            };
            columns.push(SpecColumn {
                rename: c.value("columnRename").unwrap_or_else(|| name.clone()),
                include: c.value("includeInOutput").as_deref() != Some("false"),
                ty: java_type(&c.value("productionPath._producer_dst").unwrap_or_default()),
                name,
            });
        }
    } else if let Some(all) = model.at("table_spec_config_Internals.table_transformation.columns") {
        let mut numbered_columns: Vec<(usize, Config)> = all
            .children()
            .filter_map(|c| Some((c.value("position")?.parse().ok()?, c)))
            .collect();
        numbered_columns.sort_by_key(|c| c.0);
        for (_, c) in numbered_columns {
            let name = c
                .value("external_spec.name")
                .ok_or("a column of the reader has no name")?;
            columns.push(SpecColumn {
                rename: c.value("name").unwrap_or_else(|| name.clone()),
                include: c.value("keep").as_deref() != Some("false"),
                ty: java_type(
                    &c.value("production_path._converter_src")
                        .unwrap_or_default(),
                ),
                name,
            });
        }
    }
    if columns.is_empty() {
        return Err("the node holds no column list; open and save it in KNIME".into());
    }
    Ok(columns)
}

/// Selects, renames and types the columns of a reader.
fn shape(
    node: &Node,
    from: String,
    columns: &[SpecColumn],
    positional: bool,
    out: &mut Pipeline,
) -> Output {
    let source = |i: usize, c: &SpecColumn| {
        if positional {
            format!("column_{}", i + 1)
        } else {
            c.name.clone()
        }
    };
    let mut last = from;
    let kept: Vec<String> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.include)
        .map(|(i, c)| source(i, c))
        .collect();
    let name = format!("{} (columns)", node.name);
    last = out.after(
        &last,
        &name,
        "select",
        &[format!("columns = {}", list(&kept))],
    );
    let renames: Vec<(String, String)> = columns
        .iter()
        .enumerate()
        .filter(|(i, c)| c.include && source(*i, c) != c.rename)
        .map(|(i, c)| (source(i, c), c.rename.clone()))
        .collect();
    if !renames.is_empty() {
        let name = format!("{} (names)", node.name);
        last = out.after(
            &last,
            &name,
            "rename",
            &[format!("columns = {}", table(&renames))],
        );
    }
    let casts: Vec<(String, String)> = columns
        .iter()
        .filter(|c| c.include)
        .filter_map(|c| {
            let ty = match c.ty {
                Type::Integer => "integer",
                Type::Float => "float",
                Type::Boolean => "boolean",
                Type::Text | Type::Other => return None,
            };
            Some((c.rename.clone(), ty.to_string()))
        })
        .collect();
    if !casts.is_empty() {
        let name = format!("{} (types)", node.name);
        last = out.after(
            &last,
            &name,
            "cast",
            &[format!("columns = {}", table(&casts))],
        );
    }
    let schema = columns
        .iter()
        .filter(|c| c.include)
        .map(|c| (c.rename.clone(), c.ty))
        .collect();
    (Some(last), Some(schema))
}

fn number(config: Config, keys: &[&str]) -> i64 {
    either(config, keys)
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn csv_reader(node: &Node, model: Config, out: &mut Pipeline) -> Result<Output, String> {
    let chooser = model
        .at("csvReaderParameters.multiFileSelectionParams.source")
        .or_else(|| model.at("settings.file_selection"))
        .ok_or("no file is chosen")?;
    let file = file_path(node, chooser, out)?;
    if number(model, &["skipFirstDataRows", "skip_data_rows"]) != 0
        || either(
            model,
            &["maximumNumberOfRows_is_present", "limit_data_rows"],
        )
        .as_deref()
            == Some("true")
    {
        return Err("skipping data rows or limiting rows is not converted".into());
    }
    let header = either(
        model,
        &[
            "firstRowContainsColumnNames",
            "has_column_header",
            "hasColHeader",
        ],
    )
    .as_deref()
        != Some("false");
    if either(
        model,
        &["firstColumnContainsRowIds", "has_row_id", "hasRowHeader"],
    )
    .as_deref()
        == Some("true")
    {
        return Err("a first column of row IDs is not converted".into());
    }
    let delimiter = either(model, &["columnDelimiter", "column_delimiter"])
        .ok_or("the column delimiter is not set")?;
    let delimiter = if delimiter == "\\t" {
        "\t".to_string()
    } else {
        delimiter
    };
    if delimiter.chars().count() != 1 {
        return Err("the column delimiter is not one character".into());
    }
    let quoting = either(model, &["quoteCharacter", "quote_char"]).unwrap_or_else(|| "\"".into());
    let skip = number(model, &["skipFirstLines", "skip_lines"]);
    let mut settings = vec![
        format!("file = {}", quote(&file)),
        format!("delimiter = {}", quote(&delimiter)),
        format!("header = {header}"),
        format!(
            "enclosure = {}",
            quote(if quoting == "\0" { "" } else { &quoting })
        ),
    ];
    if skip > 0 {
        settings.push(format!("skip-leading = {skip}"));
    }
    if let Some(encoding) = either(model, &["fileEncoding", "character_set", "charset"])
        && !encoding.is_empty()
    {
        settings.push(format!(
            "encoding = {}",
            quote(&encoding.replace('_', "-").to_ascii_lowercase())
        ));
    }
    out.step(&node.name, "csv-input", &settings);
    let columns = spec(model)?;
    Ok(shape(node, node.name.clone(), &columns, !header, out))
}

fn excel_reader(node: &Node, model: Config, out: &mut Pipeline) -> Result<Output, String> {
    let settings_at = model.at("settings").ok_or("it has no settings")?;
    let chooser = settings_at
        .at("file_selection")
        .ok_or("no file is chosen")?;
    let file = file_path(node, chooser, out)?;
    if settings_at
        .value("sheet_area")
        .is_some_and(|v| v != "ENTIRE")
    {
        return Err("reading part of a sheet is not converted".into());
    }
    let header = settings_at.flag("table_contains_column_names");
    if !header {
        return Err("a sheet without a header row is not converted".into());
    }
    let mut settings = vec![
        format!("file = {}", quote(&file)),
        format!(
            "header-row = {}",
            number(settings_at, &["column_names_row_number"]).max(1)
        ),
    ];
    match settings_at.value("sheet_selection").as_deref() {
        None | Some("FIRST") => {}
        Some("NAME") => settings.push(format!(
            "sheet = {}",
            quote(&settings_at.value("sheet_name").unwrap_or_default())
        )),
        Some(other) => return Err(format!("choosing a sheet by {other} is not converted")),
    }
    let columns = spec(model)?;
    out.step(&node.name, "excel-input", &settings);
    out.notes.push(format!(
        "{}: KNIME leaves out hidden rows and empty rows; check them",
        node.name
    ));
    Ok(shape(node, node.name.clone(), &columns, false, out))
}

fn csv_writer(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let settings_at = model.at("settings");
    let (file, delimiter, header, row_header) = match settings_at {
        Some(s) => (
            file_path(
                node,
                s.at("file_chooser_settings").ok_or("no file is chosen")?,
                out,
            )?,
            s.value("column_delimiter").unwrap_or_else(|| ",".into()),
            s.flag("write_column_header"),
            s.flag("write_row_header"),
        ),
        None => (
            url_path(
                node,
                &model.value("filename").ok_or("no file is chosen")?,
                out,
            )?,
            model.value("colSeparator").unwrap_or_else(|| ",".into()),
            model.flag("writeColHeader"),
            model.flag("writeRowHeader"),
        ),
    };
    if row_header {
        return Err("writing KNIME's row IDs is not converted".into());
    }
    if either(model, &["if_path_exists", "fileOverwritePolicy"])
        .is_some_and(|v| v.eq_ignore_ascii_case("append"))
    {
        return Err("appending to a file is not converted".into());
    }
    if delimiter.chars().count() != 1 {
        return Err("the column delimiter is not one character".into());
    }
    let mut settings = vec![
        format!("file = {}", quote(&file)),
        format!("delimiter = {}", quote(&delimiter)),
    ];
    if !header {
        settings.push("header = false".into());
    }
    out.notes.push(format!(
        "{}: KNIME quotes text values; Hoppin quotes only where needed",
        node.name
    ));
    out.after(&input.step, &node.name, "csv-output", &settings);
    Ok((None, None))
}

fn excel_writer(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let chooser = model.at("file_selection").ok_or("no file is chosen")?;
    let file = file_path(node, chooser, out)?;
    if !file.to_ascii_lowercase().ends_with(".xlsx")
        || model.value("if_path_exists").as_deref() == Some("append")
    {
        return Err("only writing a new .xlsx file is converted".into());
    }
    if model.array("sheet_names").len() > 1 {
        return Err("writing several sheets is not converted".into());
    }
    if model.flag("write_row_key") || !model.flag("write_column_header") {
        return Err("writing row IDs or no header is not converted".into());
    }
    out.after(
        &input.step,
        &node.name,
        "excel-output",
        &[format!("file = {}", quote(&file))],
    );
    Ok((None, None))
}

fn table_creator(node: &Node, model: Config, out: &mut Pipeline) -> Result<Output, String> {
    let mut columns = Vec::new();
    if let Some(all) = model.at("columnProperties") {
        let mut indexed: Vec<(usize, Config)> = all
            .children()
            .filter_map(|c| Some((c.key().parse().ok()?, c)))
            .collect();
        indexed.sort_by_key(|c| c.0);
        for (_, c) in indexed {
            if c.flag("SkipThisColumn") {
                return Err("a skipped column is not converted".into());
            }
            columns.push((
                c.value("ColumnName").ok_or("a column has no name")?,
                java_type(&c.value("ColumnClass.cell_class").unwrap_or_default()),
            ));
        }
    }
    if columns.is_empty() {
        return Err("it has no columns".into());
    }
    let numbers = |key: &str| -> Vec<usize> {
        model
            .array(key)
            .iter()
            .filter_map(|v| v.parse().ok())
            .collect()
    };
    let (rows, cols, values) = (
        numbers("rowIndices"),
        numbers("columnIndices"),
        model.array("values"),
    );
    let count = rows.iter().max().map_or(0, |m| m + 1);
    if count == 0 || count > 10_000 {
        return Err("it has no rows, or too many".into());
    }
    let mut grid = vec![vec![String::new(); columns.len()]; count];
    for ((r, c), v) in rows.into_iter().zip(cols).zip(values) {
        if let Some(cell) = grid.get_mut(r).and_then(|row| row.get_mut(c)) {
            *cell = v;
        }
    }
    let names: Vec<&str> = columns.iter().map(|c| c.0.as_str()).collect();
    let rows: Vec<String> = grid.iter().map(|r| list(r)).collect();
    out.step(
        &node.name,
        "data-grid",
        &[
            format!("columns = {}", list(&names)),
            format!("rows = [{}]", rows.join(", ")),
        ],
    );
    let spec: Vec<SpecColumn> = columns
        .iter()
        .map(|(name, ty)| SpecColumn {
            name: name.clone(),
            rename: name.clone(),
            include: true,
            ty: *ty,
        })
        .collect();
    Ok(shape(node, node.name.clone(), &spec, false, out))
}

fn column_filter(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let filter = model.at("column-filter").ok_or("it has no filter")?;
    if filter.value("filter-type").is_some_and(|t| t != "STANDARD") {
        return Err("filtering columns by name pattern or type is not converted".into());
    }
    let included = filter.array("included_names");
    let excluded = filter.array("excluded_names");
    let (ty, columns) = if filter.value("enforce_option").as_deref() == Some("EnforceExclusion") {
        ("remove", excluded.clone())
    } else {
        ("select", included)
    };
    let schema = input.schema.map(|s| {
        s.into_iter()
            .filter(|(n, _)| {
                if ty == "remove" {
                    !columns.contains(n)
                } else {
                    columns.contains(n)
                }
            })
            .collect()
    });
    if columns.is_empty() {
        return Ok((Some(input.step), schema));
    }
    let step = out.after(
        &input.step,
        &node.name,
        ty,
        &[format!("columns = {}", list(&columns))],
    );
    Ok((Some(step), schema))
}

fn literal(value: &str, ty: Type) -> Result<String, String> {
    match ty {
        Type::Integer | Type::Float => {
            value
                .parse::<f64>()
                .map_err(|_| format!("`{value}` is not a number"))?;
            Ok(value.to_string())
        }
        Type::Text => Ok(format!("'{}'", value.replace('\'', "''"))),
        _ => Err("comparing this column type is not converted".into()),
    }
}

fn column_type(schema: &Schema, name: &str) -> Result<Type, String> {
    schema
        .as_ref()
        .and_then(|s| s.iter().find(|c| c.0 == name))
        .map(|c| c.1)
        .ok_or_else(|| format!("the type of the column `{name}` is not known"))
}

fn row_condition(model: Config, schema: &Schema) -> Result<(String, bool), String> {
    if let Some(old) = model.at("rowFilter") {
        let kind = old.value("RowFilter_TypeID").unwrap_or_default();
        let name = old.value("ColumnName").unwrap_or_default();
        let column = backtick(&name)?;
        let include = old.flag("include");
        let condition = match kind.as_str() {
            "MissingVal_RowFilter" => format!("{column} is null"),
            "StringComp_RowFilter" => {
                if old.flag("hasWildCards") || old.flag("isRegExpr") {
                    return Err("wildcard and regular expression filters are not converted".into());
                }
                if !old.flag("CaseSensitive") {
                    return Err("ignoring letter case is not converted".into());
                }
                let ty = column_type(schema, &name)?;
                let value = old.value("Pattern").unwrap_or_default();
                format!("{column} = {}", literal(&value, ty)?)
            }
            "RangeVal_RowFilter" => {
                let ty = column_type(schema, &name)?;
                let mut parts = Vec::new();
                for (key, op) in [("lowerBound", ">="), ("upperBound", "<=")] {
                    let Some(bound) = old.at(key) else { continue };
                    let value = bound
                        .children()
                        .find_map(|c| c.children().next().and_then(|v| v.entry_value()));
                    if let Some(value) = value {
                        parts.push(format!("{column} {op} {}", literal(&value, ty)?));
                    }
                }
                if parts.is_empty() {
                    return Err("the range has no bounds".into());
                }
                parts.join(" and ")
            }
            other => return Err(format!("the filter {other} is not converted")),
        };
        return Ok((condition, include));
    }
    let predicates = model.at("predicates").ok_or("it has no conditions")?;
    let joiner = match model.value("matchCriteria").as_deref() {
        None | Some("AND") => " and ",
        Some("OR") => " or ",
        Some(other) => return Err(format!("matching {other} is not converted")),
    };
    let mut parts = Vec::new();
    for p in predicates.children() {
        let name = p
            .value("columnV2.regularChoice")
            .or_else(|| p.value("column.selected"))
            .ok_or("a condition on row IDs or row numbers is not converted")?;
        let column = backtick(&name)?;
        let operator = p.value("operator").unwrap_or_default();
        let value = || -> Result<String, String> {
            let raw = p
                .value("filterValueParameters.value")
                .or_else(|| p.value("predicateValues.values.0.value"))
                .ok_or("a condition has no value")?;
            literal(&raw, column_type(schema, &name)?)
        };
        parts.push(match operator.as_str() {
            "EQ" => format!("{column} = {}", value()?),
            "NEQ" => format!("({column} != {} and {column} is not null)", value()?),
            "NEQ_MISS" => format!("({column} != {} or {column} is null)", value()?),
            "GT" => format!("{column} > {}", value()?),
            "GTE" => format!("{column} >= {}", value()?),
            "LT" => format!("{column} < {}", value()?),
            "LTE" => format!("{column} <= {}", value()?),
            "IS_MISSING" => format!("{column} is null"),
            "IS_NOT_MISSING" => format!("{column} is not null"),
            other => return Err(format!("the operator {other} is not converted")),
        });
    }
    if parts.is_empty() {
        return Err("it has no conditions".into());
    }
    let include = model.value("outputMode").as_deref() != Some("NON_MATCHING");
    Ok((parts.join(joiner), include))
}

fn row_filter(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let (condition, include) = row_condition(model, &input.schema)?;
    // A marker column keeps missing values on the right side of an
    // "exclude" filter, where `not (...)` would lose them.
    let (yes, no) = if include { ("y", "n") } else { ("n", "y") };
    let marker = format!("{} keep", node.name);
    let test = format!("{} test", node.name);
    let value = format!("case when {condition} then '{yes}' else '{no}' end");
    let test = out.after(
        &input.step,
        &test,
        "calc",
        &[format!("columns = {}", table(&[(marker.clone(), value)]))],
    );
    let filtered = format!("{} filter", node.name);
    let filtered = out.after(
        &test,
        &filtered,
        "filter",
        &[format!(
            "condition = {}",
            quote(&format!("{} = 'y'", backtick(&marker)?))
        )],
    );
    let step = out.after(
        &filtered,
        &node.name,
        "remove",
        &[format!("columns = {}", list(&[marker]))],
    );
    Ok((Some(step), input.schema))
}

fn group_by(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let group = model.array("grouByColumns.InclList");
    let columns = model.array("aggregationColumn.columnNames");
    let methods = model.array("aggregationColumn.aggregationMethod");
    let missing = model.array("aggregationColumn.inclMissingVals");
    if columns.len() != methods.len() {
        return Err("aggregations chosen by type or name pattern are not converted".into());
    }
    if model
        .at("patternAggregators")
        .is_some_and(|p| p.children().count() > 1)
        || model
            .at("dataTypeAggregators")
            .is_some_and(|p| p.children().count() > 1)
    {
        return Err("aggregations chosen by type or name pattern are not converted".into());
    }
    let policy = model.value("columnNamePolicy").unwrap_or_default();
    let mut aggregates = Vec::new();
    let mut schema: Vec<(String, Type)> = Vec::new();
    for name in &group {
        schema.push((
            name.clone(),
            column_type(&input.schema, name).unwrap_or(Type::Other),
        ));
    }
    for (i, (column, method)) in columns.iter().zip(&methods).enumerate() {
        let quoted = backtick(column)?;
        let include_missing = missing.get(i).map(String::as_str) == Some("true");
        let source = column_type(&input.schema, column).unwrap_or(Type::Other);
        let (formula, label, ty) = match method.as_str() {
            "Sum" | "Sum_V2.5.2" => (format!("sum({quoted})"), "Sum", source),
            "Mean" | "Mean_V2.5.2" | "Mean_V4.6" => (format!("avg({quoted})"), "Mean", Type::Float),
            "Minimum" | "Min" => (format!("min({quoted})"), "Min", source),
            "Maximum" | "Max" => (format!("max({quoted})"), "Max", source),
            "Count" if include_missing => ("count()".to_string(), "Count", Type::Integer),
            "Count" => (format!("count({quoted})"), "Count", Type::Integer),
            "Unique count" => (
                format!("count_distinct({quoted})"),
                "Unique count",
                Type::Integer,
            ),
            "Standard deviation" => (
                format!("stddev_sample({quoted})"),
                "Standard deviation",
                Type::Float,
            ),
            "First" => (format!("first({quoted})"), "First", source),
            "Last" => (format!("last({quoted})"), "Last", source),
            "Concatenate" | "Concatenate_V2.4" => {
                let delimiter = model.value("valueDelimiter").unwrap_or_else(|| ", ".into());
                (
                    format!("concat({quoted}, '{}')", delimiter.replace('\'', "''")),
                    "Concatenate",
                    Type::Text,
                )
            }
            other => return Err(format!("the aggregation {other} is not converted")),
        };
        // KNIME marks these methods with `*` when they leave missing values out.
        let marked = matches!(
            label,
            "Min" | "Max" | "Count" | "First" | "Last" | "Unique count" | "Concatenate"
        );
        let label = if marked && missing.get(i).is_some() && !include_missing {
            format!("{label}*")
        } else {
            label.to_string()
        };
        let output = match policy.as_str() {
            "Keep original name(s)" => column.clone(),
            "Column name (aggregation method)" => format!("{column} ({label})"),
            _ => format!("{label}({column})"),
        };
        schema.push((output.clone(), ty));
        aggregates.push((output, formula));
    }
    let mut settings = Vec::new();
    if !group.is_empty() {
        settings.push(format!("group = {}", list(&group)));
    }
    if aggregates.is_empty() {
        let step = out.after(
            &input.step,
            &node.name,
            "unique",
            &[format!("columns = {}", list(&group))],
        );
        let pick = format!("{} (columns)", node.name);
        let step = out.after(
            &step,
            &pick,
            "select",
            &[format!("columns = {}", list(&group))],
        );
        return Ok((Some(step), Some(schema)));
    }
    if methods.iter().any(|m| m == "Standard deviation") {
        out.notes.push(format!(
            "{}: the standard deviation of a single value is empty here; KNIME gives 0",
            node.name
        ));
    }
    settings.push(format!("aggregates = {}", table(&aggregates)));
    let step = out.after(&input.step, &node.name, "group-by", &settings);
    out.notes.push(format!(
        "{}: check the row order, means and missing values against KNIME",
        node.name
    ));
    Ok((Some(step), Some(schema)))
}

fn sorter(node: &Node, model: Config, input: Input, out: &mut Pipeline) -> Result<Output, String> {
    let mut columns = Vec::new();
    if let Some(criteria) = model.at("sortingCriteria") {
        for c in criteria.children() {
            let name = c
                .value("column.selected")
                .or_else(|| c.value("columnV2.regularChoice"))
                .ok_or("sorting by row ID is not converted")?;
            let descending = c.value("sortingOrder").as_deref() == Some("DESCENDING");
            columns.push((name, descending));
        }
    } else {
        let names = model.array("incllist");
        let order = model.at("sortOrder").ok_or("it has no sort columns")?;
        for (i, name) in names.into_iter().enumerate() {
            let ascending = order.value(&i.to_string()).as_deref() != Some("false");
            columns.push((name, !ascending));
        }
    }
    if columns.is_empty() || columns.iter().any(|c| c.0 == "-ROWKEY -") {
        return Err("sorting by row ID, or by nothing, is not converted".into());
    }
    let columns: Vec<String> = columns
        .into_iter()
        .map(|(n, desc)| if desc { format!("{n} desc") } else { n })
        .collect();
    let step = out.after(
        &input.step,
        &node.name,
        "sort",
        &[format!("columns = {}", list(&columns))],
    );
    out.notes.push(format!(
        "{}: check where missing values and non-English text sort",
        node.name
    ));
    Ok((Some(step), input.schema))
}

fn rename(node: &Node, model: Config, input: Input, out: &mut Pipeline) -> Result<Output, String> {
    let mut renames = Vec::new();
    let mut casts = Vec::new();
    if let Some(all) = model.at("renamings") {
        for c in all.children() {
            if let (Some(old), Some(new)) = (c.value("oldName"), c.value("newName"))
                && old != new
            {
                renames.push((old, new));
            }
        }
    } else if let Some(all) = model.at("all_columns") {
        for c in all.children() {
            let old = c.value("old_column_name").ok_or("a column has no name")?;
            let new = c.value("new_column_name").unwrap_or_else(|| old.clone());
            if c.value("new_column_type").is_some_and(|t| t != "0") {
                casts.push(new.clone());
            }
            if old != new {
                renames.push((old, new));
            }
        }
    }
    if !casts.is_empty() {
        return Err("changing a column type while renaming is not converted".into());
    }
    if renames.is_empty() {
        return Ok((Some(input.step), input.schema));
    }
    let schema = input.schema.map(|s| {
        s.into_iter()
            .map(|(n, t)| {
                let new = renames.iter().find(|r| r.0 == n).map(|r| r.1.clone());
                (new.unwrap_or(n), t)
            })
            .collect()
    });
    let step = out.after(
        &input.step,
        &node.name,
        "rename",
        &[format!("columns = {}", table(&renames))],
    );
    Ok((Some(step), schema))
}

fn duplicates(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    if !model.flag("remove_duplicates")
        || model.value("row_selection").is_some_and(|v| v != "FIRST")
    {
        return Err("only removing all but the first duplicate is converted".into());
    }
    let columns = model.array("group_cols.included_names");
    if columns.is_empty() {
        return Err("no column is chosen".into());
    }
    let step = out.after(
        &input.step,
        &node.name,
        "unique",
        &[format!("columns = {}", list(&columns))],
    );
    Ok((Some(step), input.schema))
}

fn constant(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let mut columns = Vec::new();
    if let Some(all) = model.at("newColumnSettings") {
        for c in all.children() {
            if c.value("replaceOrAppend").as_deref() != Some("APPEND")
                || c.value("customOrMissingValue").as_deref() != Some("CUSTOM")
            {
                return Err("replacing a column or a missing value is not converted".into());
            }
            columns.push((
                c.value("columnNameToAppend")
                    .ok_or("a column has no name")?,
                c.value("customValueParameters.value").unwrap_or_default(),
                java_type(&c.value("type.cell_class").unwrap_or_default()),
            ));
        }
    } else {
        if model
            .value("append-or-replace")
            .is_some_and(|v| v != "APPEND")
        {
            return Err("replacing a column is not converted".into());
        }
        // `replaced-column` names the column that is overwritten.
        let name = model
            .value("replaced-column")
            .or_else(|| either(model, &["new-column-name", "new_column_name"]))
            .ok_or("a column has no name")?;
        let value = either(model, &["column-value", "value"]).unwrap_or_default();
        let ty = java_type(&either(model, &["column-type", "cell_class"]).unwrap_or_default());
        columns.push((name, value, ty));
    }
    let mut calc = Vec::new();
    let mut schema = input.schema;
    for (name, value, ty) in columns {
        let code = match ty {
            // KNIME reads `2.50` into a Double, which it writes as `2.5`.
            Type::Float => match value.trim().parse::<f64>() {
                Ok(n) if n.is_finite() => format!("{n:?}"),
                _ => literal(&value, ty)?,
            },
            Type::Text | Type::Integer => literal(&value, ty)?,
            _ => return Err("a constant of this type is not converted".into()),
        };
        if let Some(s) = schema.as_mut() {
            s.push((name.clone(), ty));
        }
        calc.push((name, code));
    }
    let step = out.after(
        &input.step,
        &node.name,
        "calc",
        &[format!("columns = {}", table(&calc))],
    );
    Ok((Some(step), schema))
}

/// `$Col$` arithmetic of the Math Formula node.
fn math(expression: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut outside = true;
    for part in expression.split('$') {
        if outside {
            out.push_str(&math_text(part).ok_or_else(|| {
                format!(
                    "the formula `{expression}` uses functions or constants that are not converted"
                )
            })?);
        } else {
            out.push_str(&backtick(part)?);
        }
        outside = !outside;
    }
    if outside {
        return Err(format!("the formula `{expression}` cannot be read"));
    }
    let out = out.trim().to_string();
    // KNIME rounds `round(x, 1)` half to even; Hoppin rounds half up.
    if out.contains("round(") && out.contains(',') {
        return Err("rounding to decimal places is not converted".into());
    }
    // A comparison on its own is 1 or 0 in KNIME.
    let out = if !out.contains("if(") && out.contains(['<', '>', '=']) {
        format!("if({out}, 1, 0)")
    } else {
        out
    };
    // With a condition, a missing value would take a branch; in KNIME the
    // result is missing.
    if out.contains("if(") || out.contains(['<', '>', '=']) {
        let missing: Vec<String> = expression
            .split('$')
            .skip(1)
            .step_by(2)
            .map(|c| Ok(format!("{} is null", backtick(c)?)))
            .collect::<Result<_, String>>()?;
        if !missing.is_empty() {
            return Ok(format!(
                "case when {} then null else {out} end",
                missing.join(" or ")
            ));
        }
    }
    Ok(out)
}

/// The part of a Math Formula between column references: numbers, operators
/// and the functions Hoppin has under the same meaning.
fn math_text(part: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = part;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_alphabetic() {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
            let name = match &rest[..end] {
                "abs" => "abs",
                "round" => "round",
                "floor" => "floor",
                "ceil" => "ceil",
                "mod" => "mod",
                "pow" => "power",
                "if" => "if",
                _ => return None,
            };
            if !rest[end..].starts_with('(') {
                return None;
            }
            out.push_str(name);
            rest = &rest[end..];
            continue;
        }
        let (text, used) = match rest.get(..2) {
            Some("==") => ("=", 2),
            Some("!=") => ("!=", 2),
            Some(">=") => (">=", 2),
            Some("<=") => ("<=", 2),
            Some("&&") => (" and ", 2),
            Some("||") => (" or ", 2),
            _ if c.is_ascii_digit() || " +-*/().,<>\n\r\t".contains(c) => (&rest[..1], 1),
            _ => return None,
        };
        out.push_str(text);
        rest = &rest[used..];
    }
    Some(out)
}

fn number_argument(a: &str) -> Result<u32, String> {
    a.parse()
        .map_err(|_| "this string expression is not converted".to_string())
}

fn position(a: &str) -> Result<u32, String> {
    Ok(number_argument(a)? + 1)
}

/// The text functions of String Manipulation that have an exact equivalent.
struct Text<'a> {
    rest: &'a str,
}

impl Text<'_> {
    fn value(&mut self) -> Result<String, String> {
        self.rest = self.rest.trim_start();
        let refused = || "this string expression is not converted".to_string();
        if let Some(rest) = self.rest.strip_prefix('$') {
            let end = rest.find('$').ok_or_else(refused)?;
            self.rest = &rest[end + 1..];
            return backtick(&rest[..end]);
        }
        if let Some(rest) = self.rest.strip_prefix('"') {
            let end = rest.find('"').ok_or_else(refused)?;
            if rest[..end].contains('\\') {
                return Err(refused());
            }
            self.rest = &rest[end + 1..];
            return Ok(format!("'{}'", rest[..end].replace('\'', "''")));
        }
        let digits = self
            .rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(self.rest.len());
        if digits > 0 {
            let number = self.rest[..digits].to_string();
            self.rest = &self.rest[digits..];
            return Ok(number);
        }
        let open = self.rest.find('(').ok_or_else(refused)?;
        let function = self.rest[..open].trim();
        self.rest = &self.rest[open + 1..];
        let mut arguments = vec![self.value()?];
        loop {
            self.rest = self.rest.trim_start();
            if let Some(rest) = self.rest.strip_prefix(',') {
                self.rest = rest;
                arguments.push(self.value()?);
            } else {
                self.rest = self.rest.strip_prefix(')').ok_or_else(refused)?;
                break;
            }
        }
        match (function, arguments.as_slice()) {
            ("upperCase", [a]) => Ok(format!("upper({a})")),
            ("lowerCase", [a]) => Ok(format!("lower({a})")),
            ("strip", [a]) => Ok(format!("trim({a})")),
            ("replace", [a, from, to]) => Ok(format!("replace({a}, {from}, {to})")),
            // KNIME counts positions from 0.
            ("substr", [a, start]) => Ok(format!("substr({a}, {})", position(start)?)),
            ("substr", [a, start, length]) => Ok(format!(
                "substr({a}, {}, {})",
                position(start)?,
                number_argument(length)?
            )),
            // KNIME's join is missing when any of its columns is missing.
            ("join", _) => {
                let missing: Vec<String> = arguments
                    .iter()
                    .filter(|a| a.contains('`'))
                    .map(|a| format!("{a} is null"))
                    .collect();
                let joined = arguments.join(" || ");
                Ok(if missing.is_empty() {
                    joined
                } else {
                    format!(
                        "case when {} then null else {joined} end",
                        missing.join(" or ")
                    )
                })
            }
            _ => Err(format!("the function `{function}` is not converted")),
        }
    }
}

fn formula(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
    text: bool,
) -> Result<Output, String> {
    let expression = model.value("expression").ok_or("it has no expression")?;
    let code = if text {
        let mut parser = Text {
            rest: expression.trim(),
        };
        let code = parser.value()?;
        if !parser.rest.trim().is_empty() {
            return Err("this string expression is not converted".into());
        }
        code
    } else {
        if model.flag("convert_to_int") {
            return Err("converting the result to an integer is not converted".into());
        }
        math(&expression)?
    };
    // KNIME keeps the target name here, whether it appends or replaces.
    let name = model
        .value("replaced_column")
        .ok_or("the result column has no name")?;
    let ty = if text { Type::Text } else { Type::Float };
    let schema = input.schema.map(|mut s| {
        match s.iter_mut().find(|c| c.0 == name) {
            Some(c) => c.1 = ty,
            None => s.push((name.clone(), ty)),
        }
        s
    });
    let step = out.after(
        &input.step,
        &node.name,
        "calc",
        &[format!("columns = {}", table(&[(name, code)]))],
    );
    out.notes.push(format!(
        "{}: check decimals, division and missing values against KNIME",
        node.name
    ));
    Ok((Some(step), schema))
}

/// KNIME's joiners: the old one (`Joiner2`) and the current one.
fn joiner(
    node: &Node,
    model: Config,
    inputs: Vec<Input>,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let [left, right]: [Input; 2] = inputs
        .try_into()
        .map_err(|_| "it needs two inputs".to_string())?;
    let (Some(left_schema), Some(right_schema)) = (left.schema.clone(), right.schema.clone())
    else {
        return Err("the columns of the joined tables are not known".into());
    };
    let old = model.at("joinMode").is_some();
    let (mut left_keys, mut right_keys) = (Vec::new(), Vec::new());
    let (how, left_columns, right_columns, suffix, drop_right_keys);
    if old {
        left_keys = model.array("leftTableJoinPredicate");
        right_keys = model.array("rightTableJoinPredicate");
        how = match model.value("joinMode").as_deref() {
            Some("InnerJoin") => "inner",
            Some("LeftOuterJoin") => "left",
            Some("RightOuterJoin") => "right",
            Some("FullOuterJoin") => "full",
            _ => return Err("the join mode is not converted".into()),
        };
        if model
            .value("compositionMode")
            .is_some_and(|m| m != "MatchAll")
        {
            return Err("matching any key is not converted".into());
        }
        let chosen = |all: &str, include: &str, schema: &[(String, Type)]| -> Vec<String> {
            if model.flag(all) {
                schema.iter().map(|c| c.0.clone()).collect()
            } else {
                model.array(include)
            }
        };
        left_columns = chosen("leftIncludeAll", "leftIncludeCols", &left_schema);
        right_columns = chosen("rightIncludeAll", "rightIncludeCols", &right_schema);
        suffix = model
            .value("suffix")
            .filter(|_| model.value("duplicateHandling").as_deref() == Some("AppendSuffix"));
        drop_right_keys = model.flag("rmRightJoinCols");
        if model.flag("rmLeftJoinCols") {
            return Err("removing the left key columns is not converted".into());
        }
    } else {
        for c in model
            .at("matchingCriteria")
            .into_iter()
            .flat_map(Config::children)
        {
            left_keys.push(
                c.value("leftTableColumnV2.regularChoice")
                    .or_else(|| c.value("leftTableColumn"))
                    .ok_or("joining on row IDs is not converted")?,
            );
            right_keys.push(
                c.value("rightTableColumnV2.regularChoice")
                    .or_else(|| c.value("rightTableColumn"))
                    .ok_or("joining on row IDs is not converted")?,
            );
        }
        if model
            .value("compositionMode")
            .is_some_and(|m| m != "MATCH_ALL")
        {
            return Err("matching any key is not converted".into());
        }
        if model.flag("outputUnmatchedRowsToSeparatePorts") {
            return Err("separate outputs for unmatched rows are not converted".into());
        }
        how = match (
            model.flag("includeMatchesInOutput"),
            model.flag("includeLeftUnmatchedInOutput"),
            model.flag("includeRightUnmatchedInOutput"),
        ) {
            (true, false, false) => "inner",
            (true, true, false) => "left",
            (true, false, true) => "right",
            (true, true, true) => "full",
            _ => return Err("outputs without matching rows are not converted".into()),
        };
        let chosen = |key: &str, schema: &[(String, Type)]| -> Vec<String> {
            let filter = model.at(&format!("{key}.manualFilter"));
            let Some(filter) = filter else {
                return schema.iter().map(|c| c.0.clone()).collect();
            };
            let selected = filter.array("manuallySelected");
            let dropped = filter.array("manuallyDeselected");
            let unknown = filter.flag("includeUnknownColumns");
            schema
                .iter()
                .map(|c| c.0.clone())
                .filter(|n| selected.contains(n) || (unknown && !dropped.contains(n)))
                .collect()
        };
        left_columns = chosen("leftColumnSelectionConfigV2", &left_schema);
        right_columns = chosen("rightColumnSelectionConfigV2", &right_schema);
        suffix = model
            .value("suffix")
            .filter(|_| model.value("duplicateHandling").as_deref() == Some("APPEND_SUFFIX"));
        drop_right_keys = model.flag("mergeJoinColumns");
        if drop_right_keys && matches!(how, "right" | "full") {
            return Err("merged key columns in a right or full join are not converted".into());
        }
    }
    if left_keys.is_empty() || left_keys.len() != right_keys.len() {
        return Err("it has no join keys".into());
    }
    // Give the right side unused names so that the join keeps both sides.
    let taken: Vec<&str> = left_schema.iter().map(|c| c.0.as_str()).collect();
    let temporary: Vec<(String, String)> = right_schema
        .iter()
        .map(|c| (c.0.clone(), format!("__right_{}", c.0)))
        .collect();
    let renamed = format!("{} (right)", node.name);
    out.after(
        &right.step,
        &renamed,
        "rename",
        &[format!("columns = {}", table(&temporary))],
    );
    let keys: Vec<String> = right_keys.iter().map(|k| format!("__right_{k}")).collect();
    let joined = format!("{} (join)", node.name);
    // In KNIME a missing key matches nothing; Hoppin's join, like Hop's,
    // matches missing keys with each other. Rows that would match only that
    // way are left out of the side that has no unmatched output.
    let present = |names: &[String]| -> Result<String, String> {
        Ok(names
            .iter()
            .map(|n| Ok(format!("{} is not null", backtick(n)?)))
            .collect::<Result<Vec<_>, String>>()?
            .join(" and "))
    };
    let mut left_step = left.step.clone();
    let mut right_step = renamed.clone();
    if matches!(how, "inner" | "right") {
        left_step = format!("{} (left keys)", node.name);
        out.after(
            &left.step,
            &left_step,
            "filter",
            &[format!("condition = {}", quote(&present(&left_keys)?))],
        );
    }
    if matches!(how, "inner" | "left") {
        right_step = format!("{} (right keys)", node.name);
        out.after(
            &renamed,
            &right_step,
            "filter",
            &[format!("condition = {}", quote(&present(&keys)?))],
        );
    }
    if how == "full" {
        out.notes.push(format!(
            "{}: rows with a missing key match each other here; in KNIME they match nothing",
            node.name
        ));
    }
    out.step(
        &joined,
        "join",
        &[
            format!("left = {}", quote(&left_step)),
            format!("right = {}", quote(&right_step)),
            format!("keys = {}", list(&left_keys)),
            format!("right-keys = {}", list(&keys)),
            format!("how = \"{how}\""),
        ],
    );
    out.hop(&left_step, &joined);
    out.hop(&right_step, &joined);
    let mut pick: Vec<String> = Vec::new();
    let mut finals: Vec<(String, String)> = Vec::new();
    let mut schema = Vec::new();
    let type_of =
        |s: &[(String, Type)], n: &str| s.iter().find(|c| c.0 == n).map_or(Type::Other, |c| c.1);
    for name in &left_columns {
        pick.push(name.clone());
        schema.push((name.clone(), type_of(&left_schema, name)));
    }
    for name in &right_columns {
        if drop_right_keys
            && right_keys
                .iter()
                .zip(&left_keys)
                .any(|(r, l)| r == name && left_columns.contains(l))
        {
            continue;
        }
        let temporary = format!("__right_{name}");
        let mut output = name.clone();
        if left_columns.contains(&output) || (old && taken.contains(&output.as_str())) {
            match &suffix {
                Some(s) => output.push_str(s),
                None => output.push_str(" (#1)"),
            }
        }
        pick.push(temporary.clone());
        schema.push((output.clone(), type_of(&right_schema, name)));
        finals.push((temporary, output));
    }
    let picked = format!("{} (columns)", node.name);
    let mut last = out.after(
        &joined,
        &picked,
        "select",
        &[format!("columns = {}", list(&pick))],
    );
    if !finals.is_empty() {
        let renamed = format!("{} (names)", node.name);
        last = out.after(
            &last,
            &renamed,
            "rename",
            &[format!("columns = {}", table(&finals))],
        );
    }
    out.notes.push(format!(
        "{}: check the row order of the join against KNIME",
        node.name
    ));
    Ok((Some(last), Some(schema)))
}

fn concatenate(
    node: &Node,
    model: Config,
    inputs: Vec<Input>,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let [first, second]: [Input; 2] = inputs
        .try_into()
        .map_err(|_| "only two inputs are converted".to_string())?;
    let (Some(a), Some(b)) = (first.schema.clone(), second.schema.clone()) else {
        return Err("inputs with unknown columns are not converted".into());
    };
    let has = |s: &[(String, Type)], n: &str| s.iter().any(|c| c.0 == n);
    // The shared columns, or all of them: the first input's, then the rest.
    let columns: Vec<(String, Type)> = if model.flag("intersection_of_columns") {
        a.iter().filter(|c| has(&b, &c.0)).cloned().collect()
    } else {
        a.iter()
            .cloned()
            .chain(b.iter().filter(|c| !has(&a, &c.0)).cloned())
            .collect()
    };
    let names: Vec<String> = columns.iter().map(|c| c.0.clone()).collect();
    let mut align = |input: &Input, has_now: &[(String, Type)], side: &str| -> String {
        if has_now.iter().map(|c| &c.0).eq(names.iter()) {
            return input.step.clone();
        }
        let mut from = input.step.clone();
        let missing: Vec<(String, String)> = names
            .iter()
            .filter(|n| !has(has_now, n))
            .map(|n| (n.clone(), "null".to_string()))
            .collect();
        if !missing.is_empty() {
            let added = format!("{} ({side} missing)", node.name);
            from = out.after(
                &from,
                &added,
                "calc",
                &[format!("columns = {}", table(&missing))],
            );
        }
        let ordered = format!("{} ({side})", node.name);
        out.after(
            &from,
            &ordered,
            "select",
            &[format!("columns = {}", list(&names))],
        )
    };
    let head = align(&first, &a, "first");
    let tail = align(&second, &b, "second");
    out.step(
        &node.name,
        "append",
        &[
            format!("head = {}", quote(&head)),
            format!("tail = {}", quote(&tail)),
        ],
    );
    out.hop(&head, &node.name);
    out.hop(&tail, &node.name);
    Ok((Some(node.name.clone()), Some(columns)))
}

fn node_output(node: &Node, mut inputs: Vec<Input>, out: &mut Pipeline) -> Result<Output, String> {
    if node.factory == "metanode" {
        return Err("metanodes and components are not converted".into());
    }
    if node.has_variables() {
        return Err("settings taken from flow variables are not converted".into());
    }
    let model = node.model().ok_or("it has no settings")?;
    let class = node.factory.as_str();
    match class {
        "CSVTableReaderNodeFactory" => return csv_reader(node, model, out),
        "ExcelTableReaderNodeFactory" => return excel_reader(node, model, out),
        "TableCreator2NodeFactory" => return table_creator(node, model, out),
        "Joiner2NodeFactory" | "Joiner3NodeFactory" => return joiner(node, model, inputs, out),
        "AppendedRowsNodeFactory" => return concatenate(node, model, inputs, out),
        _ => {}
    }
    let input = match inputs.len() {
        1 => inputs.remove(0),
        _ => return Err("this node is not converted yet".into()),
    };
    match class {
        "CSVWriter2NodeFactory" | "CSVWriterNodeFactory" => csv_writer(node, model, input, out),
        "ExcelTableWriterNodeFactory" => excel_writer(node, model, input, out),
        "DataColumnSpecFilterNodeFactory" => column_filter(node, model, input, out),
        "RowFilterNodeFactory" => row_filter(node, model, input, out),
        "GroupByNodeFactory" => group_by(node, model, input, out),
        "SorterNodeFactory" => sorter(node, model, input, out),
        "RenameNodeFactory" | "ColumnRenamerNodeFactory" => rename(node, model, input, out),
        "DuplicateRowFilterNodeFactory" => duplicates(node, model, input, out),
        "ConstantValueColumnNodeFactory" | "ConstantValueColumnNodeFactory2" => {
            constant(node, model, input, out)
        }
        "RuleEngineNodeFactory" => rules::rule_engine(node, model, input, out),
        "RuleEngineFilterNodeFactory" => rules::rule_filter(node, model, input, out),
        "ColumnResorterNodeFactory" => rules::resorter(node, model, input, out),
        "NumberToString2NodeFactory" => rules::number_to_string(node, model, input, out),
        "StringToNumber2NodeFactory" => rules::string_to_number(node, model, input, out),
        "JEPNodeFactory" => formula(node, model, input, out, false),
        "StringManipulationNodeFactory" => formula(node, model, input, out, true),
        "TableViewNodeFactory" | "TableNodeFactory" => {
            out.notes.push(format!(
                "{}: the table view becomes a log of the rows",
                node.name
            ));
            out.after(&input.step, &node.name, "log", &[]);
            Ok((None, None))
        }
        _ => Err("this node is not converted yet".into()),
    }
}

pub(super) fn convert(
    workflow: &Workflow,
    name: &str,
    draft: bool,
) -> Result<KnimeWorkflow, String> {
    if workflow.nodes.is_empty() {
        return Err("the workflow has no nodes".into());
    }
    let mut out = Pipeline::default();
    let mut problems = Vec::new();
    let mut outputs: BTreeMap<&str, Option<Output>> = BTreeMap::new();
    let mut pending: Vec<&Node> = workflow.nodes.iter().collect();
    while !pending.is_empty() {
        let next = pending.iter().position(|n| {
            workflow
                .connections
                .iter()
                .filter(|c| c.target == n.id)
                .all(|c| outputs.contains_key(c.source.as_str()))
        });
        let Some(next) = next else {
            problems.push("the connections form a loop".to_string());
            break;
        };
        let node = pending.remove(next);
        let mut incoming: Vec<_> = workflow
            .connections
            .iter()
            .filter(|c| c.target == node.id)
            .collect();
        incoming.sort_by_key(|c| c.target_port);
        let mut inputs = Vec::new();
        let mut failed_before = false;
        let mut problem = None;
        for c in &incoming {
            let meta = workflow
                .nodes
                .iter()
                .any(|n| n.id == c.source && n.factory == "metanode");
            match outputs.get(c.source.as_str()) {
                _ if meta || node.factory == "metanode" => failed_before = true,
                _ if !draft && (c.source_port == 0 || c.target_port == 0) => {
                    problem = Some("flow variable connections are not converted");
                }
                Some(Some((Some(step), schema))) if c.source_port == 1 => inputs.push(Input {
                    step: step.clone(),
                    schema: schema.clone(),
                }),
                Some(Some(_)) if !draft => {
                    problem = Some("a second output of a node is not converted");
                }
                // A draft keeps every connection.
                Some(Some((Some(step), schema))) => inputs.push(Input {
                    step: step.clone(),
                    schema: schema.clone(),
                }),
                _ => failed_before = true,
            }
        }
        let result = match problem {
            Some(p) => Err(p.to_string()),
            // The source failed: its problem is already listed.
            None if !draft && failed_before && !node_is_unknown(node) => {
                outputs.insert(&node.id, None);
                continue;
            }
            None => {
                let sources: Vec<String> = inputs.iter().map(|i| i.step.clone()).collect();
                let written = out.steps.len();
                node_output(node, inputs, &mut out).or_else(|e| {
                    if !draft {
                        return Err(e);
                    }
                    out.notes.push(format!(
                        "{} ({}): not converted: {e}",
                        node.name, node.factory
                    ));
                    // Drop what the failed conversion had added.
                    out.steps.truncate(written);
                    let reason = format!("{}: {e}", node.factory);
                    out.step(&node.name, "todo", &crate::draft::todo(&reason));
                    for source in &sources {
                        out.hop(source, &node.name);
                    }
                    Ok((Some(node.name.clone()), Schema::default()))
                })
            }
        };
        match result {
            Ok(o) => {
                outputs.insert(&node.id, Some(o));
            }
            Err(e) => {
                problems.push(format!("{} ({}): {e}", node.name, node.factory));
                outputs.insert(&node.id, None);
            }
        }
    }
    // KNIME keeps the table of a node that nothing reads; log those rows.
    for node in &workflow.nodes {
        let used = workflow.connections.iter().any(|c| c.source == node.id);
        if let Some(Some((Some(step), _))) = outputs.get(node.id.as_str())
            && !used
        {
            let step = step.clone();
            out.after(&step, &format!("{} (result)", node.name), "log", &[]);
            out.notes.push(format!(
                "{}: nothing reads this result in KNIME; it is logged, not written",
                node.name
            ));
        }
    }
    if !problems.is_empty() {
        return Err(format!("cannot import:\n  {}", problems.join("\n  ")));
    }
    let pipeline = format!(
        "format = 1\nname = {}\n{}{}",
        quote(name),
        out.steps,
        out.hops
    );
    Ok(KnimeWorkflow {
        pipeline,
        notes: out.notes,
    })
}

/// Whether a node would be refused whatever its inputs are.
fn node_is_unknown(node: &Node) -> bool {
    !matches!(
        node.factory.as_str(),
        "CSVTableReaderNodeFactory"
            | "ExcelTableReaderNodeFactory"
            | "TableCreator2NodeFactory"
            | "Joiner2NodeFactory"
            | "Joiner3NodeFactory"
            | "AppendedRowsNodeFactory"
            | "CSVWriter2NodeFactory"
            | "CSVWriterNodeFactory"
            | "ExcelTableWriterNodeFactory"
            | "DataColumnSpecFilterNodeFactory"
            | "RowFilterNodeFactory"
            | "GroupByNodeFactory"
            | "SorterNodeFactory"
            | "RenameNodeFactory"
            | "ColumnRenamerNodeFactory"
            | "DuplicateRowFilterNodeFactory"
            | "ConstantValueColumnNodeFactory"
            | "ConstantValueColumnNodeFactory2"
            | "JEPNodeFactory"
            | "RuleEngineNodeFactory"
            | "RuleEngineFilterNodeFactory"
            | "ColumnResorterNodeFactory"
            | "NumberToString2NodeFactory"
            | "StringToNumber2NodeFactory"
            | "StringManipulationNodeFactory"
            | "TableViewNodeFactory"
            | "TableNodeFactory"
    )
}
