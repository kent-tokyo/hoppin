//! `run --check --update-approvals`: entries of `accept-findings` without a
//! mark of the content get one, in the file.

use std::collections::BTreeMap;
use std::path::Path;

use hoppin_engine::design::Finding;

/// Rewrites the entries that accept a finding without a mark and returns
/// how many. The rest of the file stays as it is. Entries whose mark no
/// longer matches are left: they have to be looked at.
pub(super) fn update(file: &Path, found: &mut [Finding]) -> Result<usize, String> {
    let marked: BTreeMap<String, String> = found
        .iter()
        .filter(|f| f.unmarked)
        .map(|f| (f.key(), f.entry.clone()))
        .collect();
    if marked.is_empty() {
        return Ok(0);
    }
    let fail = |e: &dyn std::fmt::Display| format!("cannot update {}: {e}", file.display());
    let src = std::fs::read_to_string(file).map_err(|e| fail(&e))?;
    let mut doc: toml_edit::DocumentMut =
        src.parse().map_err(|e: toml_edit::TomlError| fail(&e))?;
    let list = doc
        .get_mut("accept-findings")
        .and_then(toml_edit::Item::as_array_mut)
        .ok_or_else(|| fail(&"no accept-findings list"))?;
    let mut n = 0;
    for value in list.iter_mut() {
        if let Some(entry) = value.as_str().and_then(|key| marked.get(key)) {
            let decor = value.decor().clone();
            *value = entry.as_str().into();
            *value.decor_mut() = decor;
            n += 1;
        }
    }
    let mut out = doc.to_string();
    // The parser writes `\n` line ends.
    if src.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    std::fs::write(file, out).map_err(|e| fail(&e))?;
    for f in found.iter_mut() {
        f.unmarked = false;
    }
    Ok(n)
}
