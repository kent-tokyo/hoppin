//! Apache Hop pipelines (`.hpl`) and workflows (`.hwf`), as far as Hoppin
//! needs them to analyse and later import them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use crate::xml::{self, Element};

/// A pipeline or workflow parameter.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Param {
    pub name: String,
    pub default: Option<String>,
}

/// One transform of a pipeline, or one action of a workflow.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub name: String,
    /// Hop plugin id, such as `CSVInput` or `PIPELINE`.
    pub type_id: String,
    /// Database connection name (`<connection>`), if any.
    pub connection: Option<String>,
    /// Pipelines and workflows this step runs (`<filename>` ending in
    /// `.hpl` or `.hwf`), as written, variables unresolved.
    pub runs: Vec<String>,
    /// Variables the step's settings use (`${NAME}` or `%%NAME%%`).
    pub variables: BTreeSet<String>,
    /// Variables the step sets (Set Variables), so they count as defined.
    pub sets_variables: BTreeSet<String>,
    /// The settings, for later import.
    #[serde(skip)]
    pub element: Element,
}

/// A link between two steps.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hop {
    pub from: String,
    pub to: String,
    pub enabled: bool,
    /// Workflows only: when the link is followed.
    pub condition: Condition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// Pipelines: rows always flow.
    Always,
    Success,
    Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Pipeline,
    Workflow,
}

/// A parsed `.hpl` or `.hwf` file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HopFile {
    pub kind: Kind,
    pub name: String,
    pub parameters: Vec<Param>,
    pub steps: Vec<Step>,
    pub hops: Vec<Hop>,
    /// Original Hop note elements, including display settings.
    #[serde(skip)]
    pub canvas_notes: Vec<Element>,
    pub source_comments: Vec<hoppin_engine::definition::SourceComment>,
    /// Pipelines: transforms that send bad rows to another transform
    /// (source, target).
    pub error_routes: Vec<(String, String)>,
    /// Pipelines: the field names Hop adds to error rows, by source
    /// transform.
    pub error_fields: Vec<ErrorFields>,
    /// Keep what cannot be converted as placeholders, for a draft.
    #[serde(skip)]
    pub draft: bool,
}

/// Names of the fields Hop adds to the rows a transform sends to its error
/// target (each optional).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ErrorFields {
    pub source: String,
    /// Number of errors.
    pub count: Option<String>,
    /// Error descriptions.
    pub descriptions: Option<String>,
    /// Fields in error.
    pub fields: Option<String>,
    /// Error codes.
    pub codes: Option<String>,
}

impl HopFile {
    /// Reads and parses a file; the kind comes from the root element.
    pub fn read(path: &Path) -> Result<HopFile, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?;
        HopFile::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<HopFile, String> {
        let (root, comments) = xml::parse_with_comments(bytes)?;
        if root.name == "workflow" {
            let mut problems = Vec::new();
            if let Some(actions) = root.child("actions") {
                for (index, action) in actions.children_named("action").enumerate() {
                    if action
                        .text_of("name")
                        .is_none_or(|name| name.trim().is_empty())
                    {
                        problems.push(format!("action {} has no name", index + 1));
                    }
                }
            }
            if let Some(hops) = root.child("hops") {
                for (index, hop) in hops.children_named("hop").enumerate() {
                    for field in ["enabled", "evaluation", "unconditional"] {
                        if field != "enabled" && !yes(hop, "enabled", true) {
                            continue;
                        }
                        if hop.child(field).is_some()
                            && hop.text_of(field).is_none_or(|v| {
                                !matches!(v, "Y" | "y" | "N" | "n" | "T" | "F" | "true" | "false")
                            })
                        {
                            problems
                                .push(format!("hop {} has unsupported {field} value", index + 1));
                        }
                    }
                    if !yes(hop, "enabled", true) {
                        continue;
                    }
                    for field in ["from", "to"] {
                        if hop
                            .text_of(field)
                            .is_none_or(|value| value.trim().is_empty())
                        {
                            problems.push(format!("hop {} has no {field}", index + 1));
                        }
                    }
                }
            }
            if !problems.is_empty() {
                return Err(format!("invalid workflow XML: {}", problems.join("; ")));
            }
        }
        let mut file = match root.name.as_str() {
            "pipeline" => pipeline(&root),
            "workflow" => workflow(&root),
            other => {
                return Err(format!(
                    "<{other}> is not a Hop pipeline (<pipeline>) or workflow (<workflow>)"
                ));
            }
        };
        file.source_comments = comments;
        Ok(file)
    }

    /// Parses a Pentaho transformation using the shared pipeline model.
    /// Only explicitly reviewed step types are accepted; unsupported steps
    /// and error routes stop conversion before any output is written.
    pub fn parse_kettle(bytes: &[u8]) -> Result<HopFile, String> {
        HopFile::parse_kettle_as(bytes, false)
    }

    /// Like `parse_kettle`, but a step or job entry that cannot be converted
    /// becomes a placeholder that carries the reason.
    pub fn parse_kettle_draft(bytes: &[u8]) -> Result<HopFile, String> {
        HopFile::parse_kettle_as(bytes, true)
    }

    fn parse_kettle_as(bytes: &[u8], draft: bool) -> Result<HopFile, String> {
        let (mut root, comments) = xml::parse_with_comments(bytes)?;
        if root.name == "job" {
            let mut file = kettle_job(root, draft)?;
            file.source_comments = comments;
            file.draft = draft;
            return Ok(file);
        }
        if root.name != "transformation" {
            return Err("expected a Pentaho transformation or job".into());
        }
        if root
            .child("info")
            .and_then(|info| info.text_of("trans_type"))
            .is_some_and(|kind| !kind.eq_ignore_ascii_case("normal"))
        {
            return Err("only normal Pentaho transformations are supported".into());
        }
        let mut names = BTreeSet::new();
        for step in root.children_named("step") {
            let name = step.text_of("name").ok_or("a step has no name")?;
            if !names.insert(name) {
                return Err(format!(
                    "two Pentaho steps are both named `{name}`; rename one in Spoon"
                ));
            }
        }
        let mut outgoing: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        if let Some(order) = root.child("order") {
            for hop in order
                .children_named("hop")
                .filter(|h| yes(h, "enabled", true))
            {
                if let (Some(from), Some(to)) = (hop.text_of("from"), hop.text_of("to")) {
                    outgoing
                        .entry(from.to_string())
                        .or_default()
                        .push(to.to_string());
                }
            }
        }
        for child in &mut root.children {
            if child.name != "step" {
                continue;
            }
            if let Err(reason) = kettle_step(child, &outgoing) {
                if !draft {
                    return Err(reason);
                }
                placeholder(child, "Dummy", &reason);
                child.name = "transform".to_string();
            }
        }
        for child in &mut root.children {
            if child.name == "step_error_handling" {
                kettle_tags(child);
            }
        }
        let mut file = pipeline(&root);
        file.source_comments = comments;
        file.draft = draft;
        Ok(file)
    }

    pub fn step(&self, name: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.name == name)
    }

    /// Enabled hops only.
    pub fn enabled_hops(&self) -> impl Iterator<Item = &Hop> {
        self.hops.iter().filter(|h| h.enabled)
    }
}

/// Pentaho steps the Hop transform converters handle; the two tools share
/// their XML for these.
const KETTLE_STEPS: &[&str] = &[
    "Abort",
    "AnalyticQuery",
    "Append",
    "BlockingStep",
    "BlockUntilStepsFinish",
    "Calculator",
    "CheckSum",
    "CloneRow",
    "ConcatFields",
    "Constant",
    "CsvInput",
    "DataGrid",
    "DBJoin",
    "DBLookup",
    "Delay",
    "Delete",
    "Denormaliser",
    "DetectEmptyStream",
    "Dummy",
    "ExcelInput",
    "ExecSQL",
    "FileExists",
    "FieldsChangeSequence",
    "FieldSplitter",
    "FilterRows",
    "GetVariable",
    "getXMLData",
    "GroupBy",
    "IfNull",
    "Injector",
    "InsertUpdate",
    "JoinRows",
    "JsonInput",
    "MemoryGroupBy",
    "MergeJoin",
    "MergeRows",
    "Normaliser",
    "NullIf",
    "NumberRange",
    "RandomValue",
    "Fake",
    "RegexEval",
    "ReplaceString",
    "RowGenerator",
    "RowsFromResult",
    "RowsToResult",
    "SampleRows",
    "ScriptValueMod",
    "SelectValues",
    "Sequence",
    "SetValueConstant",
    "SetVariable",
    "SortedMerge",
    "SortRows",
    "SplitFieldToRows3",
    "StreamLookup",
    "FuzzyMatch",
    "PgVectorUpsert",
    "CrateDBBulkLoader",
    "AvroFileInput",
    "AvroDecode",
    "AvroOutput",
    "TextChunker",
    "JsonOutput",
    "GraphVectorSearch",
    "StringOperations",
    "SwitchCase",
    "SystemInfo",
    "TableInput",
    "TableOutput",
    "TextFileInput",
    "TextFileOutput",
    "Unique",
    "UniqueRowsByHashSet",
    "Update",
    "ValueMapper",
    "WriteToLog",
    "XMLOutput",
    "CombinationLookup",
    "DimensionLookup",
    "GetFileNames",
    "MappingInput",
    "MappingOutput",
    "PropertyInput",
    "ReservoirSampling",
    "Validator",
    "YamlInput",
];

/// Pentaho job entries whose XML the Hop action converters read.
const KETTLE_ENTRIES: &[&str] = &[
    "ABORT",
    "COPY_FILES",
    "CREATE_FILE",
    "CREATE_FOLDER",
    "DELAY",
    "DELETE_FILE",
    "DELETE_FILES",
    "DELETE_FOLDERS",
    "FILE_EXISTS",
    "FILES_EXIST",
    "FOLDER_IS_EMPTY",
    "MOVE_FILES",
    "SET_VARIABLES",
    "SHELL",
    "SIMPLE_EVAL",
    "TABLE_EXISTS",
    "COLUMNS_EXIST",
    "SQL",
    "SUCCESS",
    "WRITE_TO_FILE",
    "WRITE_TO_LOG",
];

/// Step types Hop renamed.
fn kettle_type(ty: &str) -> Option<&'static str> {
    match ty {
        "BlockingStep" => Some("BlockingTransform"),
        "BlockUntilStepsFinish" => Some("BlockUntilTransformsFinish"),
        _ => None,
    }
}

/// Hop renamed every `step` tag (`step1`, `source_step`, `target_step`) to
/// `transform`.
fn kettle_tags(e: &mut Element) {
    if e.name == "accept_stepname" {
        e.name = "accept_transform_name".into();
    } else if e.name.contains("step") {
        e.name = e.name.replace("step", "transform");
    }
    e.children.iter_mut().for_each(kettle_tags);
}

/// Kettle's names for the folder of the file being run, in a file path of a
/// transformation. `Internal.Job.Filename.Directory` is left alone: there it
/// is the folder of whichever job runs the transformation.
fn kettle_folder(path: &mut Element) {
    for folder in [
        "${Internal.Transformation.Filename.Directory}",
        "${Internal.Entry.Current.Directory}",
    ] {
        // Pentaho files written on Windows use `\`, which is part of a name
        // on Linux and macOS: the file would then not be found.
        if path.text.contains(folder) {
            path.text = path
                .text
                .replace(folder, "${HOPPIN_DIR}")
                .replace('\\', "/");
        }
    }
}

/// The same folder in a job, under the name Hop's job entries use. Job
/// entries fill in variables in any of their settings.
fn kettle_job_folder(e: &mut Element) {
    for folder in [
        "${Internal.Job.Filename.Directory}",
        "${Internal.Entry.Current.Directory}",
    ] {
        e.text = e.text.replace(folder, "${Internal.Entry.Current.Folder}");
    }
    e.children.iter_mut().for_each(kettle_job_folder);
}

fn yes(e: &Element, name: &str, default: bool) -> bool {
    match e.text_of(name) {
        Some(v) => matches!(v, "Y" | "y" | "T" | "true"),
        None => default,
    }
}

fn params(e: Option<&Element>) -> Vec<Param> {
    e.map(|p| {
        p.children_named("parameter")
            .filter_map(|p| {
                Some(Param {
                    name: p.text_of("name")?.to_string(),
                    default: p.text_of("default_value").map(str::to_string),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Hop tells `Rest` and `Rest ` apart; Hoppin trims names. Such a step gets
/// a number, and the result maps its name as written to that.
fn rename_spaced(root: &Element, steps: &mut [Step]) -> BTreeMap<String, String> {
    let written: Vec<&str> = root
        .children_named("transform")
        .filter(|e| e.text_of("name").is_some())
        .filter_map(|e| e.raw_text_of("name"))
        .collect();
    let mut used: BTreeSet<String> = written.iter().map(|w| w.trim().to_string()).collect();
    let mut renamed = BTreeMap::new();
    let count = |name: &str| written.iter().filter(|w| w.trim() == name).count();
    for (step, written) in steps.iter_mut().zip(&written) {
        if *written == step.name || count(&step.name) < 2 {
            continue;
        }
        let name = (2..)
            .map(|n| format!("{} ({n})", step.name))
            .find(|n| !used.contains(n))
            .unwrap_or_default();
        used.insert(name.clone());
        renamed.insert(written.to_string(), name.clone());
        step.name = name;
    }
    renamed
}

fn pipeline(root: &Element) -> HopFile {
    let info = root.child("info");
    let name = info.and_then(|i| i.text_of("name")).unwrap_or_default();
    let mut steps: Vec<Step> = root.children_named("transform").filter_map(step).collect();
    let renamed = rename_spaced(root, &mut steps);
    let end = |h: &Element, tag: &str| {
        let written = h.raw_text_of(tag)?;
        Some(match renamed.get(written) {
            Some(name) => name.clone(),
            None => h.text_of(tag)?.to_string(),
        })
    };
    let hops = root
        .child("order")
        .map(|o| {
            o.children_named("hop")
                .filter_map(|h| {
                    Some(Hop {
                        from: end(h, "from")?,
                        to: end(h, "to")?,
                        enabled: yes(h, "enabled", true),
                        condition: Condition::Always,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let error_routes = root
        .child("transform_error_handling")
        .map(|eh| {
            eh.children_named("error")
                .filter(|e| yes(e, "is_enabled", true))
                .filter_map(|e| {
                    Some((
                        e.text_of("source_transform")?.to_string(),
                        e.text_of("target_transform")?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let error_fields = root
        .child("transform_error_handling")
        .map(|eh| {
            eh.children_named("error")
                .filter(|e| yes(e, "is_enabled", true))
                .filter_map(|e| {
                    let name = |k: &str| {
                        e.text_of(k)
                            .map(str::trim)
                            .filter(|t| !t.is_empty())
                            .map(String::from)
                    };
                    Some(ErrorFields {
                        source: e.text_of("source_transform")?.to_string(),
                        count: name("nr_valuename"),
                        descriptions: name("descriptions_valuename"),
                        fields: name("fields_valuename"),
                        codes: name("codes_valuename"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    HopFile {
        kind: Kind::Pipeline,
        name: name.to_string(),
        parameters: params(info.and_then(|i| i.child("parameters"))),
        steps,
        hops,
        error_routes,
        error_fields,
        canvas_notes: canvas_notes(root),
        source_comments: Vec::new(),
        draft: false,
    }
}

/// Rewrites one Pentaho step as the Hop transform that the importer reads.
fn kettle_step(
    child: &mut Element,
    outgoing: &std::collections::BTreeMap<String, Vec<String>>,
) -> Result<(), String> {
    let ty = child
        .text_of("type")
        .ok_or("a step has no type")?
        .to_string();
    if !KETTLE_STEPS.contains(&ty.as_str()) {
        return Err(format!("Pentaho step type {ty} is not supported yet"));
    }
    if ty == "TableInput" {
        if child.text_of("lookup").is_some()
            || yes(child, "execute_each_row", false)
            || yes(child, "lazy_conversion_active", false)
            || child.text_of("limit").is_some_and(|v| v != "0")
        {
            return Err("Pentaho TableInput row parameters, lazy conversion and limits are not supported yet".into());
        }
        if !yes(child, "variables_active", false)
            && child.text_of("sql").is_some_and(|sql| sql.contains("${"))
        {
            return Err(
                "Pentaho TableInput SQL with inactive variables cannot be imported safely".into(),
            );
        }
        let name = child
            .text_of("name")
            .ok_or("Pentaho TableInput has no name")?;
        if outgoing
            .values()
            .any(|targets| targets.iter().any(|target| target == name))
        {
            return Err("Pentaho TableInput with incoming rows is not supported yet".into());
        }
    }
    if ty == "TableOutput" {
        for flag in [
            "ignore_errors",
            "return_keys",
            "tablename_in_field",
            "partitioning_enabled",
        ] {
            if yes(child, flag, false) {
                return Err(format!(
                    "Pentaho TableOutput option {flag} is not supported yet"
                ));
            }
        }
        if yes(child, "specify_fields", false) {
            let fields: Vec<_> = child
                .child("fields")
                .map(|f| f.children_named("field").collect())
                .unwrap_or_default();
            if fields.is_empty() {
                return Err("Pentaho TableOutput requires mapped fields".into());
            }
            let mut streams = BTreeSet::new();
            let mut columns = BTreeSet::new();
            for field in fields {
                let stream = field
                    .text_of("stream_name")
                    .ok_or("Pentaho TableOutput has an empty stream field")?;
                let column = field
                    .text_of("column_name")
                    .ok_or("Pentaho TableOutput has an empty target field")?;
                if !streams.insert(stream) || !columns.insert(column) {
                    return Err(
                        "Pentaho TableOutput duplicate mapped fields are not supported".into(),
                    );
                }
            }
        }
    }
    if ty == "CsvInput" {
        if child.text_of("enclosure") != Some("\"") {
            return Err("Pentaho CsvInput requires a double-quote enclosure for now".into());
        }
        // `parallel` only splits a file between step copies, and more than
        // one copy is rejected below.
        if yes(child, "include_filename", false) {
            return Err("Pentaho CsvInput option include_filename is not supported yet".into());
        }
        for field in ["filename_field", "rownum_field"] {
            if child.text_of(field).is_some() {
                return Err(format!(
                    "Pentaho CsvInput option {field} is not supported yet"
                ));
            }
        }
        if child
            .child("fields")
            .is_none_or(|fields| fields.children_named("field").next().is_none())
        {
            return Err("Pentaho CsvInput without declared fields is not supported yet".into());
        }
        // Pentaho's XML loader treats a missing header tag as false.
        if child.child("header").is_none() {
            child.children.push(Element {
                name: "header".into(),
                text: "N".into(),
                ..Default::default()
            });
        }
    }
    // These built-ins denote the transformation file's directory.
    // Rewrite only file paths, never user data or expressions.
    for part in &mut child.children {
        match part.name.as_str() {
            "filename" => kettle_folder(part),
            "file" | "template" => part
                .children
                .iter_mut()
                .filter(|c| c.name == "name" || c.name == "filename")
                .for_each(kettle_folder),
            _ => {}
        }
    }
    if ty == "FilterRows" {
        let condition = child
            .child("compare")
            .and_then(|e| e.child("condition"))
            .ok_or("Pentaho FilterRows has no condition")?;
        validate_kettle_condition(condition)?;
        let targets: Vec<&str> = [
            child.text_of("send_true_to"),
            child.text_of("send_false_to"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !targets.is_empty() {
            if targets.len() == 2 && targets[0] == targets[1] {
                return Err(
                    "Pentaho FilterRows with the same true and false target is not supported"
                        .into(),
                );
            }
            let name = child
                .text_of("name")
                .ok_or("Pentaho FilterRows has no name")?;
            let hops = outgoing.get(name).map(Vec::as_slice).unwrap_or_default();
            if targets
                .iter()
                .any(|target| hops.iter().filter(|hop| hop.as_str() == *target).count() != 1)
                || hops.iter().any(|hop| !targets.contains(&hop.as_str()))
            {
                return Err(
                    "Pentaho FilterRows targets must match its enabled outgoing hops".into(),
                );
            }
        }
    }
    if ty == "GroupBy" && yes(child, "ignore_aggregate", false) {
        return Err("Pentaho GroupBy ignore aggregate is not supported yet".into());
    }
    if child.text_of("copies").is_some_and(|n| n != "1") {
        return Err(format!(
            "Pentaho {ty} with multiple copies is not supported yet"
        ));
    }
    if child
        .child("partitioning")
        .and_then(|p| p.text_of("method"))
        .is_some_and(|method| !method.eq_ignore_ascii_case("none"))
    {
        return Err(format!("partitioned Pentaho {ty} is not supported yet"));
    }
    // Get data from XML: Hop writes `xPath` where Pentaho writes `xpath`.
    if ty == "getXMLData"
        && let Some(fields) = child.children.iter_mut().find(|c| c.name == "fields")
    {
        for field in &mut fields.children {
            for tag in field.children.iter_mut().filter(|c| c.name == "xpath") {
                tag.name = "xPath".into();
            }
        }
    }
    child.name = "transform".to_string();
    if let Some(new) = kettle_type(&ty)
        && let Some(t) = child.children.iter_mut().find(|e| e.name == "type")
    {
        t.text = new.to_string();
    }
    child.children.iter_mut().for_each(kettle_tags);
    Ok(())
}

/// Turns a step or job entry into one of type `ty` that does nothing and
/// says why it is there.
fn placeholder(e: &mut Element, ty: &str, reason: &str) {
    e.children
        .retain(|c| !matches!(c.name.as_str(), "description" | "copies" | "partitioning"));
    for c in &mut e.children {
        if c.name == "type" {
            c.text = ty.to_string();
        }
    }
    e.children.push(Element {
        name: "description".into(),
        text: format!("{}{reason}", crate::draft::UNCONVERTED),
        ..Element::default()
    });
}

// Pentaho's TRUE condition ignores its left field, unlike the Hop importer;
// null constants also require semantics the shared importer does not provide.
fn validate_kettle_condition(condition: &Element) -> Result<(), String> {
    if let Some(conditions) = condition
        .child("conditions")
        .filter(|c| !c.children.is_empty())
    {
        for child in conditions.children_named("condition") {
            validate_kettle_condition(child)?;
        }
    } else if condition.text_of("function") == Some("TRUE")
        || condition
            .child("value")
            .and_then(|v| v.text_of("isnull"))
            .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
    {
        return Err("Pentaho FilterRows TRUE and null constants are not supported yet".into());
    }
    Ok(())
}

// Restrict job conversion to local, synchronous child executions whose
// behavior can be represented by the workflow importer.
/// Rewrites one Pentaho job entry as the Hop action that the importer reads.
fn kettle_entry(entry: &mut Element, starts: &mut usize) -> Result<(), String> {
    let ty = entry.text_of("type").unwrap_or_default().to_string();
    match ty.as_str() {
        "SPECIAL" => {
            let dummy = entry
                .text_of("dummy")
                .is_some_and(|v| v.eq_ignore_ascii_case("Y"));
            if dummy {
                if let Some(t) = entry.children.iter_mut().find(|e| e.name == "type") {
                    t.text = "DUMMY".into();
                }
            } else if entry
                .text_of("start")
                .is_some_and(|v| v.eq_ignore_ascii_case("N"))
                || entry
                    .text_of("parallel")
                    .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
            {
                return Err("only a sequential Pentaho start entry is supported".into());
            } else {
                *starts += 1;
            }
            if entry
                .text_of("repeat")
                .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
            {
                return Err("repeating Pentaho jobs are not supported".into());
            }
        }
        "TRANS" | "JOB" => {
            if entry
                .text_of("specification_method")
                .is_some_and(|v| !v.eq_ignore_ascii_case("filename"))
            {
                return Err("only filename-based Pentaho child jobs are supported".into());
            }
            for flag in [
                "arg_from_previous",
                "params_from_previous",
                "exec_per_row",
                "clear_rows",
                "clear_files",
                "set_logfile",
                "cluster",
                "parallel",
                "logging_remote_work",
            ] {
                if entry
                    .text_of(flag)
                    .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
                {
                    return Err(format!("Pentaho job option {flag} is not supported"));
                }
            }
            for field in [
                "slave_server_name",
                "transname",
                "jobname",
                "trans_object_id",
                "job_object_id",
            ] {
                if entry.text_of(field).is_some() {
                    return Err(format!("Pentaho job option {field} is not supported"));
                }
            }
            if entry
                .text_of("wait_until_finished")
                .is_some_and(|v| v.eq_ignore_ascii_case("N"))
            {
                return Err("asynchronous Pentaho child jobs are not supported".into());
            }
            if entry
                .child("arguments")
                .is_some_and(|a| !a.children.is_empty())
            {
                return Err("Pentaho child arguments are not supported".into());
            }
            if entry.child("parameters").is_some_and(|p| {
                p.children_named("parameter").next().is_some()
                    || p.text_of("pass_all_parameters") == Some("N")
            }) {
                return Err("Pentaho child parameter overrides are not supported".into());
            }
            let filename = entry
                .children
                .iter()
                .find(|e| e.name == "filename")
                .ok_or("Pentaho child has no filename")?;
            let path = filename.text.trim();
            if path.is_empty()
                || path
                    .replace("${Internal.Entry.Current.Folder}", "")
                    .contains("${")
                || path.contains("://")
            {
                return Err("Pentaho child filename must be a local, static path".into());
            }
            let suffix = if ty == "TRANS" { ".ktr" } else { ".kjb" };
            if !path.ends_with(suffix) {
                return Err(format!("Pentaho {ty} filename must end in {suffix}"));
            }
            entry
                .children
                .iter_mut()
                .find(|e| e.name == "type")
                .unwrap()
                .text = if ty == "TRANS" {
                "PIPELINE"
            } else {
                "WORKFLOW"
            }
            .into();
        }
        // A message box only shows text: it is logged instead.
        "MSGBOX_INFO" => {
            for child in &mut entry.children {
                match child.name.as_str() {
                    "type" => child.text = "WRITE_TO_LOG".into(),
                    "bodymessage" => child.name = "logmessage".into(),
                    "titremessage" => child.name = "logsubject".into(),
                    _ => {}
                }
            }
        }
        ty if KETTLE_ENTRIES.contains(&ty) => {}
        _ => return Err(format!("Pentaho job entry type {ty} is not supported yet")),
    }
    Ok(())
}

fn kettle_job(mut root: Element, draft: bool) -> Result<HopFile, String> {
    let entries = root
        .children
        .iter_mut()
        .find(|e| e.name == "entries")
        .ok_or("Pentaho job has no entries")?;
    entries.name = "actions".into();
    let mut starts = 0;
    for entry in &mut entries.children {
        if entry.name != "entry" {
            continue;
        }
        kettle_job_folder(entry);
        if let Err(reason) = kettle_entry(entry, &mut starts) {
            if !draft {
                return Err(reason);
            }
            placeholder(entry, "SUCCESS", &reason);
        }
        entry.name = "action".into();
    }
    if starts != 1 {
        return Err("Pentaho job must have exactly one start entry".into());
    }
    Ok(workflow(&root))
}

fn canvas_notes(root: &Element) -> Vec<Element> {
    root.child("notepads")
        .map(|notes| notes.children_named("notepad").cloned().collect())
        .unwrap_or_default()
}

pub(crate) fn import_source_comments(
    file: &HopFile,
    project: &crate::project::Project,
    folder: &std::path::Path,
    warnings: &mut Vec<String>,
) -> Vec<hoppin_engine::definition::SourceComment> {
    // Only a configured, readable header is evidence of automatic insertion.
    // Keep the original comment regardless of whether it matches.
    let header = crate::import::project_values(project)
        .into_iter()
        .find(|(name, _)| name == "HOP_LICENSE_HEADER_FILE")
        .and_then(|(_, value)| project.resolve_path(&value, folder))
        .filter(|path| std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .filter(|text| !text.trim().is_empty())
        .map(|text| text.replace("\r\n", "\n"));
    let mut comments = file.source_comments.clone();
    for (index, comment) in comments.iter_mut().enumerate() {
        comment.generated_header = index == 0
            && comment.parent == "/"
            && comment.before_child == 0
            && header
                .as_ref()
                .is_some_and(|header| comment.text.replace("\r\n", "\n").trim() == header.trim());
    }
    if comments.iter().any(|comment| !comment.generated_header) {
        warnings.push("XML comments are saved as metadata; exact XML layout cannot be restored. Keep the original file".into());
    }
    comments
}

/// Whether the web editor shows every setting of the note (canvasNotes.ts).
fn shown_note(note: &Element) -> bool {
    const COLORS: [&str; 3] = ["backgroundcolor", "bordercolor", "fontcolor"];
    note.children.iter().all(|c| {
        let value = c.text.trim();
        match c.name.as_str() {
            "note" | "xloc" | "yloc" | "width" | "height" | "heigth" | "fontname" => true,
            "fontsize" => value.parse::<u32>().is_ok_and(|n| (1..=200).contains(&n)),
            "fontbold" | "fontitalic" | "drawshadow" => matches!(value, "Y" | "N"),
            name => {
                COLORS.iter().any(|p| {
                    name.strip_prefix(p)
                        .is_some_and(|c| matches!(c, "red" | "green" | "blue"))
                }) && value.parse::<u8>().is_ok()
            }
        }
    })
}

pub(crate) fn import_canvas_notes(
    file: &HopFile,
    warnings: &mut Vec<String>,
) -> Vec<hoppin_engine::definition::CanvasNote> {
    if file.canvas_notes.iter().any(|note| !shown_note(note)) {
        warnings.push(
            "Hop canvas note styles are approximated; other display settings are preserved but not displayed"
                .into(),
        );
    }
    file.canvas_notes
        .iter()
        .map(|note| {
            let number = |key| note.text_of(key).and_then(|s| s.parse().ok());
            hoppin_engine::definition::CanvasNote {
                text: note
                    .child("note")
                    .map(|e| e.text.clone())
                    .unwrap_or_default(),
                // Steps use the same expansion for Hoppin's larger cards.
                // The original values remain in hop_source.
                x: number("xloc").and_then(|n: i64| n.checked_mul(2)),
                y: number("yloc")
                    .and_then(|n: i64| n.checked_mul(3))
                    .map(|n| n / 2),
                width: number("width").and_then(|n: i64| n.checked_mul(2)),
                height: number("height")
                    .or_else(|| number("heigth"))
                    .and_then(|n: i64| n.checked_mul(3))
                    .map(|n| n / 2),
                hop_source: Some(
                    serde_json::to_string(note).expect("XML elements are serializable"),
                ),
            }
        })
        .collect()
}

fn workflow(root: &Element) -> HopFile {
    let steps = root
        .child("actions")
        .map(|a| a.children_named("action").filter_map(step).collect())
        .unwrap_or_default();
    let hops = root
        .child("hops")
        .map(|o| {
            o.children_named("hop")
                .filter_map(|h| {
                    let condition = if yes(h, "unconditional", false) {
                        Condition::Always
                    } else if yes(h, "evaluation", true) {
                        Condition::Success
                    } else {
                        Condition::Failure
                    };
                    Some(Hop {
                        from: h.text_of("from")?.to_string(),
                        to: h.text_of("to")?.to_string(),
                        enabled: yes(h, "enabled", true),
                        condition,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    HopFile {
        kind: Kind::Workflow,
        name: root.text_of("name").unwrap_or_default().to_string(),
        parameters: params(root.child("parameters")),
        steps,
        hops,
        error_routes: Vec::new(),
        error_fields: Vec::new(),
        draft: false,
        canvas_notes: canvas_notes(root),
        source_comments: Vec::new(),
    }
}

fn step(e: &Element) -> Option<Step> {
    let name = e.text_of("name")?.to_string();
    let type_id = e.text_of("type").unwrap_or_default().to_string();
    let mut variables = BTreeSet::new();
    e.each_text(&mut |t| variables_in(t, &mut variables));
    let mut runs = Vec::new();
    if RUNNERS.contains(&type_id.as_str()) {
        collect_runs(e, &mut runs);
    }
    let mut sets_variables = BTreeSet::new();
    collect_set_variables(e, &mut sets_variables);
    Some(Step {
        name,
        type_id,
        connection: e.text_of("connection").map(str::to_string),
        runs,
        variables,
        sets_variables,
        element: e.clone(),
    })
}

/// Transforms and actions that run another pipeline or workflow.
const RUNNERS: &[&str] = &[
    "PIPELINE",
    "WORKFLOW",
    "PipelineExecutor",
    "WorkflowExecutor",
    "SimpleMapping",
    "MetaInject",
    "TransExecutor",
    "MultiMapping",
];

/// `<filename>` (and `<file_name>`) values that name a pipeline or workflow.
fn collect_runs(e: &Element, out: &mut Vec<String>) {
    for c in &e.children {
        if matches!(
            c.name.as_str(),
            "filename" | "file_name" | "pipeline_filename" | "workflow_filename"
        ) {
            let v = c.text.trim();
            let lower = v.to_ascii_lowercase();
            if (lower.ends_with(".hpl") || lower.ends_with(".hwf")) && !out.iter().any(|o| o == v) {
                out.push(v.to_string());
            }
        }
        collect_runs(c, out);
    }
}

/// `<variable_name>` / `<variable>` values under Set Variable(s) fields.
fn collect_set_variables(e: &Element, out: &mut BTreeSet<String>) {
    for c in &e.children {
        if matches!(c.name.as_str(), "variable_name" | "variable") {
            let v = c.text.trim();
            if !v.is_empty() && !v.contains("${") {
                out.insert(v.to_string());
            }
        }
        collect_set_variables(c, out);
    }
}

/// Adds the names of `${NAME}` and `%%NAME%%` references in `text`.
pub fn variables_in(text: &str, out: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        rest = &rest[i + 2..];
        if let Some(j) = rest.find('}') {
            let name = rest[..j].trim();
            if !name.is_empty() && !name.contains("${") {
                out.insert(name.to_string());
            }
            rest = &rest[j + 1..];
        }
    }
    let mut rest = text;
    while let Some(i) = rest.find("%%") {
        rest = &rest[i + 2..];
        if let Some(j) = rest.find("%%") {
            let name = &rest[..j];
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
            {
                out.insert(name.to_string());
                rest = &rest[j + 2..];
            }
        } else {
            break;
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/model_tests.rs"]
mod tests;
