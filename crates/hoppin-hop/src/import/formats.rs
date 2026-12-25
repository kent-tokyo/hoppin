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
    pub(crate) mask: String,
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
        _ => return None,
    };
    let known = if date {
        hoppin_engine::funcs::check_date_pattern(&mask).is_ok()
    } else {
        hoppin_engine::supports_hop_number_mask(&mask)
    };
    known.then_some(Carried { mask })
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

fn after(s: &Step, inputs: Vec<(&str, Formats)>) -> Formats {
    let e = &s.element;
    let mut out = Formats::new();
    for (_, formats) in inputs.iter().rev() {
        out.extend(formats.clone());
    }
    match s.type_id.as_str() {
        // Lazy conversion keeps the bytes of the file, not a format.
        "CSVInput" | "CsvInput" if yes(e, "lazy_conversion") => {
            for f in list(e, "fields", "field") {
                if let Some(name) = txt(f, "name") {
                    out.remove(name);
                }
            }
        }
        "TextFileInput" | "TextFileInput2" | "CSVInput" | "CsvInput" | "DataGrid"
        | "FieldSplitter" => declared_fields(s, &mut out),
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
        "StreamLookup" => {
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
            // A change of type or mask is applied by the step itself.
            for m in list(e, "fields", "meta") {
                if let Some(name) = txt(m, "name") {
                    out.remove(name);
                    out.remove(txt(m, "rename").unwrap_or(name));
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
        "Calculator" => {
            for f in e.children_named("calculation") {
                let Some(name) = txt(f, "field_name") else {
                    continue;
                };
                let ty = txt(f, "value_type").unwrap_or("");
                match declared(f, ty, "conversion_mask") {
                    Some(c) => out.insert(name.to_string(), c),
                    None => out.remove(name),
                };
            }
        }
        _ => out.clear(),
    }
    out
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
        let out = after(step, inputs);
        done.insert(name, out.clone());
        out
    }
    let mut done = HashMap::new();
    file.steps
        .iter()
        .filter(|s| matches!(s.type_id.as_str(), "TextFileOutput" | "SelectValues"))
        .map(|s| {
            let mut all = Formats::new();
            for h in file.enabled_hops().filter(|h| h.to == s.name) {
                all.extend(leaving(file, &h.from, &mut done, 0));
            }
            (s.name.clone(), all)
        })
        .collect()
}

fn txt<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.text_of(name).filter(|v| !v.trim().is_empty())
}

fn yes(e: &Element, name: &str) -> bool {
    txt(e, name).is_some_and(|v| v.eq_ignore_ascii_case("Y"))
}
