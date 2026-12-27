//! Turns the English messages in an [`Inspection`] into codes with
//! parameters, so the UI can show them in its own language.
//!
//! The reader crates write messages for the command line. The tests below
//! build each message from the real types, so a change in wording fails
//! here instead of silently showing English in the UI.

use std::collections::BTreeMap;

use hoppin_csv::Inspection;
use serde::Serialize;

/// One thing to check, for the UI. `text` is the original English message,
/// shown when the UI does not know `code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub code: &'static str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<&'static str, String>,
    pub text: String,
}

impl Issue {
    pub(crate) fn new(code: &'static str, text: &str) -> Issue {
        Issue {
            code,
            params: BTreeMap::new(),
            text: text.to_string(),
        }
    }

    pub(crate) fn with(mut self, key: &'static str, value: impl Into<String>) -> Issue {
        self.params.insert(key, value.into());
        self
    }
}

/// Every warning, isolated row and suspected mojibake, in that order.
pub fn issues(i: &Inspection) -> Vec<Issue> {
    let names: Vec<String> = i.columns.iter().map(|c| c.name.clone()).collect();
    let mut out: Vec<Issue> = i.warnings.iter().map(|w| warning(w)).collect();
    for b in &i.invalid_examples {
        out.push(bad_row(&b.reason, &names).with("line", b.line.to_string()));
    }
    for m in &i.mojibake_examples {
        out.push(
            mojibake(&m.kind)
                .with("line", m.line.to_string())
                .with("column", m.column.clone()),
        );
    }
    out
}

/// The text between the first pair of backticks, and what follows it.
fn quoted(s: &str) -> Option<(&str, &str)> {
    let start = s.find('`')? + 1;
    let len = s[start..].find('`')?;
    Some((&s[start..start + len], &s[start + len + 1..]))
}

fn warning(w: &str) -> Issue {
    let unknown = || Issue::new("other", w);
    if let Some(rest) = w.strip_prefix("empty column name renamed to ") {
        return match quoted(rest) {
            Some((to, _)) => Issue::new("empty_column_name", w).with("to", to),
            None => unknown(),
        };
    }
    if let Some(rest) = w.strip_prefix("duplicate column name ") {
        if let Some((from, rest)) = quoted(rest)
            && let Some((to, _)) = quoted(rest)
        {
            return Issue::new("duplicate_column_name", w)
                .with("from", from)
                .with("to", to);
        }
        return unknown();
    }
    if let Some(rest) = w.strip_prefix("encoding guess ") {
        return match quoted(rest) {
            Some((enc, _)) => Issue::new("encoding_uncertain", w).with("encoding", enc),
            None => unknown(),
        };
    }
    // column `金額`: 3 values are not decimal (first at line 12)
    if let Some(rest) = w.strip_prefix("column ")
        && let Some((column, rest)) = quoted(rest)
    {
        let parsed = (|| {
            let rest = rest.strip_prefix(": ")?;
            let (count, rest) = rest.split_once(" values are not ")?;
            let (ty, rest) = rest.split_once(" (first at line ")?;
            let line = rest.strip_suffix(')')?;
            Some((count, ty, line))
        })();
        if let Some((count, ty, line)) = parsed {
            return Issue::new("type_errors", w)
                .with("column", column)
                .with("count", count)
                .with("type", ty)
                .with("line", line);
        }
    }
    unknown()
}

fn bad_row(reason: &str, names: &[String]) -> Issue {
    // expected 2 fields, found 1
    if let Some(rest) = reason.strip_prefix("expected ")
        && let Some((expected, found)) = rest.split_once(" fields, found ")
    {
        return Issue::new("field_count", reason)
            .with("expected", expected)
            .with("found", found);
    }
    // column 2: bytes not valid in cp932 (shown as U+FFFD)
    if let Some(rest) = reason.strip_prefix("column ")
        && let Some((col, rest)) = rest.split_once(": bytes not valid in ")
        && let Some(enc) = rest.strip_suffix(" (shown as U+FFFD)")
    {
        let name = col
            .parse::<usize>()
            .ok()
            .and_then(|n| names.get(n.wrapping_sub(1)))
            .cloned()
            .unwrap_or_else(|| col.to_string());
        return Issue::new("invalid_bytes", reason)
            .with("column", name)
            .with("encoding", enc);
    }
    Issue::new("other", reason)
}

fn mojibake(kind: &str) -> Issue {
    let code = match kind {
        "contains U+FFFD (undecodable bytes)" => "mojibake_replacement",
        "looks like UTF-8 text read as Shift_JIS" => "mojibake_utf8_as_sjis",
        "looks like UTF-8 text read as Latin-1" => "mojibake_utf8_as_latin1",
        _ => "mojibake_other",
    };
    Issue::new(code, kind)
}

#[cfg(test)]
#[path = "../tests/unit/messages_tests.rs"]
mod tests;
