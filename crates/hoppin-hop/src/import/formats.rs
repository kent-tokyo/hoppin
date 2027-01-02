//! The number and date formats that values carry through a pipeline.
//!
//! In Hop a field keeps the format it was read or made with, and a Text File
//! Output without a format of its own writes the value that way. This follows
//! the formats along the hops; a transform not listed here ends them.

use std::collections::{BTreeMap, HashMap};

use super::*;

/// How Hop writes a `Date` without a format.
pub(super) const DEFAULT_DATE: &str = "yyyy/MM/dd HH:mm:ss.SSS";

/// Written with the locale's symbols, whatever the input used.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Carried {
    /// Empty: the value is written the way its type is written.
    pub(crate) mask: String,
    /// The value is still the text of the file and is written as it is.
    pub(crate) as_read: bool,
    /// A BigNumber text that Hop rewrites without trailing zeros.
    pub(crate) trim_zeros: bool,
    /// A Number, which Hop turns into text as `100.0`.
    pub(crate) number: bool,
}

/// Field name → format, for the fields that leave one transform.
pub(crate) type Formats = BTreeMap<String, Carried>;

/// The format of a declared field, if it changes how the value is written.
fn declared(f: &Element, ty: &str, mask_key: &str) -> Option<Carried> {
    let mask = f.text_of(mask_key).unwrap_or("").to_string();
    let date = matches!(ty, "Date" | "Timestamp");
    let mask = match ty {
        "Date" if mask.is_empty() => DEFAULT_DATE.to_string(),
        "Date" => mask,
        // A Timestamp without a format keeps Hoppin's text.
        "Timestamp" if !mask.is_empty() => mask,
        "Number" | "BigNumber" | "Integer" if !matches!(mask.as_str(), "" | "#") => mask,
        // Hop writes a BigNumber without a format as `7.0` and `2.5`.
        "BigNumber" if mask.is_empty() => "0.0###################".to_string(),
        "Number" | "BigNumber" | "Integer" | "Timestamp" | "Boolean" => String::new(),
        _ => return None,
    };
    let known = if mask.is_empty() {
        true
    } else if date {
        hoppin_engine::funcs::check_date_pattern(&mask).is_ok()
    } else {
        hoppin_engine::supports_hop_number_mask(&mask)
    };
    known.then_some(Carried {
        mask,
        as_read: false,
        trim_zeros: false,
        number: ty == "Number",
    })
}

fn list<'a>(e: &'a Element, parent: &str, child: &'a str) -> Vec<&'a Element> {
    e.child(parent)
        .map(|p| p.children_named(child).collect())
        .unwrap_or_default()
}

/// The fields a transform declares itself, with their types.
fn declared_fields(s: &Step, out: &mut Formats) {
    for f in list(&s.element, "fields", "field") {
        let Some(name) = txt(f, "name") else { continue };
        let ty = txt(f, "type").unwrap_or("String");
        let mask_key = "format";
        match declared(f, ty, mask_key) {
            Some(c) => out.insert(name.to_string(), c),
            None => out.remove(name),
        };
    }
}

/// The fields of a lazy CSV input that stay as the file wrote them. Hop writes
/// every one of them that way into a joined field. For a Text File Output it
/// converts numbers and integers, converts dates as `converts_dates` below
/// says, and drops the trailing zeros of a BigNumber.
fn text_as_read(file: &HopFile, s: &Step) -> Formats {
    let joined = reaches_concat(file, &s.name);
    // Hop writes the text of a field with a format as read, unless a length
    // makes it convert the value.
    let formatted =
        |f: &&Element| txt(f, "format").is_some() && txt(f, "length").is_none_or(|l| l == "-1");
    // Listing the fields of an output makes Hop convert dates, unless the input
    // names its encoding and no output that lists them names another one.
    let encoding = txt(&s.element, "encoding");
    let converts_dates = file.steps.iter().any(|out| {
        out.type_id == "TextFileOutput"
            && !list(&out.element, "fields", "field").is_empty()
            && encoding.is_none_or(|read| {
                txt(&out.element, "encoding").is_some_and(|write| !write.eq_ignore_ascii_case(read))
            })
    });
    list(&s.element, "fields", "field")
        .into_iter()
        .filter(|f| !matches!(txt(f, "type"), None | Some("String")))
        .filter(|f| match txt(f, "type") {
            Some("Integer") => {
                joined
                    && ["format", "decimal", "group"]
                        .iter()
                        .any(|k| txt(f, k).is_some())
            }
            Some("Number") => joined || formatted(f),
            Some("Date" | "Timestamp") => joined || !converts_dates,
            _ => true,
        })
        .filter_map(|f| {
            let text = Carried {
                mask: String::new(),
                as_read: true,
                trim_zeros: !joined && txt(f, "type") == Some("BigNumber") && !formatted(&f),
                number: false,
            };
            Some((txt(f, "name")?.to_string(), text))
        })
        .collect()
}

fn reaches_concat(file: &HopFile, name: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut queue = vec![name];
    while let Some(from) = queue.pop() {
        for hop in file.enabled_hops().filter(|h| h.from == from) {
            if seen.insert(hop.to.as_str()) {
                if file
                    .step(&hop.to)
                    .is_some_and(|s| s.type_id == "ConcatFields")
                {
                    return true;
                }
                queue.push(&hop.to);
            }
        }
    }
    false
}

/// Whether every step after `name` only passes fields through or writes them.
fn only_passes_through(file: &HopFile, name: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut queue = vec![name];
    while let Some(from) = queue.pop() {
        for hop in file.enabled_hops().filter(|h| h.from == from) {
            if !seen.insert(hop.to.as_str()) {
                continue;
            }
            let Some(step) = file.step(&hop.to) else {
                return false;
            };
            let unread = match step.type_id.as_str() {
                "Dummy" | "ConcatFields" | "WriteToLog" | "TransformMetaStructure" => true,
                // A format of its own needs a typed value to apply to.
                "TextFileOutput" => list(&step.element, "fields", "field")
                    .iter()
                    .all(|f| txt(f, "format").is_none()),
                "SelectValues" => list(&step.element, "fields", "meta").is_empty(),
                _ => false,
            };
            if !unread {
                return false;
            }
            queue.push(&hop.to);
        }
    }
    true
}

fn after(s: &Step, inputs: Vec<(&str, Formats)>, keeps_text: Option<Formats>) -> Formats {
    let e = &s.element;
    let mut out = Formats::new();
    for (_, formats) in inputs.iter().rev() {
        out.extend(formats.clone());
    }
    match s.type_id.as_str() {
        // Text that is kept as it came has no format, but integers are
        // converted all the same.
        "CSVInput" | "CsvInput" if keeps_text.is_some() => {
            declared_fields(s, &mut out);
            out.extend(keeps_text.unwrap_or_default());
        }
        "TextFileInput" | "TextFileInput2" | "CSVInput" | "CsvInput" | "DataGrid"
        | "FieldSplitter" | "JsonInput" | "getXMLData" | "ExcelInput" => {
            declared_fields(s, &mut out)
        }
        "Constant" => declared_fields(s, &mut out),
        "Dummy"
        | "SortRows"
        | "FilterRows"
        | "SwitchCase"
        | "Unique"
        | "UniqueRowsByHashSet"
        | "SortedMerge"
        | "Append"
        | "MergeJoin"
        | "JoinRows"
        | "IfNull"
        | "NullIf"
        | "WriteToLog"
        | "BlockingTransform"
        | "BlockUntilTransformsFinish"
        | "DetectLastRow"
        | "CloneRow"
        | "Sequence"
        | "FieldsChangeSequence"
        | "CheckSum"
        | "Delay" => {}
        // The joined field is new; the others pass through.
        "ConcatFields" => {
            if let Some(target) = e
                .child("ConcatFields")
                .and_then(|c| txt(c, "targetFieldName"))
            {
                out.remove(target);
            }
        }
        "StreamLookup" | "FuzzyMatch" => {
            // The stream keeps its formats; looked-up values bring theirs.
            let from = txt(e, "from").unwrap_or_default();
            let lookup = inputs
                .iter()
                .find(|(n, _)| *n == from)
                .map(|(_, f)| f.clone())
                .unwrap_or_default();
            out = inputs
                .iter()
                .find(|(n, _)| *n != from)
                .map(|(_, f)| f.clone())
                .unwrap_or_default();
            for v in list(e, "lookup", "value") {
                let Some(name) = txt(v, "name") else { continue };
                let target = txt(v, "rename").unwrap_or(name);
                match lookup.get(name) {
                    Some(c) => out.insert(target.to_string(), c.clone()),
                    None => out.remove(target),
                };
            }
        }
        // These only add or rewrite a text field; the others keep their format.
        "StringOperations" | "ReplaceString" | "StringCut" => {
            for f in list(e, "fields", "field") {
                let written = txt(f, "out_stream_name").or_else(|| txt(f, "in_stream_name"));
                if let Some(name) = written {
                    out.remove(name);
                }
            }
        }
        "ValueMapper" => {
            if let Some(name) = txt(e, "target_field").or_else(|| txt(e, "field_to_use")) {
                out.remove(name);
            }
        }
        "NumberRange" => {
            if let Some(name) = txt(e, "outputField") {
                out.remove(name);
            }
        }
        "SplitFieldToRows3" => {
            for name in [txt(e, "newfield"), txt(e, "rownum_field")]
                .into_iter()
                .flatten()
            {
                out.remove(name);
            }
        }
        "Coalesce" => {
            for f in list(e, "fields", "field") {
                if let Some(name) = txt(f, "name") {
                    out.remove(name);
                }
            }
        }
        // A value replaced in place keeps the field's format.
        "SetValueConstant"
        | "SetValueField"
        | "SetVariable"
        | "Validator"
        | "Abort"
        | "TableOutput"
        | "InsertUpdate"
        | "Update"
        | "Delete"
        | "SynchronizeAfterMerge" => {}
        // These add fields; a name they write again loses its old format.
        "GetVariable" | "SystemInfo" => {
            for f in list(e, "fields", "field") {
                if let Some(name) = txt(f, "name") {
                    out.remove(name);
                }
            }
        }
        "ScriptValueMod" => {
            for f in list(e, "fields", "field") {
                for key in ["name", "rename"] {
                    if let Some(name) = txt(f, key) {
                        out.remove(name);
                    }
                }
                // What the script's result is written as follows its type.
                if let Some(name) = txt(f, "rename").or_else(|| txt(f, "name"))
                    && let Some(c) = txt(f, "type").and_then(|ty| declared(f, ty, "format"))
                {
                    out.insert(name.to_string(), c);
                }
            }
        }
        "Formula" => {
            for f in e.children_named("formula") {
                for key in ["field_name", "replace_field"] {
                    if let Some(name) = txt(f, key) {
                        out.remove(name);
                    }
                }
            }
        }
        "DBLookup" => {
            for f in list(e, "lookup", "value") {
                if let Some(name) = txt(f, "rename").or_else(|| txt(f, "name")) {
                    out.remove(name);
                }
            }
        }
        // LAG and LEAD copy a value along with its format.
        "AnalyticQuery" => {
            for f in list(e, "fields", "field") {
                if let (Some(name), Some(subject)) = (txt(f, "aggregate"), txt(f, "subject")) {
                    match out.get(subject).cloned() {
                        Some(c) => out.insert(name.to_string(), c),
                        None => out.remove(name),
                    };
                }
            }
        }
        "SelectValues" => {
            let fields = list(e, "fields", "field");
            let renamed: Vec<_> = fields
                .iter()
                .filter_map(|f| {
                    let name = txt(f, "name")?;
                    Some((name, txt(f, "rename").unwrap_or(name)))
                })
                .collect();
            let before = out.clone();
            for (name, _) in &renamed {
                out.remove(*name);
            }
            for (name, target) in &renamed {
                if let Some(c) = before.get(*name) {
                    out.insert((*target).to_string(), c.clone());
                }
            }
            // Fields that are not selected, or removed, carry nothing on.
            if !renamed.is_empty()
                && !list(e, "fields", "select_unspecified")
                    .iter()
                    .any(|u| u.text.trim() == "Y")
            {
                out.retain(|name, _| renamed.iter().any(|(_, target)| target == name));
            }
            for r in list(e, "fields", "remove") {
                if let Some(name) = txt(r, "name") {
                    out.remove(name);
                }
            }
            // A change of type or mask is applied by the step itself. A new
            // date is written with its mask, and a new Number or BigNumber
            // without one as its type.
            for m in list(e, "fields", "meta") {
                if let Some(name) = txt(m, "name") {
                    let target = txt(m, "rename").unwrap_or(name);
                    out.remove(name);
                    out.remove(target);
                    if let Some(ty) = txt(m, "type")
                        && (matches!(ty, "Date" | "Timestamp")
                            || matches!(ty, "Number" | "BigNumber")
                                && txt(m, "conversion_mask").is_none())
                        && let Some(c) = declared(m, ty, "conversion_mask")
                    {
                        out.insert(target.to_string(), c);
                    }
                }
            }
        }
        "GroupBy" | "MemoryGroupBy" => {
            let before = std::mem::take(&mut out);
            for f in list(e, "group", "field") {
                if let Some(name) = txt(f, "name")
                    && let Some(c) = before.get(name)
                {
                    out.insert(name.to_string(), c.clone());
                }
            }
            for f in list(e, "fields", "field") {
                let (Some(name), Some(subject), Some(ty)) =
                    (txt(f, "aggregate"), txt(f, "subject"), txt(f, "type"))
                else {
                    continue;
                };
                if matches!(
                    ty,
                    "SUM"
                        | "AVERAGE"
                        | "MIN"
                        | "MAX"
                        | "FIRST"
                        | "LAST"
                        | "FIRST_INCL_NULL"
                        | "LAST_INCL_NULL"
                ) && let Some(c) = before.get(subject)
                {
                    out.insert(name.to_string(), c.clone());
                }
            }
        }
        "Janino" => {
            for f in e.children_named("formula") {
                let target = txt(f, "replace_field").or_else(|| txt(f, "field_name"));
                let Some(name) = target else { continue };
                match txt(f, "value_type").and_then(|ty| declared(f, ty, "format")) {
                    Some(c) => out.insert(name.to_string(), c),
                    None => out.remove(name),
                };
            }
        }
        "Calculator" => {
            for f in e.children_named("calculation") {
                let Some(name) = txt(f, "field_name") else {
                    continue;
                };
                let ty = txt(f, "value_type").unwrap_or("");
                // A removed field does not reach the next step.
                let removed = txt(f, "remove") == Some("Y");
                match declared(f, ty, "conversion_mask") {
                    Some(c) if !removed => out.insert(name.to_string(), c),
                    _ => out.remove(name),
                };
            }
        }
        _ => out.clear(),
    }
    out
}

/// The String fields that reach a Text File Output with a length, when only
/// transforms that keep it lie between them and the transform declaring it.
/// An output that lists no fields cuts and pads them to it, as Hop does.
pub(super) fn incoming_lengths(file: &HopFile) -> HashMap<String, Vec<(String, u64)>> {
    let lengths = |name: &str| {
        let mut name = name;
        // Fields that transforms on the way add with a length of their own.
        let mut added: Vec<(String, u64)> = Vec::new();
        for _ in 0..200 {
            let mut inputs = file.enabled_hops().filter(|h| h.to == name);
            let step = file.step(&inputs.next()?.from)?;
            if inputs.next().is_some() {
                return None;
            }
            match step.type_id.as_str() {
                "Dummy"
                | "SortRows"
                | "FilterRows"
                | "SwitchCase"
                | "Unique"
                | "UniqueRowsByHashSet"
                | "WriteToLog"
                | "BlockingTransform"
                | "BlockUntilTransformsFinish"
                | "DetectLastRow"
                | "CloneRow"
                | "Delay" => {}
                "StringOperations" | "StringCut" | "NumberRange" | "ValueMapper" => {
                    added.extend(new_lengths(step));
                }
                "DataGrid" | "RowGenerator" | "CSVInput" | "CsvInput" | "TextFileInput"
                | "TextFileInput2" => {
                    let mut all: Vec<(String, u64)> = list(&step.element, "fields", "field")
                        .into_iter()
                        .filter(|f| txt(f, "type").is_none_or(|t| t == "String"))
                        .filter_map(|f| {
                            let length = txt(f, "length")?.trim().parse::<u64>().ok()?;
                            (1..=1_000_000)
                                .contains(&length)
                                .then_some((txt(f, "name")?.to_string(), length))
                        })
                        .collect();
                    all.retain(|(n, _)| added.iter().all(|(a, _)| a != n));
                    all.extend(added);
                    return Some(all);
                }
                _ => return None,
            }
            name = &step.name;
        }
        None
    };
    file.steps
        .iter()
        .filter(|s| s.type_id == "TextFileOutput")
        .filter_map(|s| Some((s.name.clone(), lengths(&s.name)?)))
        .filter(|(_, l)| !l.is_empty())
        .collect()
}

/// The lengths Hop gives the String fields these transforms add.
fn new_lengths(s: &Step) -> Vec<(String, u64)> {
    let e = &s.element;
    match s.type_id.as_str() {
        "StringOperations" | "StringCut" => list(e, "fields", "field")
            .into_iter()
            .filter_map(|f| Some((txt(f, "out_stream_name")?.to_string(), 100)))
            .collect(),
        "NumberRange" => txt(e, "outputField")
            .map(|n| (n.to_string(), 255))
            .into_iter()
            .collect(),
        "ValueMapper" => {
            let longest = list(e, "fields", "field")
                .into_iter()
                .filter_map(|f| f.text_of("target_value"))
                .chain(e.text_of("non_match_default"))
                .map(|v| v.chars().count() as u64)
                .max()
                .unwrap_or(0);
            txt(e, "target_field")
                .filter(|_| longest > 0)
                .map(|n| (n.to_string(), longest))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The formats of the fields that reach each transform.
pub(super) fn incoming_formats(file: &HopFile) -> HashMap<String, Formats> {
    fn leaving<'a>(
        file: &'a HopFile,
        name: &'a str,
        done: &mut HashMap<&'a str, Formats>,
        depth: usize,
    ) -> Formats {
        if let Some(f) = done.get(name) {
            return f.clone();
        }
        // A loop or a very long chain carries nothing.
        if depth > 200 {
            return Formats::new();
        }
        let Some(step) = file.step(name) else {
            return Formats::new();
        };
        done.insert(name, Formats::new());
        let inputs = file
            .enabled_hops()
            .filter(|h| h.to == name)
            .map(|h| (h.from.as_str(), leaving(file, &h.from, done, depth + 1)))
            .collect();
        let as_read = keeps_text(file, step).then(|| text_as_read(file, step));
        let out = after(step, inputs, as_read);
        done.insert(name, out.clone());
        out
    }
    let mut done = HashMap::new();
    let mut found: HashMap<String, Formats> = file
        .steps
        .iter()
        .filter(|s| keeps_text(file, s))
        .map(|s| (s.name.clone(), text_as_read(file, s)))
        .collect();
    found.extend(
        file.steps
            .iter()
            .filter(|s| {
                matches!(
                    s.type_id.as_str(),
                    "TextFileOutput" | "SelectValues" | "ConcatFields"
                )
            })
            .map(|s| {
                let mut all = Formats::new();
                for h in file.enabled_hops().filter(|h| h.to == s.name) {
                    all.extend(leaving(file, &h.from, &mut done, 0));
                }
                (s.name.clone(), all)
            }),
    );
    found
}

/// A lazy CSV input whose numbers and dates may stay as the file wrote them.
fn keeps_text(file: &HopFile, s: &Step) -> bool {
    matches!(s.type_id.as_str(), "CSVInput" | "CsvInput")
        && yes(&s.element, "lazy_conversion")
        && only_passes_through(file, &s.name)
}

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).filter(|v| !v.trim().is_empty())
}

fn yes(e: &Element, name: &str) -> bool {
    txt(e, name).is_some_and(|v| v.eq_ignore_ascii_case("Y"))
}
