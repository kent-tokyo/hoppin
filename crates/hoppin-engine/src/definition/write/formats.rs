//! Writing fixed-width, DBF, Avro and Access steps.

use super::*;
use crate::formats::regex::Unmatched;
use crate::formats::{
    FormatInput, FormatOutput, InputFormat, OutputFormat, fixed, geo, ltsv, shapefile, spss, stata,
};

fn layout(o: &mut String, fields: &[fixed::FixedField]) {
    o.push_str("fields = [\n");
    for f in fields {
        let mut items = Vec::new();
        if let Some(name) = &f.name {
            items.push(format!("name = {}", q(name)));
        }
        items.push(format!("width = {}", f.width));
        let (kind, scale) = match f.kind {
            fixed::Kind::Text => (None, 0),
            fixed::Kind::Dbcs => (Some("dbcs"), 0),
            fixed::Kind::Zoned { scale } => (Some("zoned"), scale),
            fixed::Kind::Packed { scale } => (Some("packed"), scale),
            fixed::Kind::Binary { scale, .. } => (Some("binary"), scale),
            // Only copybooks make these, and they are written as the copybook.
            fixed::Kind::Separate { scale, .. } => (Some("zoned"), scale),
        };
        if let Some(kind) = kind {
            items.push(format!("type = \"{kind}\""));
        }
        if scale > 0 {
            items.push(format!("scale = {scale}"));
        }
        if let fixed::Kind::Binary { signed: false, .. } = f.kind {
            items.push("signed = false".into());
        }
        if f.align == fixed::Align::Right {
            items.push("align = \"right\"".into());
        }
        if f.pad != b' ' {
            items.push(format!("pad = {}", q(&(f.pad as char).to_string())));
        }
        if !f.trim {
            items.push("trim = false".into());
        }
        let _ = writeln!(o, "  {{ {} }},", items.join(", "));
    }
    o.push_str("]\n");
}

pub(super) fn input(o: &mut String, i: &FormatInput) {
    let _ = writeln!(o, "file = {}", q(&i.file));
    match &i.format {
        InputFormat::FixedWidth(r) => {
            opt(o, "encoding", &r.encoding);
            if !r.lines {
                o.push_str("records = \"fixed\"\n");
            }
            opt(o, "starts-with", &r.starts_with);
            if r.skip_header > 0 {
                let _ = writeln!(o, "skip-header = {}", r.skip_header);
            }
            if r.skip_footer > 0 {
                let _ = writeln!(o, "skip-footer = {}", r.skip_footer);
            }
            if r.allow_short {
                o.push_str("allow-short = true\n");
            }
            match &r.copybook {
                Some(_) => {
                    opt(o, "copybook", &r.copybook);
                    opt(o, "record", &r.record);
                }
                None => layout(o, &r.fields),
            }
        }
        InputFormat::GeoJson(geo::GeoJsonOptions { columns }) => {
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        InputFormat::GeoPackage(geo::GeoPackageOptions { table, columns }) => {
            opt(o, "table", table);
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        InputFormat::Ltsv(ltsv::ReadOptions { columns, encoding }) => {
            opt(o, "encoding", encoding);
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        InputFormat::Dbf(r) => {
            opt(o, "encoding", &r.encoding);
            if !r.columns.is_empty() {
                arr(o, &r.columns);
            }
            if r.include_deleted {
                o.push_str("include-deleted = true\n");
            }
        }
        InputFormat::Avro { columns } => {
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        InputFormat::Access(r) => {
            let _ = writeln!(o, "table = {}", q(&r.table));
            if !r.columns.is_empty() {
                arr(o, &r.columns);
            }
            opt(o, "password", &r.password);
        }
        InputFormat::Arrow { columns } => {
            if !columns.is_empty() {
                arr(o, columns);
            }
        }
        InputFormat::Regex(r) => {
            let _ = writeln!(o, "pattern = {}", q(&r.pattern));
            opt(o, "encoding", &r.encoding);
            if r.skip_header > 0 {
                let _ = writeln!(o, "skip-header = {}", r.skip_header);
            }
            match r.unmatched {
                Unmatched::Error => {}
                Unmatched::Reject => o.push_str("unmatched = \"reject\"\n"),
                Unmatched::Skip => o.push_str("unmatched = \"skip\"\n"),
            }
        }
        InputFormat::Spss(spss::ReadOptions { columns, encoding })
        | InputFormat::Stata(stata::ReadOptions { columns, encoding })
        | InputFormat::Shapefile(shapefile::ReadOptions { columns, encoding }) => {
            if !columns.is_empty() {
                arr(o, columns);
            }
            opt(o, "encoding", encoding);
        }
        InputFormat::Sas(r) => {
            if !r.columns.is_empty() {
                arr(o, &r.columns);
            }
            opt(o, "encoding", &r.encoding);
        }
    }
    hdrs(o, &i.headers);
}

pub(super) fn output(o: &mut String, out: &FormatOutput) {
    let _ = writeln!(o, "file = {}", q(&out.file));
    match &out.format {
        OutputFormat::Ltsv(w) => opt(o, "encoding", &w.encoding),
        OutputFormat::Dbf(w) => opt(o, "encoding", &w.encoding),
        OutputFormat::Ods(w) => opt(o, "sheet", &w.sheet),
        OutputFormat::FixedWidth(w) => {
            opt(o, "encoding", &w.encoding);
            match w.line_ending.as_str() {
                "\n" => o.push_str("line-ending = \"lf\"\n"),
                "" => o.push_str("line-ending = \"none\"\n"),
                _ => {}
            }
            layout(o, &w.fields);
        }
        OutputFormat::Avro { compression } | OutputFormat::Arrow { compression } => {
            opt(o, "compression", compression)
        }
    }
}
