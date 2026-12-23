//! Hop's Metadata Injection when what it injects is fixed: the settings come
//! from Data Grid rows, so the template can be filled in while importing.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::model::{HopFile, Step};
use crate::project::Project;
use crate::xml::Element;

/// Where an injected setting goes in the target transform's XML.
enum Slot {
    /// A tag of the transform itself.
    Tag(&'static str),
    /// Tag `tag` of each `item` element, inside `container` when there is one.
    Row(Option<&'static str>, &'static str, &'static str),
}

fn slot(type_id: &str, key: &str) -> Option<Slot> {
    use Slot::{Row, Tag};
    let fields = Some("fields");
    Some(match (type_id, key) {
        ("SelectValues", "FIELD_NAME") => Row(fields, "field", "name"),
        ("SelectValues", "FIELD_RENAME") => Row(fields, "field", "rename"),
        ("SelectValues", "REMOVE_NAME") => Row(fields, "remove", "name"),
        ("SelectValues", "META_NAME") => Row(fields, "meta", "name"),
        ("SelectValues", "META_TYPE") => Row(fields, "meta", "type"),
        ("SortedMerge", "FIELD_NAME") => Row(fields, "field", "name"),
        ("SortedMerge", "ASCENDING") => Row(fields, "field", "ascending"),
        ("Calculator", "field_name") => Row(None, "calculation", "field_name"),
        ("Calculator", "calc_type") => Row(None, "calculation", "calc_type"),
        ("Calculator", "field_a") => Row(None, "calculation", "field_a"),
        ("Calculator", "field_b") => Row(None, "calculation", "field_b"),
        ("Calculator", "value_type") => Row(None, "calculation", "value_type"),
        ("Sequence", "valuename") => Tag("valuename"),
        ("Sequence", "increment_by") => Tag("increment_by"),
        ("Sequence", "start_at") => Tag("start_at"),
        ("Sequence", "max_value") => Tag("max_value"),
        ("Abort", "message") => Tag("message"),
        ("Abort", "row_threshold") => Tag("row_threshold"),
        ("RowGenerator", "limit") => Tag("limit"),
        _ => return None,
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

/// The values of one column of a Data Grid.
fn column(grid: &Step, field: &str) -> Result<Vec<String>, String> {
    let e = &grid.element;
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
    if file.enabled_hops().any(|h| h.from == inject.name) {
        return unsupported("using the template's rows in the next transform");
    }
    if file
        .steps
        .iter()
        .any(|s| s.name != inject.name && !matches!(s.type_id.as_str(), "DataGrid" | "Dummy"))
    {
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
        .filter(|s| s.type_id == "DataGrid")
        .map(|s| (s.name.as_str(), s))
        .collect();
    // Target step → (container, item) → tag → values.
    type Rows = BTreeMap<(Option<&'static str>, &'static str), Vec<(&'static str, Vec<String>)>>;
    let mut rows: BTreeMap<String, Rows> = BTreeMap::new();
    let mut tags: Vec<(String, &'static str, String)> = Vec::new();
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
        let slot = slot(&step.type_id, &key).ok_or_else(|| {
            format!(
                "{}: injecting `{key}` into {} is not supported yet",
                inject.name, step.type_id
            )
        })?;
        let grid = grids
            .get(get("source_transform").as_str())
            .ok_or_else(|| format!("{}: `{key}` does not come from a Data Grid", inject.name))?;
        let values = column(grid, &get("source_field"))?;
        match slot {
            Slot::Tag(tag) => tags.push((target, tag, values.first().cloned().unwrap_or_default())),
            Slot::Row(container, item, tag) => rows
                .entry(target)
                .or_default()
                .entry((container, item))
                .or_default()
                .push((tag, values)),
        }
    }
    for step in &mut child.steps {
        for (_, tag, value) in tags.iter().filter(|t| t.0 == step.name) {
            step.element.children.retain(|c| c.name != *tag);
            step.element.children.push(element(tag, value));
        }
        for ((container, item), columns) in rows.remove(&step.name).unwrap_or_default() {
            let parent = match container {
                Some(name) => {
                    if step.element.child(name).is_none() {
                        step.element.children.push(element(name, ""));
                    }
                    step.element
                        .children
                        .iter_mut()
                        .find(|c| c.name == name)
                        .expect("just added")
                }
                None => &mut step.element,
            };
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
    child.name = file.name.clone();
    for p in &file.parameters {
        if child.parameters.iter().all(|c| c.name != p.name) {
            child.parameters.push(p.clone());
        }
    }
    Ok(child)
}
