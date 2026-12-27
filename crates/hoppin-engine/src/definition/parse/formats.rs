//! Reading fixed-width, DBF, Avro and Access steps.

use super::*;
use crate::formats::{
    FormatInput, FormatOutput, InputFormat, OutputFormat, access, dbf, fixed, regex, sas,
};

const FIELD_KEYS: &[&str] = &["name", "width", "align", "pad", "trim"];

fn flag(f: &Fields, k: &str, default: bool) -> Result<bool, String> {
    match f.get(k) {
        None => Ok(default),
        Some(Value::Boolean(b)) => Ok(*b),
        Some(_) => Err(format!("{}: `{k}` must be true or false", f.what)),
    }
}

fn count(f: &Fields, k: &str) -> Result<u64, String> {
    match f.get(k) {
        None => Ok(0),
        Some(Value::Integer(n)) if *n >= 0 => Ok(*n as u64),
        Some(_) => Err(format!("{}: `{k}` must be 0 or more", f.what)),
    }
}

fn columns(f: &Fields) -> Result<Vec<String>, String> {
    match f.get("columns") {
        None => Ok(Vec::new()),
        Some(v) => list(v, "columns").map_err(|e| format!("{}: {e}", f.what)),
    }
}

fn layout(f: &Fields) -> Result<Vec<fixed::FixedField>, String> {
    let what = &f.what;
    let example = "fields = [{ name = \"コード\", width = 4 }, { name = \"金額\", width = 10, align = \"right\", pad = \"0\" }]";
    let Some(Value::Array(items)) = f.get("fields") else {
        return Err(format!(
            "{what}: `fields` is missing or not a list, for example {example}"
        ));
    };
    let mut fields = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let what = format!("{what}: field {}", i + 1);
        let Value::Table(t) = item else {
            return Err(format!("{what} must be a table, for example {example}"));
        };
        for k in t.keys() {
            if !FIELD_KEYS.contains(&k.as_str()) {
                return Err(format!("{what}: {}", unknown_key(k, FIELD_KEYS, "a field")));
            }
        }
        let s = |k: &str| -> Result<Option<String>, String> {
            t.get(k)
                .map(|v| text(v, k))
                .transpose()
                .map_err(|e| format!("{what}: {e}"))
        };
        let width = match t.get("width") {
            Some(Value::Integer(n)) if (1..=1_000_000).contains(n) => *n as usize,
            _ => return Err(format!("{what}: `width` is a number of bytes, 1 or more")),
        };
        let align = match s("align")?.as_deref() {
            None | Some("left") => fixed::Align::Left,
            Some("right") => fixed::Align::Right,
            Some(other) => {
                return Err(format!(
                    "{what}: `align` is \"left\" or \"right\", not \"{other}\""
                ));
            }
        };
        let pad = match s("pad")? {
            None => b' ',
            Some(p) if p.len() == 1 && p.is_ascii() && !matches!(p.as_str(), "\r" | "\n") => {
                p.as_bytes()[0]
            }
            Some(p) => return Err(format!("{what}: `pad` is one ASCII character, not {p:?}")),
        };
        let trim = match t.get("trim") {
            None => true,
            Some(Value::Boolean(b)) => *b,
            Some(_) => return Err(format!("{what}: `trim` must be true or false")),
        };
        let name = s("name")?.filter(|n| !n.is_empty());
        if name.is_some() && fields.iter().any(|x: &fixed::FixedField| x.name == name) {
            return Err(format!("{what}: a second field with the same name"));
        }
        fields.push(fixed::FixedField {
            name,
            width,
            align,
            pad,
            trim,
        });
    }
    if !fields.iter().any(|x| x.name.is_some()) {
        return Err(format!(
            "{what}: `fields` needs at least one field with a `name`"
        ));
    }
    Ok(fields)
}

fn encoding(f: &Fields) -> Result<Option<String>, String> {
    let e = f.opt("encoding")?;
    if let Some(e) = &e
        && !e.contains("${")
    {
        e.parse::<hoppin_encoding::TextEncoding>()
            .map_err(|x| format!("{}: `encoding`: {x}", f.what))?;
    }
    Ok(e)
}

pub(super) fn step(f: &Fields) -> Result<StepKind, String> {
    let what = &f.what;
    let input = |format: InputFormat| -> Result<StepKind, String> {
        Ok(StepKind::FormatInput(Box::new(FormatInput {
            file: f.file()?,
            headers: f.file_headers()?,
            format,
        })))
    };
    let output = |format: OutputFormat| -> Result<StepKind, String> {
        Ok(StepKind::FormatOutput(Box::new(FormatOutput {
            file: f.file()?,
            format,
        })))
    };
    match f.ty.as_str() {
        "fixed-width-input" => {
            let lines = match f.opt("records")?.as_deref() {
                None | Some("lines") => true,
                Some("fixed") => false,
                Some(other) => {
                    return Err(format!(
                        "{what}: `records` is \"lines\" or \"fixed\", not \"{other}\""
                    ));
                }
            };
            input(InputFormat::FixedWidth(fixed::ReadOptions {
                fields: layout(f)?,
                encoding: encoding(f)?,
                lines,
                starts_with: f.opt("starts-with")?.filter(|s| !s.is_empty()),
                skip_header: count(f, "skip-header")?,
                skip_footer: count(f, "skip-footer")?,
                allow_short: flag(f, "allow-short", false)?,
            }))
        }
        "fixed-width-output" => {
            let line_ending = match f.opt("line-ending")?.as_deref() {
                None | Some("crlf") => "\r\n",
                Some("lf") => "\n",
                Some("none") => "",
                Some(other) => {
                    return Err(format!(
                        "{what}: `line-ending` is \"crlf\", \"lf\" or \"none\", not \"{other}\""
                    ));
                }
            };
            output(OutputFormat::FixedWidth(fixed::WriteOptions {
                fields: layout(f)?,
                encoding: encoding(f)?,
                line_ending: line_ending.into(),
            }))
        }
        "dbf-input" => input(InputFormat::Dbf(dbf::ReadOptions {
            encoding: encoding(f)?,
            columns: columns(f)?,
            include_deleted: flag(f, "include-deleted", false)?,
        })),
        "avro-input" => input(InputFormat::Avro {
            columns: columns(f)?,
        }),
        "avro-output" => {
            let compression = f.opt("compression")?;
            if !compression.as_deref().is_some_and(|c| c.contains("${")) {
                crate::formats::avro::codec(compression.as_deref())
                    .map_err(|e| format!("{what}: {e}"))?;
            }
            output(OutputFormat::Avro { compression })
        }
        "access-input" => {
            let Some(table) = f.opt("table")? else {
                return Err(format!("{what}: `table` is missing: the table to read"));
            };
            input(InputFormat::Access(access::ReadOptions {
                table,
                columns: columns(f)?,
                password: f.opt("password")?,
            }))
        }
        "arrow-input" => input(InputFormat::Arrow {
            columns: columns(f)?,
        }),
        "arrow-output" => {
            let compression = f.opt("compression")?;
            if !compression.as_deref().is_some_and(|c| c.contains("${")) {
                crate::formats::arrow::codec(compression.as_deref())
                    .map_err(|e| format!("{what}: {e}"))?;
            }
            output(OutputFormat::Arrow { compression })
        }
        "regex-input" => {
            let Some(pattern) = f.opt("pattern")? else {
                return Err(format!(
                    "{what}: `pattern` is missing: a regular expression with one named group per column, for example '(?<ip>\\S+) (?<status>\\d+)'"
                ));
            };
            if !pattern.contains("${") {
                regex::compile(&pattern).map_err(|e| format!("{what}: {e}"))?;
            }
            let unmatched = match f.opt("unmatched")?.as_deref() {
                None | Some("error") => regex::Unmatched::Error,
                Some("reject") => regex::Unmatched::Reject,
                Some("skip") => regex::Unmatched::Skip,
                Some(other) => {
                    return Err(format!(
                        "{what}: `unmatched` is \"error\", \"reject\" or \"skip\", not \"{other}\""
                    ));
                }
            };
            input(InputFormat::Regex(regex::ReadOptions {
                pattern,
                encoding: encoding(f)?,
                skip_header: count(f, "skip-header")?,
                unmatched,
            }))
        }
        "sas-input" => input(InputFormat::Sas(sas::ReadOptions {
            columns: columns(f)?,
            encoding: f.opt("encoding")?,
        })),
        _ => unreachable!("only the format steps"),
    }
}
