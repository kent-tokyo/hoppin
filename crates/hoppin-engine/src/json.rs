//! JSON and JSON Lines files: `json-input` and `json-output` steps.
//!
//! Input: an array of objects (optionally found under a dotted `path`, such
//! as `data.items`) or one object per line. Nested objects become columns
//! named with dots (`customer.name`); arrays stay JSON text. Column types
//! come from the first rows: integers, exact decimals, booleans, text.
//!
//! `explode` turns an array inside each record (order lines inside an
//! order) into one row per element: the record's other columns repeat and
//! the element's keys become columns named after the array (`lines.sku`).
//!
//! Output: one object per line (JSON Lines) or one array.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::output::OutputFile;
use serde_json::{Map, Value as J};

mod columns;
mod source;
mod write;
mod yaml;
pub use source::JsonSource;
use source::last_text;
pub use write::JsonWriter;
use yaml::{hop_yaml_items, hop_yaml_path, yaml_items};

pub use columns::{JsonExplode, YamlFields};
#[cfg(test)]
use write::json_value;

/// `format` of a JSON step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFormat {
    /// One object per line.
    Lines,
    /// Internal test capture: preserve non-finite floats as strings.
    TestLines,
    /// One array of objects.
    Array,
    /// YAML (input only): a list, one mapping, or several documents
    /// (`---`), each document one row.
    Yaml,
    /// Hop YAML input: selected lists are aligned by position.
    HopYaml,
}

impl JsonFormat {
    /// `lines`, `jsonl`, `ndjson`, `array`, `json`; `None`/`auto`: `None`.
    pub fn parse(s: Option<&str>) -> Result<Option<JsonFormat>, String> {
        Ok(match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("" | "auto") => None,
            Some("lines" | "jsonl" | "ndjson" | "json-lines") => Some(JsonFormat::Lines),
            Some("__test_lines") => Some(JsonFormat::TestLines),
            Some("array" | "json") => Some(JsonFormat::Array),
            Some("yaml" | "yml") => Some(JsonFormat::Yaml),
            Some("hop-yaml") => Some(JsonFormat::HopYaml),
            Some(other) => {
                return Err(format!(
                    "format `{other}` is not known; write format = \"lines\" (one object per line), format = \"array\" or format = \"yaml\""
                ));
            }
        })
    }
}

/// `explode` of a JSON step: arrays inside each record made into rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Explode {
    /// Column names of the arrays (as the record flattens: `order.lines`),
    /// one level after another (`lines`, then `lines.serials`).
    pub paths: Vec<String>,
    /// Column for each level's element position (1, 2, ...), in the order
    /// of `paths`.
    pub index: Vec<String>,
    /// Keep a record whose array is empty or missing, as one row with empty
    /// element columns (default), instead of dropping it.
    pub keep_empty: bool,
}

impl Explode {
    /// Nothing to explode.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Checks the settings; `what` names the step in messages.
    pub fn check(&self) -> Result<(), String> {
        if self.index.len() > self.paths.len() {
            return Err(format!(
                "`explode-index` names {} columns for {} arrays in `explode`; give one name per array",
                self.index.len(),
                self.paths.len()
            ));
        }
        for p in &self.paths {
            if p.trim().is_empty() || p.contains(['[', ']', '*']) {
                return Err(format!(
                    "explode `{p}`: name the array by its key, with dots for nested keys, for example explode = \"lines\" or \"order.lines\""
                ));
            }
        }
        Ok(())
    }
}

/// The array of rows at dotted path `at` inside `doc` (the document itself
/// when `at` is `None`).
pub(crate) fn items_at(doc: J, at: Option<&str>) -> Result<Vec<J>, String> {
    // `$`: the whole document is one row.
    if at == Some("$") {
        return Ok(vec![doc]);
    }
    let mut node = doc;
    if let Some(p) = at {
        for part in p.split('.').filter(|s| !s.is_empty()) {
            node = match node {
                J::Object(mut m) => match m.remove(part) {
                    Some(v) => v,
                    None => {
                        let keys: Vec<&str> = m.keys().map(String::as_str).collect();
                        let hint = crate::suggest::closest(part, keys.iter().copied())
                            .map(|c| format!("did you mean `{c}`? "))
                            .unwrap_or_default();
                        return Err(format!(
                            "path `{p}`: no key `{part}` ({hint}keys: {})",
                            keys.join(", ")
                        ));
                    }
                },
                _ => {
                    return Err(format!("path `{p}`: `{part}` is not inside an object"));
                }
            };
        }
    }
    match node {
        J::Array(a) => Ok(a),
        J::Object(_) => Err(match first_array(&node, "") {
            None => "the document is an object, not an array of rows".to_string(),
            Some(p) => format!(
                "the document is an object; name the array of rows with path, for example path = \"{p}\""
            ),
        }),
        _ => Err("the document is not an array of rows".into()),
    }
}

/// The value at dotted path `at` inside `doc`, if there is one.
pub(crate) fn value_at<'a>(doc: &'a J, at: &str) -> Option<&'a J> {
    let mut node = doc;
    for part in at.split('.').filter(|s| !s.is_empty()) {
        node = node.as_object()?.get(part)?;
    }
    Some(node)
}

/// Dotted path of the first array of objects inside `v`, depth first.
fn first_array(v: &J, prefix: &str) -> Option<String> {
    let J::Object(m) = v else { return None };
    for (k, child) in m {
        let here = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match child {
            J::Array(_) => return Some(here),
            J::Object(_) => {
                if let Some(p) = first_array(child, &here) {
                    return Some(p);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[path = "../tests/unit/json_tests.rs"]
mod tests;
