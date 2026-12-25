//! `${NAME}` substitution and paths relative to the definition.

use super::*;

/// Replaces `${NAME}` (and `${NAME:-default}`) with values; errors list
/// every unknown name.
pub fn substitute(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<String, Vec<String>> {
    substitute_only(s, lookup, |_| true)
}

pub(crate) fn substitute_only(
    s: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    selected: impl Fn(&str) -> bool,
) -> Result<String, Vec<String>> {
    let mut out = String::new();
    let mut rest = s;
    let mut missing = Vec::new();
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find('}') {
            Some(j) => {
                let inner = after[..j].trim();
                // `${NAME:-default}`: the default when NAME has no value or
                // an empty one.
                let (name, default) = match inner.split_once(":-") {
                    Some((n, d)) => (n.trim(), Some(d)),
                    None => (inner, None),
                };
                // `${1}` is a regular expression group, never a parameter.
                if !selected(name) || (!name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
                {
                    out.push_str(&rest[i..i + j + 3]);
                    rest = &after[j + 1..];
                    continue;
                }
                match (lookup(name), default) {
                    (Some(v), Some(d)) if v.is_empty() => out.push_str(d),
                    (Some(v), _) => out.push_str(&v),
                    (None, Some(d)) => out.push_str(d),
                    (None, None) => missing.push(name.to_string()),
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(missing)
    }
}

/// Resolves a relative path against the definition file's folder.
pub fn resolve_path(file: &str, base: &Path) -> PathBuf {
    let p = PathBuf::from(file);
    if p.is_relative() { base.join(p) } else { p }
}
