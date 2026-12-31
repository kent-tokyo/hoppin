//! Hop finds a field by its name ignoring letter case. The settings that
//! refer to a field in another case get the spelling it was declared with.

use std::collections::{HashMap, HashSet};

use super::*;

/// Where each transform names a field it reads: the path to the element.
fn references(type_id: &str) -> &'static [&'static [&'static str]] {
    match type_id {
        "SortRows" | "Unique" | "UniqueRowsByHashSet" => &[&["fields", "field", "name"]],
        "SelectValues" => &[
            &["fields", "field", "name"],
            &["fields", "meta", "name"],
            &["fields", "remove", "name"],
        ],
        "GroupBy" | "MemoryGroupBy" => {
            &[&["group", "field", "name"], &["fields", "field", "subject"]]
        }
        "FilterRows" => &[
            &["compare", "condition", "leftvalue"],
            &["compare", "condition", "rightvalue"],
        ],
        "StringOperations" | "ReplaceString" | "StringCut" => {
            &[&["fields", "field", "in_stream_name"]]
        }
        "ValueMapper" => &[&["field_to_use"]],
        "SwitchCase" => &[&["fieldname"]],
        "MergeJoin" => &[&["keys_1", "key"], &["keys_2", "key"]],
        _ => &[],
    }
}

/// The names the pipeline's sources and calculations give their fields, by
/// lower case. A name declared in several spellings is left out.
fn declared(file: &HopFile) -> HashMap<String, String> {
    let mut spellings: HashMap<String, HashSet<&str>> = HashMap::new();
    for s in &file.steps {
        let paths: &[&[&str]] = match s.type_id.as_str() {
            "DataGrid" | "RowGenerator" | "Constant" | "CSVInput" | "CsvInput"
            | "TextFileInput" | "TextFileInput2" | "ExcelInput" | "JsonInput" => {
                &[&["fields", "field", "name"]]
            }
            "Calculator" => &[&["calculation", "field_name"]],
            "SelectValues" => &[
                &["fields", "field", "rename"],
                &["fields", "meta", "rename"],
            ],
            _ => &[],
        };
        for path in paths {
            each(&s.element, path, &mut |text| {
                if !text.is_empty() {
                    spellings
                        .entry(text.to_lowercase())
                        .or_default()
                        .insert(text);
                }
            });
        }
    }
    spellings
        .into_iter()
        .filter(|(_, all)| all.len() == 1)
        .filter_map(|(lower, all)| Some((lower, all.into_iter().next()?.to_string())))
        .collect()
}

fn each<'a>(element: &'a Element, path: &[&'a str], visit: &mut impl FnMut(&'a str)) {
    let Some((first, rest)) = path.split_first() else {
        return visit(&element.text);
    };
    for child in element.children_named(first) {
        each(child, rest, visit);
    }
}

fn rewrite(element: &mut Element, path: &[&str], names: &HashMap<String, String>) {
    let Some((first, rest)) = path.split_first() else {
        if let Some(name) = names.get(&element.text.to_lowercase()) {
            element.text.clone_from(name);
        }
        return;
    };
    for child in element.children.iter_mut().filter(|c| c.name == *first) {
        rewrite(child, rest, names);
    }
}

/// The columns each Text File Output lists in another case than declared, as
/// (declared, listed): Hop writes the listed spelling in the header.
pub(super) type Listed = HashMap<String, Vec<(String, String)>>;

/// The header names that start with a byte order mark, per Text File Output:
/// the ones it lists with a mark, or, when it lists none, the ones of the CSV
/// input that reaches it through transforms that keep its columns.
pub(super) fn marked_headers(file: &HopFile) -> Listed {
    let marked = |element: &Element| {
        list_names(element)
            .into_iter()
            .filter(|n| n.attrs.iter().any(|(k, _)| k == crate::xml::BOM_ATTR))
            .map(|n| (n.text.clone(), format!("\u{feff}{}", n.text)))
            .collect::<Vec<_>>()
    };
    let mut found = Listed::new();
    for output in file.steps.iter().filter(|s| s.type_id == "TextFileOutput") {
        let mut renames = marked(&output.element);
        if list_names(&output.element).is_empty() {
            let mut name = output.name.as_str();
            for _ in 0..200 {
                let mut inputs = file.enabled_hops().filter(|h| h.to == name);
                let Some(step) = inputs.next().and_then(|h| file.step(&h.from)) else {
                    break;
                };
                if inputs.next().is_some() {
                    break;
                }
                match step.type_id.as_str() {
                    "Dummy"
                    | "SortRows"
                    | "FilterRows"
                    | "SwitchCase"
                    | "Unique"
                    | "UniqueRowsByHashSet"
                    | "WriteToLog" => name = &step.name,
                    "CSVInput" | "CsvInput" => {
                        renames = marked(&step.element);
                        break;
                    }
                    _ => break,
                }
            }
        }
        if !renames.is_empty() {
            found.insert(output.name.clone(), renames);
        }
    }
    found
}

fn list_names(element: &Element) -> Vec<&Element> {
    element
        .child("fields")
        .into_iter()
        .flat_map(|f| f.children_named("field"))
        .filter_map(|f| f.child("name"))
        .collect()
}

pub(super) fn canonical(file: &HopFile) -> (HopFile, Listed) {
    let names = declared(file);
    let mut file = file.clone();
    let mut listed = Listed::new();
    for s in &mut file.steps {
        for path in references(&s.type_id) {
            rewrite(&mut s.element, path, &names);
        }
        if s.type_id == "TextFileOutput" {
            let mut renames = Vec::new();
            each(&s.element, &["fields", "field", "name"], &mut |text| {
                if let Some(name) = names.get(&text.to_lowercase())
                    && name != text
                {
                    renames.push((name.clone(), text.to_string()));
                }
            });
            if !renames.is_empty() {
                listed.insert(s.name.clone(), renames);
            }
        }
    }
    (file, listed)
}
