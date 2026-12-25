//! YAML documents, including the Apache Hop way of reading them.

use super::*;

/// The rows of a YAML text: the documents (one row each), or the items
/// of the one document's list (or the list at `at`). A plain value in a
/// list becomes a row with it in the only column asked for (`value` when
/// none or several are).
pub(super) fn yaml_documents(text: &str) -> Result<Vec<J>, String> {
    let mut docs: Vec<J> =
        serde_saphyr::from_multiple(text).map_err(|e| format!("not valid YAML: {e}"))?;
    docs.retain(|d| !d.is_null());
    if !text.ends_with('\n')
        && let Some(last) = docs.last_mut().and_then(last_text)
    {
        // A block scalar (`|`) ending the file without a line break has
        // none (the YAML reader adds one).
        let body = last.trim_end_matches('\n');
        if last.ends_with('\n')
            && body
                .lines()
                .last()
                .is_some_and(|l| text.trim_end().ends_with(l.trim()))
        {
            last.pop();
        }
    }
    Ok(docs)
}

pub(super) fn yaml_items(
    text: &str,
    at: Option<&str>,
    columns: &[String],
) -> Result<Vec<J>, String> {
    let mut docs = yaml_documents(text)?;
    let doc = match docs.len() {
        0 => return Ok(Vec::new()),
        1 => docs.pop().expect("one"),
        _ => J::Array(docs),
    };
    let doc = match (at, doc) {
        (None, J::Object(m)) => J::Array(vec![J::Object(m)]),
        (_, d) => d,
    };
    let key = match columns {
        [one] => one.clone(),
        _ => "value".to_string(),
    };
    Ok(items_at(doc, at)?
        .into_iter()
        .map(|v| match v {
            J::Object(m) => J::Object(m),
            other => {
                let mut m = Map::new();
                m.insert(key.clone(), other);
                J::Object(m)
            }
        })
        .collect())
}

/// Match Hop's map value rendering for string fields (in insertion order).
pub(super) fn hop_yaml_text(v: &J) -> String {
    match v {
        J::Null => "null".into(),
        J::String(s) => s.clone(),
        J::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{k}:  {}", hop_yaml_text(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        J::Array(a) => format!(
            "[{}]",
            a.iter().map(hop_yaml_text).collect::<Vec<_>>().join(", ")
        ),
        other => other.to_string(),
    }
}

pub(super) fn contains_nested_array(v: &J) -> bool {
    match v {
        J::Array(_) => true,
        J::Object(m) => m.values().any(contains_nested_array),
        _ => false,
    }
}

/// Dotted keys and array wildcards; filters and recursive descent are refused.
pub(super) fn hop_yaml_path(path: &str) -> Result<Vec<Vec<crate::funcs::JsonStep>>, String> {
    let p = path.trim().strip_prefix('$').unwrap_or(path.trim());
    if p.is_empty() {
        return Err("a YAML field path is required".into());
    }
    let mut parts = Vec::new();
    for part in p.split("[*]") {
        if part.contains(['[', ']', '*', '?', '(', ')', '@', '$'])
            || part.contains("..")
            || part.ends_with('.')
        {
            return Err("only dotted keys and [*] array wildcards are supported".into());
        }
        parts.push(crate::funcs::json_path(part)?);
    }
    if parts.iter().all(Vec::is_empty) {
        return Err("a YAML field path is required".into());
    }
    Ok(parts)
}

pub(super) fn hop_yaml_values<'a>(doc: &'a J, path: &str, list_element: bool) -> Vec<&'a J> {
    let path = if list_element {
        path.strip_prefix("$[*]").unwrap_or(path)
    } else {
        path
    };
    let Ok(parts) = hop_yaml_path(path) else {
        return Vec::new();
    };
    let mut current = vec![doc];
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            current = current
                .into_iter()
                .flat_map(|v| match v {
                    J::Array(a) => a.iter().collect::<Vec<_>>(),
                    J::Object(m) => m.values().collect(),
                    _ => Vec::new(),
                })
                .collect();
        }
        current = current
            .into_iter()
            .map(|v| crate::funcs::json_follow(v, part).unwrap_or(&J::Null))
            .collect();
    }
    current
        .into_iter()
        .flat_map(|v| match v {
            J::Array(a) => a.iter().collect::<Vec<_>>(),
            _ => vec![v],
        })
        .collect()
}

/// Hop reads each selected field as a list, zips the lists to the longest,
/// broadcasts singleton values, and fills missing positions with nulls.
pub(super) fn hop_yaml_items(
    text: &str,
    at: Option<&str>,
    columns: &[String],
) -> Result<Vec<J>, String> {
    if columns.is_empty() {
        return Err("hop-yaml requires explicit columns".into());
    }
    for path in columns {
        hop_yaml_path(path)?;
    }
    let docs = yaml_documents(text)?;
    let mut rows = Vec::new();
    for document in docs {
        let list_document = at.is_none() && document.is_array();
        let items = if at.is_some() {
            items_at(document, at)?
        } else {
            match document {
                J::Array(a) => a,
                other => vec![other],
            }
        };
        for doc in items {
            let doc = match doc {
                J::Object(_) => doc,
                other => {
                    let mut map = Map::new();
                    map.insert(
                        if columns.len() == 1 {
                            columns[0].clone()
                        } else {
                            "value".into()
                        },
                        other,
                    );
                    J::Object(map)
                }
            };
            let fields: Vec<Vec<J>> = columns
                .iter()
                .map(|path| {
                    let values = hop_yaml_values(&doc, path, list_document);
                    if values.is_empty() {
                        vec![J::Null]
                    } else {
                        values.into_iter().cloned().collect()
                    }
                })
                .collect();
            let count = fields.iter().map(Vec::len).max().unwrap_or(1);
            for index in 0..count {
                let mut row = Map::new();
                for (name, values) in columns.iter().zip(&fields) {
                    let v = if values.len() == 1 {
                        &values[0]
                    } else {
                        values.get(index).unwrap_or(&J::Null)
                    };
                    if contains_nested_array(v) {
                        return Err("hop-yaml nested list values are not supported yet".into());
                    }
                    let v = if v.is_object() {
                        J::String(hop_yaml_text(v))
                    } else {
                        v.clone()
                    };
                    row.insert(name.clone(), v);
                }
                rows.push(J::Object(row));
            }
        }
    }
    Ok(rows)
}
