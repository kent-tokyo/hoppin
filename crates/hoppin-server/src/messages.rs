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
    fn new(code: &'static str, text: &str) -> Issue {
        Issue {
            code,
            params: BTreeMap::new(),
            text: text.to_string(),
        }
    }

    fn with(mut self, key: &'static str, value: impl Into<String>) -> Issue {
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
        if let Some((from, rest)) = quoted(rest) {
            if let Some((to, _)) = quoted(rest) {
                return Issue::new("duplicate_column_name", w)
                    .with("from", from)
                    .with("to", to);
            }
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
    if let Some(rest) = w.strip_prefix("column ") {
        if let Some((column, rest)) = quoted(rest) {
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
    }
    unknown()
}

fn bad_row(reason: &str, names: &[String]) -> Issue {
    // expected 2 fields, found 1
    if let Some(rest) = reason.strip_prefix("expected ") {
        if let Some((expected, found)) = rest.split_once(" fields, found ") {
            return Issue::new("field_count", reason)
                .with("expected", expected)
                .with("found", found);
        }
    }
    // column 2: bytes not valid in cp932 (shown as U+FFFD)
    if let Some(rest) = reason.strip_prefix("column ") {
        if let Some((col, rest)) = rest.split_once(": bytes not valid in ") {
            if let Some(enc) = rest.strip_suffix(" (shown as U+FFFD)") {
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
        }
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
mod tests {
    use super::*;
    use hoppin_csv::BadReason;
    use hoppin_encoding::TextEncoding;
    use hoppin_encoding::mojibake::Mojibake;

    #[test]
    fn bad_rows_from_the_real_messages() {
        let names = vec!["店舗".to_string(), "金額".to_string()];
        let r = BadReason::FieldCount {
            expected: 2,
            found: 1,
        }
        .to_string();
        let i = bad_row(&r, &names);
        assert_eq!(i.code, "field_count");
        assert_eq!(i.params["expected"], "2");
        assert_eq!(i.params["found"], "1");

        let r = BadReason::InvalidBytes {
            encoding: TextEncoding::ShiftJis,
            column: 2,
        }
        .to_string();
        let i = bad_row(&r, &names);
        assert_eq!(i.code, "invalid_bytes", "{r}");
        assert_eq!(i.params["column"], "金額");
        assert_eq!(i.params["encoding"], "cp932");
    }

    #[test]
    fn mojibake_kinds_from_the_real_messages() {
        for (kind, code) in [
            (Mojibake::ReplacementChar, "mojibake_replacement"),
            (Mojibake::Utf8AsShiftJis, "mojibake_utf8_as_sjis"),
            (Mojibake::Utf8AsLatin1, "mojibake_utf8_as_latin1"),
        ] {
            assert_eq!(mojibake(&kind.to_string()).code, code, "{kind}");
        }
    }

    #[test]
    fn warnings() {
        let w = warning("duplicate column name `金額` renamed to `金額_2`");
        assert_eq!(w.code, "duplicate_column_name");
        assert_eq!(w.params["from"], "金額");
        assert_eq!(w.params["to"], "金額_2");

        let w = warning("empty column name renamed to `column_4`");
        assert_eq!(w.code, "empty_column_name");
        assert_eq!(w.params["to"], "column_4");

        let w = warning("column `金額`: 3 values are not decimal (first at line 12)");
        assert_eq!(w.code, "type_errors");
        assert_eq!(w.params["count"], "3");
        assert_eq!(w.params["type"], "decimal");
        assert_eq!(w.params["line"], "12");

        let w = warning("something new");
        assert_eq!(w.code, "other");
        assert_eq!(w.text, "something new");
    }

    /// The warnings `inspect` writes, produced from real files.
    #[test]
    fn warnings_from_inspect() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("dup.csv");
        std::fs::write(&p, "金額,金額,,x\n1,2,3,a\n").unwrap();
        let opts = hoppin_csv::CsvOptions::default();
        let report = hoppin_csv::inspect(&p, opts.clone()).unwrap();
        let codes: Vec<_> = issues(&report).iter().map(|i| i.code).collect();
        assert!(codes.contains(&"duplicate_column_name"), "{report:?}");
        assert!(codes.contains(&"empty_column_name"), "{report:?}");

        let report = hoppin_csv::inspect_with_types(
            &p,
            opts,
            &[("x".into(), hoppin_csv::ColumnType::Integer)],
        )
        .unwrap();
        let all = issues(&report);
        let t = all
            .iter()
            .find(|i| i.code == "type_errors")
            .expect("type_errors");
        assert_eq!(t.params["column"], "x");
        assert_eq!(t.params["type"], "integer");
        assert!(all.iter().all(|i| i.code != "other"), "{all:?}");
    }

    /// A damaged CP932 file: uncertain guess, a short row, invalid bytes.
    #[test]
    fn damaged_file() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/cjk/encoded/broken.cp932.csv");
        let report = hoppin_csv::inspect(&p, hoppin_csv::CsvOptions::default()).unwrap();
        let all = issues(&report);
        let codes: Vec<_> = all.iter().map(|i| i.code).collect();
        assert!(codes.contains(&"encoding_uncertain"), "{all:?}");
        assert!(codes.contains(&"field_count"), "{all:?}");
        assert!(codes.contains(&"invalid_bytes"), "{all:?}");
        assert!(!codes.contains(&"other"), "{all:?}");
    }
}
