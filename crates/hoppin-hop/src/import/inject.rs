//! Hop's Metadata Injection when what it injects is fixed: the settings come
//! from Data Grid rows, so the template can be filled in while importing.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::model::{HopFile, Step};
use crate::project::Project;
use crate::xml::Element;

/// Where an injected setting goes in the target transform's XML.
#[derive(Clone, Copy)]
enum Slot {
    /// A tag of the transform itself, or of one of its containers.
    Tag(Option<&'static str>, &'static str),
    /// Tag `tag` of each `item` element, inside `container` when there is one.
    Row(Option<&'static str>, &'static str, &'static str),
    /// One `item` element per value, inside `container`.
    Item(&'static str, &'static str),
}

/// Injection keys and the XML tag each one fills.
type Keys = &'static [(&'static str, &'static str)];

/// Settings written once: (transform type, container, keys).
const TAGS: &[(&str, Option<&str>, Keys)] = &[
    (
        "MongoDbInput",
        None,
        &[("CONNECTION", "connection"), ("COLLECTION", "collection")],
    ),
    (
        "InsertUpdate",
        Some("lookup"),
        &[("TABLE_NAME", "table"), ("SCHEMA_NAME", "schema")],
    ),
    (
        "getXMLData",
        None,
        &[
            ("loopxpath", "loopxpath"),
            ("XmlField", "XmlField"),
            ("IsInFields", "IsInFields"),
        ],
    ),
    (
        "Sequence",
        None,
        &[
            ("valuename", "valuename"),
            ("increment_by", "increment_by"),
            ("start_at", "start_at"),
            ("max_value", "max_value"),
        ],
    ),
    (
        "Abort",
        None,
        &[("message", "message"), ("row_threshold", "row_threshold")],
    ),
    (
        "ExecSqlRow",
        None,
        &[
            ("CONNECTION_NAME", "connection"),
            ("COMMIT_SIZE", "commit"),
            ("SQL_FIELD_NAME", "sql_field"),
            ("INSERT_STATS", "insert_field"),
            ("UPDATE_STATS", "update_field"),
            ("DELETE_STATS", "delete_field"),
            ("READ_STATS", "read_field"),
        ],
    ),
    ("RowGenerator", None, &[("limit", "limit")]),
    (
        "CheckSum",
        None,
        &[
            ("RESULT_FIELD", "resultfieldName"),
            ("TYPE", "checksumtype"),
            ("RESULT_TYPE", "resultType"),
            ("SEPARATOR", "separator"),
            ("PREFIX", "prefix"),
            ("SUFFIX", "suffix"),
        ],
    ),
    (
        "Coalesce",
        None,
        &[("EMPTY_STRING_AS_NULLS", "empty_is_null")],
    ),
    ("Denormaliser", None, &[("key_field", "key_field")]),
    (
        "FieldSplitter",
        None,
        &[
            ("FIELD_TO_SPLIT", "splitfield"),
            ("DELIMITER", "delimiter"),
            ("ENCLOSURE", "enclosure"),
            ("ESCAPE_STRING", "escape_string"),
            ("KEEP_SPLIT_FIELD", "keep_split_field"),
        ],
    ),
    ("Flattener", None, &[("field_name", "field_name")]),
    ("MergeRows", None, &[("FLAG_FIELD", "flag_field")]),
    (
        "JsonOutput",
        None,
        &[("fileName", "fileName"), ("extension", "extension")],
    ),
    (
        "TypeExitExcelWriterTransform",
        Some("file"),
        &[("name", "name"), ("extension", "extension")],
    ),
    (
        "ExcelInput",
        None,
        &[("SPREADSHEET_TYPE", "spreadsheet_type")],
    ),
    (
        "CombinationLookup",
        None,
        &[
            ("CONNECTIONNAME", "connection"),
            ("TABLE_NAME", "table"),
            ("COMMIT_SIZE", "commit"),
            ("CACHE_SIZE", "cache_size"),
            ("HASH_FIELD", "crcfield"),
        ],
    ),
    (
        "DBLookup",
        None,
        &[
            ("connection", "connection"),
            ("cache", "cache"),
            ("cache_size", "cache_size"),
            ("cache_load_all", "cache_load_all"),
        ],
    ),
    (
        "DBLookup",
        Some("lookup"),
        &[("table", "table"), ("schema", "schema")],
    ),
];

/// Lists of settings: (transform type, container, item, keys).
const ROWS: &[(&str, Option<&str>, &str, Keys)] = &[
    (
        "MongoDbInput",
        Some("mongo_fields"),
        "mongo_field",
        &[
            ("FIELD_NAME", "field_name"),
            ("FIELD_PATH", "field_path"),
            ("FIELD_TYPE", "field_type"),
        ],
    ),
    (
        "InsertUpdate",
        Some("lookup"),
        "key",
        &[
            ("KEY_STREAM", "name"),
            ("KEY_LOOKUP", "field"),
            ("KEY_CONDITION", "condition"),
            ("KEY_STREAM2", "name2"),
        ],
    ),
    (
        "InsertUpdate",
        Some("lookup"),
        "value",
        &[
            ("UPDATE_LOOKUP", "name"),
            ("UPDATE_STREAM", "rename"),
            ("UPDATE_FLAG", "update"),
        ],
    ),
    (
        "getXMLData",
        Some("fields"),
        "field",
        &[
            ("name", "name"),
            ("xPath", "xpath"),
            ("element_type", "element_type"),
            ("result_type", "result_type"),
            ("type", "type"),
            ("format", "format"),
            ("group", "group"),
            ("decimal", "decimal"),
        ],
    ),
    (
        "RepeatFields",
        Some("repeats"),
        "field",
        &[
            ("source_field", "source_field"),
            ("target_field", "target_field"),
            ("type", "type"),
            ("indicator_field_name", "indicator_field_name"),
            ("indicator_value", "indicator_value"),
        ],
    ),
    (
        "SelectValues",
        Some("fields"),
        "field",
        &[("FIELD_NAME", "name"), ("FIELD_RENAME", "rename")],
    ),
    (
        "SelectValues",
        Some("fields"),
        "remove",
        &[("REMOVE_NAME", "name")],
    ),
    (
        "SelectValues",
        Some("fields"),
        "meta",
        &[
            ("META_NAME", "name"),
            ("META_RENAME", "rename"),
            ("META_TYPE", "type"),
        ],
    ),
    (
        "SortedMerge",
        Some("fields"),
        "field",
        &[("FIELD_NAME", "name"), ("ASCENDING", "ascending")],
    ),
    (
        "Calculator",
        None,
        "calculation",
        &[
            ("field_name", "field_name"),
            ("calc_type", "calc_type"),
            ("field_a", "field_a"),
            ("field_b", "field_b"),
            ("value_type", "value_type"),
        ],
    ),
    (
        "RowGenerator",
        Some("fields"),
        "field",
        &[("name", "name"), ("type", "type"), ("nullif", "nullif")],
    ),
    (
        "Constant",
        Some("fields"),
        "field",
        &[("name", "name"), ("type", "type"), ("nullif", "nullif")],
    ),
    (
        "CheckSum",
        Some("fields"),
        "field",
        &[("FIELD_NAME", "name")],
    ),
    (
        "AnalyticQuery",
        Some("group"),
        "field",
        &[("GROUP_FIELDS", "name")],
    ),
    (
        "AnalyticQuery",
        Some("fields"),
        "field",
        &[
            ("OUTPUT.AGGREGATE_FIELD", "aggregate"),
            ("OUTPUT.SUBJECT_FIELD", "subject"),
            ("OUTPUT.AGGREGATE_TYPE", "type"),
            ("OUTPUT.VALUE_FIELD", "valuefield"),
        ],
    ),
    (
        "Coalesce",
        Some("fields"),
        "field",
        &[
            ("NAME", "name"),
            ("TYPE", "type"),
            ("REMOVE_INPUT_FIELDS", "remove"),
            ("INPUT_FIELDS", "input"),
        ],
    ),
    (
        "StringCut",
        Some("fields"),
        "field",
        &[
            ("FIELD_IN_STREAM", "in_stream_name"),
            ("FIELD_OUT_STREAM", "out_stream_name"),
            ("CUT_FROM", "cut_from"),
            ("CUT_TO", "cut_to"),
        ],
    ),
    (
        "ReplaceString",
        Some("fields"),
        "field",
        &[
            ("FIELD_IN_STREAM", "in_stream_name"),
            ("FIELD_OUT_STREAM", "out_stream_name"),
            ("USE_REGEX", "use_regex"),
            ("REPLACE_STRING", "replace_string"),
            ("REPLACE_BY", "replace_by_string"),
            ("EMPTY_STRING", "set_empty_string"),
            ("REPLACE_WITH_FIELD", "replace_field_by_string"),
            ("REPLACE_WHOLE_WORD", "whole_word"),
            ("CASE_SENSITIVE", "case_sensitive"),
            ("IS_UNICODE", "is_unicode"),
        ],
    ),
    ("Denormaliser", Some("group"), "field", &[("name", "name")]),
    (
        "Denormaliser",
        Some("fields"),
        "field",
        &[
            ("NAME", "field_name"),
            ("KEY_VALUE", "key_value"),
            ("TARGET_NAME", "target_name"),
            ("TARGET_TYPE", "target_type"),
            ("TARGET_FORMAT", "target_format"),
            ("TARGET_AGGREGATION", "target_aggregation_type"),
        ],
    ),
    (
        "FieldSplitter",
        Some("fields"),
        "field",
        &[
            ("NAME", "name"),
            ("ID", "id"),
            ("REMOVE_ID", "idrem"),
            ("DATA_TYPE", "type"),
            ("FORMAT", "format"),
            ("GROUPING", "group"),
            ("DECIMAL", "decimal"),
            ("CURRENCY", "currency"),
            ("LENGTH", "length"),
            ("PRECISION", "precision"),
            ("NULL_IF", "nullif"),
            ("DEFAULT", "ifnull"),
            ("TRIM_TYPE", "trimtype"),
        ],
    ),
    ("Flattener", Some("fields"), "field", &[("name", "name")]),
    (
        "GetVariable",
        Some("fields"),
        "field",
        &[
            ("FIELDNAME", "name"),
            ("VARIABLE", "variable"),
            ("FIELDTYPE", "type"),
            ("FIELDFORMAT", "format"),
        ],
    ),
    (
        "SetValueConstant",
        Some("fields"),
        "field",
        &[
            ("FIELD_NAME", "name"),
            ("REPLACE_VALUE", "value"),
            ("REPLACE_MASK", "mask"),
            ("EMPTY_STRING", "set_empty_string"),
        ],
    ),
    (
        "MemoryGroupBy",
        Some("group"),
        "field",
        &[("GROUPFIELD", "name")],
    ),
    (
        "MemoryGroupBy",
        Some("fields"),
        "field",
        &[
            ("AGGREGATEFIELD", "aggregate"),
            ("SUBJECTFIELD", "subject"),
            ("AGGREGATETYPE", "type"),
            ("VALUEFIELD", "valuefield"),
        ],
    ),
    (
        "DBLookup",
        Some("lookup"),
        "key",
        &[
            ("key_input_field1", "name"),
            ("key_input_field2", "name2"),
            ("key_condition", "condition"),
            ("key_table_field", "field"),
        ],
    ),
    (
        "DBLookup",
        Some("lookup"),
        "value",
        &[
            ("return_table_field", "name"),
            ("return_rename", "rename"),
            ("return_default_value", "default"),
            ("return_default_type", "type"),
        ],
    ),
    (
        "DataGrid",
        Some("fields"),
        "field",
        &[
            ("name", "name"),
            ("type", "type"),
            ("format", "format"),
            ("length", "length"),
            ("precision", "precision"),
            ("currency", "currency"),
            ("decimal", "decimal"),
            ("group", "group"),
            ("set_empty_string", "set_empty_string"),
        ],
    ),
    (
        "JsonOutput",
        Some("fields"),
        "field",
        &[("name", "name"), ("element", "element")],
    ),
    (
        "TypeExitExcelWriterTransform",
        Some("fields"),
        "field",
        &[
            ("NAME", "name"),
            ("TYPE", "type"),
            ("FIELDTITLE", "title"),
            ("FORMAT", "format"),
        ],
    ),
    (
        "ExcelInput",
        Some("sheets"),
        "sheet",
        &[
            ("SHEET_NAME", "name"),
            ("SHEET_START_ROW", "startrow"),
            ("SHEET_START_COL", "startcol"),
        ],
    ),
    (
        "ExcelInput",
        Some("fields"),
        "field",
        &[("NAME", "name"), ("TYPE", "type"), ("FORMAT", "format")],
    ),
    (
        "CombinationLookup",
        Some("fields"),
        "key",
        &[("KEY_FIELD", "name"), ("KEY_LOOKUP", "lookup")],
    ),
    (
        "CombinationLookup",
        Some("fields"),
        "return",
        &[("TECHNICAL_KEY_FIELD", "name")],
    ),
];

/// Lists of single values: (transform type, key, container, item).
const ITEMS: &[(&str, &str, &str, &str)] = &[
    ("RepeatFields", "GROUP_FIELD", "group_fields", "group_field"),
    ("MergeRows", "KEY_FIELDS", "keys", "key"),
    ("MergeRows", "VALUE_FIELDS", "values", "value"),
    ("ExcelInput", "FILENAME", "file", "name"),
    ("ExcelInput", "FILE_REQUIRED", "file", "file_required"),
];

fn slot(type_id: &str, key: &str) -> Option<Slot> {
    let tag = |keys: Keys| keys.iter().find(|k| k.0 == key).map(|k| k.1);
    TAGS.iter()
        .filter(|t| t.0 == type_id)
        .find_map(|t| Some(Slot::Tag(t.1, tag(t.2)?)))
        .or_else(|| {
            ROWS.iter()
                .filter(|r| r.0 == type_id)
                .find_map(|r| Some(Slot::Row(r.1, r.2, tag(r.3)?)))
        })
        .or_else(|| {
            ITEMS
                .iter()
                .find(|i| i.0 == type_id && i.1 == key)
                .map(|i| Slot::Item(i.2, i.3))
        })
}

fn element(name: &str, text: &str) -> Element {
    Element {
        name: name.into(),
        text: text.into(),
        children: Vec::new(),
        attrs: Vec::new(),
    }
}

/// The values of one column of a Data Grid or of Generate Rows.
fn column(grid: &Step, field: &str) -> Result<Vec<String>, String> {
    let e = &grid.element;
    if grid.type_id == "RowGenerator" {
        let value = e
            .child("fields")
            .and_then(|f| {
                f.children_named("field")
                    .find(|x| x.text_of("name") == Some(field))
            })
            .ok_or_else(|| format!("{}: no field `{field}` to inject", grid.name))?
            .text_of("nullif")
            .unwrap_or("")
            .to_string();
        let rows: usize = e
            .text_of("limit")
            .and_then(|l| l.trim().parse().ok())
            .filter(|n| *n <= 10_000)
            .ok_or_else(|| format!("{}: the number of rows is not fixed", grid.name))?;
        return Ok(vec![value; rows]);
    }
    let at = e
        .child("fields")
        .and_then(|f| {
            f.children_named("field")
                .position(|x| x.text_of("name") == Some(field))
        })
        .ok_or_else(|| format!("{}: no field `{field}` to inject", grid.name))?;
    Ok(e.child("data")
        .map(|d| {
            d.children_named("line")
                .map(|l| {
                    l.children_named("item")
                        .nth(at)
                        .map_or_else(String::new, |i| i.text.clone())
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Hop injects an aggregation by its name; the file holds its code.
fn aggregation_code(name: &str) -> String {
    match name.strip_prefix("TYPE_AGGR_") {
        Some("NONE") => "-".into(),
        Some(code) => code.into(),
        None => name.into(),
    }
}

/// The child `name` of `element`, or `element` itself without a name.
fn container<'a>(element_: &'a mut Element, name: Option<&str>) -> &'a mut Element {
    let Some(name) = name else { return element_ };
    let at = match element_.children.iter().position(|c| c.name == name) {
        Some(at) => at,
        None => {
            element_.children.push(element(name, ""));
            element_.children.len() - 1
        }
    };
    &mut element_.children[at]
}

/// Whether `file` runs a template with injected settings.
pub(crate) fn injects(file: &HopFile) -> bool {
    file.steps.iter().any(|s| s.type_id == "MetaInject")
}

/// The template of `file`'s Metadata Injection with the settings filled in,
/// to be imported in its place.
pub(crate) fn expand(file: &HopFile, project: &Project, folder: &Path) -> Result<HopFile, String> {
    let mut injections = file.steps.iter().filter(|s| s.type_id == "MetaInject");
    let (Some(inject), None) = (injections.next(), injections.next()) else {
        return Err("only one Metadata Injection in a pipeline can be imported".into());
    };
    let e = &inject.element;
    let set = |tag: &str| e.text_of(tag).map(str::trim).filter(|t| !t.is_empty());
    let unsupported = |what: &str| Err(format!("{}: {what} is not supported yet", inject.name));
    if set("no_execution") == Some("Y") {
        return unsupported("writing the filled template without running it");
    }
    if set("stream_source_transform").is_some() {
        return unsupported("a streamed step");
    }
    // Rows the template hands back can only reach a Dummy, which drops them.
    if file.steps.iter().any(|s| {
        s.name != inject.name
            && !matches!(s.type_id.as_str(), "DataGrid" | "RowGenerator" | "Dummy")
    }) {
        return unsupported("settings that do not come straight from a Data Grid");
    }
    let path = set("filename")
        .and_then(|f| project.resolve_path(f, folder))
        .ok_or_else(|| format!("{}: the template file is not set", inject.name))?;
    let mut child = HopFile::read(&path)?;
    if injects(&child) {
        return unsupported("a template that injects again");
    }

    let grids: HashMap<&str, &Step> = file
        .steps
        .iter()
        .filter(|s| matches!(s.type_id.as_str(), "DataGrid" | "RowGenerator"))
        .map(|s| (s.name.as_str(), s))
        .collect();
    // Target step → (container, item) → tag → values.
    type Rows = BTreeMap<(Option<&'static str>, &'static str), Vec<(&'static str, Vec<String>)>>;
    let mut rows: BTreeMap<String, Rows> = BTreeMap::new();
    let mut tags: Vec<(String, Option<&'static str>, &'static str, String)> = Vec::new();
    let mut items: Vec<(String, &'static str, &'static str, Vec<String>)> = Vec::new();
    // Data Grid target → (its rows, the separator between their values).
    let mut lines: BTreeMap<String, (Vec<String>, String)> = BTreeMap::new();
    for mapping in e
        .child("mappings")
        .into_iter()
        .flat_map(|m| m.children_named("mapping"))
    {
        let get = |tag: &str| mapping.text_of(tag).unwrap_or("").to_string();
        let (target, key) = (get("target_transform_name"), get("target_attribute_key"));
        let step = child
            .steps
            .iter()
            .find(|s| s.name == target)
            .ok_or_else(|| format!("{}: the template has no `{target}`", inject.name))?;
        // Without a source step the source field is the value itself.
        let values = match get("source_transform").as_str() {
            "" => vec![get("source_field")],
            source => {
                let grid = grids.get(source).ok_or_else(|| {
                    format!("{}: `{key}` does not come from a Data Grid", inject.name)
                })?;
                column(grid, &get("source_field"))?
            }
        };
        if step.type_id == "DataGrid" && (key == "injectionDatalines" || key == "splitter") {
            let entry = lines.entry(target).or_default();
            if key == "splitter" {
                entry.1 = values.first().cloned().unwrap_or_default();
            } else {
                entry.0 = values;
            }
            continue;
        }
        let values = match (step.type_id.as_str(), key.as_str()) {
            ("Denormaliser", "TARGET_AGGREGATION") => {
                values.iter().map(|v| aggregation_code(v)).collect()
            }
            _ => values,
        };
        let slot = slot(&step.type_id, &key).ok_or_else(|| {
            format!(
                "{}: injecting `{key}` into {} is not supported yet",
                inject.name, step.type_id
            )
        })?;
        match slot {
            Slot::Tag(inside, tag) => tags.push((
                target,
                inside,
                tag,
                values.first().cloned().unwrap_or_default(),
            )),
            Slot::Item(inside, item) => items.push((target, inside, item, values)),
            Slot::Row(inside, item, tag) => rows
                .entry(target)
                .or_default()
                .entry((inside, item))
                .or_default()
                .push((tag, values)),
        }
    }
    for step in &mut child.steps {
        for (_, inside, tag, value) in tags.iter().filter(|t| t.0 == step.name) {
            let parent = container(&mut step.element, *inside);
            parent.children.retain(|c| c.name != *tag);
            parent.children.push(element(tag, value));
        }
        for (_, inside, item, values) in items.iter().filter(|i| i.0 == step.name) {
            let parent = container(&mut step.element, Some(inside));
            parent.children.retain(|c| c.name != *item);
            for value in values.iter().filter(|v| !v.is_empty()) {
                parent.children.push(element(item, value));
            }
        }
        for ((inside, item), columns) in rows.remove(&step.name).unwrap_or_default() {
            let parent = container(&mut step.element, inside);
            parent.children.retain(|c| c.name != item);
            let count = columns.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
            for row in 0..count {
                let mut entry = element(item, "");
                entry.children = columns
                    .iter()
                    .filter_map(|(tag, values)| {
                        let value = values.get(row).filter(|v| !v.is_empty())?;
                        Some(element(tag, value))
                    })
                    .collect();
                // A removed or selected field without a name is no entry.
                if !entry.children.is_empty() {
                    parent.children.push(entry);
                }
            }
        }
    }
    for step in &mut child.steps {
        let Some((rows, splitter)) = lines.remove(&step.name) else {
            continue;
        };
        if splitter.is_empty() {
            return unsupported("Data Grid rows without a separator");
        }
        let data = container(&mut step.element, Some("data"));
        data.children.clear();
        for row in rows {
            let mut line = element("line", "");
            line.children = row.split(&splitter).map(|v| element("item", v)).collect();
            data.children.push(line);
        }
    }
    // An injected connection name is the step's connection.
    for step in &mut child.steps {
        step.connection = step.element.text_of("connection").map(str::to_string);
    }
    child.name = file.name.clone();
    for p in &file.parameters {
        if child.parameters.iter().all(|c| c.name != p.name) {
            child.parameters.push(p.clone());
        }
    }
    Ok(child)
}
