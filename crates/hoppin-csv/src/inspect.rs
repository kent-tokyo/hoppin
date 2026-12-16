//! `hoppin inspect`: read a whole file once and report what Hoppin sees.

use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::time::Instant;

use hoppin_core::Period;
use hoppin_encoding::mojibake::{self, Mojibake};
use serde::Serialize;

use crate::infer::{ColumnInference, ColumnStats, ColumnType};
use crate::{CsvOptions, CsvReader, delimiter_name};

const KEEP_EXAMPLES: usize = 20;

/// One isolated row, for the report.
#[derive(Debug, Clone, Serialize)]
pub struct BadRowReport {
    pub line: u64,
    pub reason: String,
}

/// A value that looks like mojibake.
#[derive(Debug, Clone, Serialize)]
pub struct MojibakeReport {
    pub line: u64,
    pub column: String,
    pub kind: String,
}

/// Result of [`inspect`].
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub file: String,
    pub bytes: u64,
    pub encoding: String,
    pub encoding_reason: String,
    /// `high`, `medium` or `low`.
    pub encoding_confidence: String,
    /// Other encodings that would also read the file without errors.
    pub encoding_alternatives: Vec<String>,
    pub delimiter: String,
    pub header: bool,
    /// Rows with the expected number of fields (header excluded).
    pub rows: u64,
    pub invalid_rows: u64,
    pub invalid_examples: Vec<BadRowReport>,
    pub mojibake_rows: u64,
    pub mojibake_examples: Vec<MojibakeReport>,
    /// Month or year found in the file name (`売上_202611.csv` → `202611`).
    pub period: Option<String>,
    pub columns: Vec<ColumnStats>,
    /// Things to check: renamed duplicate / empty column names, values
    /// that do not fit a given type, uncertain encoding.
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
}

/// Reads the file at `path` and reports encoding, layout, row counts,
/// isolated rows, suspected mojibake and column types.
pub fn inspect(path: &Path, options: CsvOptions) -> io::Result<Inspection> {
    inspect_with_types(path, options, &[])
}

/// [`inspect`] with column types given instead of inferred (`--type`).
pub fn inspect_with_types(
    path: &Path,
    options: CsvOptions,
    types: &[(String, ColumnType)],
) -> io::Result<Inspection> {
    let started = Instant::now();
    let mut reader = CsvReader::open(path, options)?;
    let mut inference = ColumnInference::new(reader.headers());
    for (name, ty) in types {
        inference
            .set_type(name, *ty)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    }
    let (mut rows, mut invalid, mut moji_rows) = (0u64, 0u64, 0u64);
    let mut invalid_examples = Vec::new();
    let mut mojibake_examples = Vec::new();
    let options = reader.options().clone();
    let headers = reader.headers().to_vec();
    // Borrowed rows: no allocation per field.
    reader.for_each_borrowed(|row| {
        match &row.bad {
            None => {
                rows += 1;
                inference.add_at(row.line, row.fields, &options);
                let mut found: Option<(usize, Mojibake)> = None;
                for (i, f) in row.fields.iter().enumerate() {
                    if !f.is_ascii()
                        && let Some(kind) = mojibake::check(f)
                    {
                        found = Some((i, kind));
                        break;
                    }
                }
                if let Some((i, kind)) = found {
                    moji_rows += 1;
                    if mojibake_examples.len() < KEEP_EXAMPLES {
                        mojibake_examples.push(MojibakeReport {
                            line: row.line,
                            column: headers.get(i).cloned().unwrap_or_default(),
                            kind: kind.to_string(),
                        });
                    }
                }
            }
            Some(reason) => {
                invalid += 1;
                if invalid_examples.len() < KEEP_EXAMPLES {
                    invalid_examples.push(BadRowReport {
                        line: row.line,
                        reason: reason.to_string(),
                    });
                }
            }
        }
        Ok(())
    })?;
    let d = reader.detection();
    let file = path.to_string_lossy().into_owned();
    let mut warnings: Vec<String> = reader
        .renamed_headers()
        .iter()
        .map(|(from, to)| {
            if from.trim().is_empty() {
                format!("empty column name renamed to `{to}`")
            } else {
                format!("duplicate column name `{from}` renamed to `{to}`")
            }
        })
        .collect();
    if d.confidence() == hoppin_encoding::Confidence::Low {
        warnings.push(format!(
            "encoding guess `{}` is uncertain; pass --encoding (or --lang) to be sure",
            d.encoding
        ));
    }
    for c in inference.columns() {
        if c.type_errors > 0 {
            warnings.push(format!(
                "column `{}`: {} values are not {} (first at line {})",
                c.name,
                c.type_errors,
                c.ty,
                c.first_type_error_line.unwrap_or(0)
            ));
        }
    }
    Ok(Inspection {
        period: Period::from_file_name(&file).map(Period::key),
        file,
        bytes: reader.bytes_read(),
        encoding: d.encoding.to_string(),
        encoding_reason: d.reason.to_string(),
        encoding_confidence: d.confidence().to_string(),
        encoding_alternatives: d.alternatives.iter().map(ToString::to_string).collect(),
        delimiter: delimiter_name(reader.delimiter()),
        header: reader.has_header(),
        rows,
        invalid_rows: invalid,
        invalid_examples,
        mojibake_rows: moji_rows,
        mojibake_examples,
        columns: inference.columns().to_vec(),
        warnings,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// `1284512` → `1,284,512`.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

impl Inspection {
    /// Plain-text report.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let mut kv = |k: &str, v: String| {
            let _ = writeln!(s, "{k:<14} {v}");
        };
        kv(
            "File",
            format!("{} ({})", self.file, human_bytes(self.bytes)),
        );
        let mut enc = format!(
            "{} (confidence {}: {})",
            self.encoding, self.encoding_confidence, self.encoding_reason
        );
        if !self.encoding_alternatives.is_empty() {
            let _ = write!(
                enc,
                "; also readable as {}, pass --encoding if unsure",
                self.encoding_alternatives.join(", ")
            );
        }
        kv("Encoding", enc);
        kv("Delimiter", self.delimiter.clone());
        kv("Header", if self.header { "yes" } else { "no" }.into());
        kv("Rows", thousands(self.rows));
        kv("Columns", self.columns.len().to_string());
        kv("Invalid rows", thousands(self.invalid_rows));
        kv("Mojibake rows", thousands(self.mojibake_rows));
        kv(
            "Period",
            self.period
                .clone()
                .unwrap_or_else(|| "(not in file name)".into()),
        );
        kv("Time", format!("{} ms", self.elapsed_ms));

        s.push_str("\nColumns:\n");
        let width = self
            .columns
            .iter()
            .map(|c| display_width(&c.name))
            .max()
            .unwrap_or(0)
            .max(4);
        let _ = writeln!(
            s,
            "  {}  {:<14}  {:>10}  {:>9}  notes",
            pad("name", width),
            "type",
            "nulls",
            "max chars"
        );
        for c in &self.columns {
            let ty = match c.ty {
                ColumnType::Decimal => format!("decimal({},{})", c.max_precision, c.max_scale),
                t => t.to_string(),
            };
            let mut notes = Vec::new();
            if c.overridden {
                notes.push("type given".to_string());
            }
            if c.formatted_numbers > 0 {
                notes.push(format!(
                    "{} formatted numbers",
                    thousands(c.formatted_numbers)
                ));
            }
            if c.type_errors > 0 {
                notes.push(format!("{} not {}", thousands(c.type_errors), c.ty));
            }
            let line = format!(
                "  {}  {:<14}  {:>10}  {:>9}  {}",
                pad(&c.name, width),
                ty,
                thousands(c.nulls),
                c.max_chars,
                notes.join(", ")
            );
            s.push_str(line.trim_end());
            s.push('\n');
        }
        if !self.warnings.is_empty() {
            s.push_str("\nWarnings:\n");
            for w in &self.warnings {
                let _ = writeln!(s, "  {w}");
            }
        }
        if !self.invalid_examples.is_empty() {
            s.push_str("\nInvalid rows:\n");
            for b in &self.invalid_examples {
                let _ = writeln!(s, "  line {}: {}", b.line, b.reason);
            }
            if self.invalid_rows > self.invalid_examples.len() as u64 {
                let _ = writeln!(
                    s,
                    "  ... and {} more",
                    thousands(self.invalid_rows - self.invalid_examples.len() as u64)
                );
            }
        }
        if !self.mojibake_examples.is_empty() {
            s.push_str("\nSuspected mojibake:\n");
            for m in &self.mojibake_examples {
                let _ = writeln!(s, "  line {}, column {}: {}", m.line, m.column, m.kind);
            }
        }
        s
    }
}

/// Terminal width: CJK and full-width characters take two columns.
fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let u = c as u32;
            let wide = (0x1100..=0x115F).contains(&u)
                || (0x2E80..=0xA4CF).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0xF900..=0xFAFF).contains(&u)
                || (0xFE30..=0xFE4F).contains(&u)
                || (0xFF00..=0xFF60).contains(&u)
                || (0xFFE0..=0xFFE6).contains(&u)
                || (0x20000..=0x3FFFD).contains(&u);
            if wide { 2 } else { 1 }
        })
        .sum()
}

fn pad(s: &str, width: usize) -> String {
    let w = display_width(s);
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_284_512), "1,284,512");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
    }

    #[test]
    fn widths() {
        assert_eq!(display_width("金額"), 4);
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("매출"), 4);
        assert_eq!(pad("金額", 6), "金額  ");
    }
}
