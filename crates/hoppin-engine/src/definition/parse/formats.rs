//! Reading fixed-width, DBF, Avro and Access steps.

use super::*;
use crate::formats::{
    FormatInput, FormatOutput, InputFormat, OutputFormat, access, dbf, dbf_write, fixed, geo, ltsv,
    ods, regex, sas, shapefile, spss, stata,
};

const FIELD_KEYS: &[&str] = &["name", "width", "align", "pad", "trim"];
/// Fields of an input can also be host numbers.
const INPUT_FIELD_KEYS: &[&str] = &[
    "name", "width", "align", "pad", "trim", "type", "scale", "signed",
];
const FIELD_TYPES: &[&str] = &["text", "dbcs", "zoned", "packed", "binary"];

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

/// The `type`, `scale` and `signed` of an input field.
fn field_kind(t: &toml::Table, width: usize) -> Result<fixed::Kind, String> {
    let ty = match t.get("type") {
        None => "text",
        Some(Value::String(s)) => s,
        Some(_) => return Err("`type` must be a string".into()),
    };
    let numeric = matches!(ty, "zoned" | "packed" | "binary");
    let scale = match t.get("scale") {
        None => 0,
        Some(Value::Integer(n)) if numeric && (0..=38).contains(n) => *n as usize,
        Some(_) if numeric => return Err("`scale` is the decimal places, 0 to 38".into()),
        Some(_) => return Err("`scale` is for zoned, packed and binary fields".into()),
    };
    let signed = match t.get("signed") {
        None => true,
        Some(Value::Boolean(b)) if ty == "binary" => *b,
        Some(_) => return Err("`signed` is true or false, for binary fields".into()),
    };
    if numeric && ["align", "pad", "trim"].iter().any(|k| t.contains_key(*k)) {
        return Err("`align`, `pad` and `trim` are for text fields".into());
    }
    Ok(match ty {
        "text" => fixed::Kind::Text,
        "dbcs" => fixed::Kind::Dbcs,
        "zoned" => fixed::Kind::Zoned { scale },
        "packed" => fixed::Kind::Packed { scale },
        "binary" if width <= 16 => fixed::Kind::Binary { scale, signed },
        "binary" => return Err("a binary field is at most 16 bytes".into()),
        other => {
            return Err(format!(
                "`type` is one of {}, not \"{other}\"",
                FIELD_TYPES.join(", ")
            ));
        }
    })
}

fn layout(f: &Fields, keys: &[&str]) -> Result<Vec<fixed::FixedField>, String> {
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
            if !keys.contains(&k.as_str()) {
                return Err(format!("{what}: {}", unknown_key(k, keys, "a field")));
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
        let kind = field_kind(t, width).map_err(|e| format!("{what}: {e}"))?;
        fields.push(fixed::FixedField {
            name,
            width,
            align,
            pad,
            trim,
            kind,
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

/// Checks an encoding now unless it holds a variable.
fn check_encoding(
    f: &Fields,
    name: Option<&str>,
    check: fn(Option<&str>) -> Result<hoppin_encoding::TextEncoding, String>,
) -> Result<(), String> {
    if !name.is_some_and(|e| e.contains("${")) {
        check(name).map_err(|e| format!("{}: {e}", f.what))?;
    }
    Ok(())
}

fn fixed_input(f: &Fields) -> Result<fixed::ReadOptions, String> {
    let what = &f.what;
    let copybook = f.opt("copybook")?;
    if copybook.is_some() && f.get("fields").is_some() {
        return Err(format!("{what}: give `fields` or `copybook`, not both"));
    }
    let record = f.opt("record")?;
    if record.is_some() && copybook.is_none() {
        return Err(format!("{what}: `record` goes with `copybook`"));
    }
    let fields = match copybook {
        Some(_) => Vec::new(),
        None => layout(f, INPUT_FIELD_KEYS)?,
    };
    let name = f.opt("encoding")?;
    let ebcdic = name.as_deref().and_then(crate::formats::ebcdic::page);
    let encoding = match ebcdic {
        Some(_) => name,
        None => encoding(f)?,
    };
    let japanese = ebcdic.is_some_and(|p| p.is_japanese());
    let unknown = encoding.as_deref().is_some_and(|e| e.contains("${"));
    if !japanese && !unknown && fields.iter().any(|x| x.kind == fixed::Kind::Dbcs) {
        return Err(format!(
            "{what}: `type = \"dbcs\"` needs `encoding = \"ibm930\"` or \"ibm939\""
        ));
    }
    let needs_fixed = fixed::needs_fixed_records(&fields, encoding.as_deref());
    let lines = match f.opt("records")?.as_deref() {
        // EBCDIC data sets have no line breaks.
        None if ebcdic.is_some() => false,
        None | Some("lines") if needs_fixed => {
            return Err(format!("{what}: {}", fixed::NEEDS_FIXED));
        }
        None | Some("lines") => true,
        Some("fixed") => false,
        Some(other) => {
            return Err(format!(
                "{what}: `records` is \"lines\" or \"fixed\", not \"{other}\""
            ));
        }
    };
    Ok(fixed::ReadOptions {
        fields,
        copybook,
        record,
        encoding,
        lines,
        starts_with: f.opt("starts-with")?.filter(|s| !s.is_empty()),
        skip_header: count(f, "skip-header")?,
        skip_footer: count(f, "skip-footer")?,
        allow_short: flag(f, "allow-short", false)?,
    })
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
        "fixed-width-input" => input(InputFormat::FixedWidth(fixed_input(f)?)),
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
                fields: layout(f, FIELD_KEYS)?,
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
        "spss-input" => input(InputFormat::Spss(spss::ReadOptions {
            columns: columns(f)?,
            encoding: f.opt("encoding")?,
        })),
        "stata-input" => input(InputFormat::Stata(stata::ReadOptions {
            columns: columns(f)?,
            encoding: f.opt("encoding")?,
        })),
        "geojson-input" => input(InputFormat::GeoJson(geo::GeoJsonOptions {
            columns: columns(f)?,
        })),
        "geopackage-input" => input(InputFormat::GeoPackage(geo::GeoPackageOptions {
            table: f.opt("table")?,
            columns: columns(f)?,
        })),
        "ltsv-input" => {
            let encoding = f.opt("encoding")?;
            check_encoding(f, encoding.as_deref(), ltsv::encoding)?;
            input(InputFormat::Ltsv(ltsv::ReadOptions {
                columns: columns(f)?,
                encoding,
            }))
        }
        "ltsv-output" => {
            let encoding = f.opt("encoding")?;
            check_encoding(f, encoding.as_deref(), ltsv::encoding)?;
            output(OutputFormat::Ltsv(ltsv::WriteOptions { encoding }))
        }
        "dbf-output" => {
            let encoding = f.opt("encoding")?;
            check_encoding(f, encoding.as_deref(), dbf_write::encoding)?;
            output(OutputFormat::Dbf(dbf_write::WriteOptions { encoding }))
        }
        "ods-output" => {
            let sheet = f.opt("sheet")?;
            if !sheet.as_deref().is_some_and(|s| s.contains("${")) {
                ods::sheet_name(sheet.as_deref()).map_err(|e| format!("{what}: {e}"))?;
            }
            output(OutputFormat::Ods(ods::WriteOptions { sheet }))
        }
        "shapefile-input" => input(InputFormat::Shapefile(shapefile::ReadOptions {
            columns: columns(f)?,
            encoding: f.opt("encoding")?,
        })),
        "sas-input" => input(InputFormat::Sas(sas::ReadOptions {
            columns: columns(f)?,
            encoding: f.opt("encoding")?,
        })),
        _ => unreachable!("only the format steps"),
    }
}
