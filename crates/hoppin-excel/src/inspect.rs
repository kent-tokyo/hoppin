//! `hoppin inspect` for spreadsheets: read a sheet once and report what
//! Hoppin sees.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use hoppin_core::Period;
use hoppin_csv::CsvOptions;
use hoppin_csv::infer::{ColumnInference, ColumnStats};
use hoppin_csv::inspect::thousands;
use serde::Serialize;

use crate::{Cell, ExcelError, ExcelOptions, ExcelReader, FileFormat};

/// Result of [`inspect`].
#[derive(Debug, Clone, Serialize)]
pub struct ExcelInspection {
    pub file: String,
    pub bytes: u64,
    /// Real format, from the content.
    pub format: FileFormat,
    /// The extension, when it claims a different format.
    pub disguised_as: Option<String>,
    pub sheets: Vec<String>,
    pub sheet: String,
    pub date1904: bool,
    /// 1-based header row, if any.
    pub header_row: Option<u32>,
    /// Data rows (non-empty rows below the header).
    pub rows: u64,
    pub first_row: Option<u32>,
    pub last_row: Option<u32>,
    /// Cells holding an Excel error (`#N/A`, `#DIV/0!`, ...), read as NULL.
    pub error_cells: u64,
    /// Rows with cells to the right of the last header column.
    pub wide_rows: u64,
    /// Month or year found in the file name (`売上_202611.xlsx` → `202611`).
    pub period: Option<String>,
    pub columns: Vec<ColumnStats>,
    /// Merged ranges, hidden rows and columns, and formula cells saved
    /// without a value; `None` when not known for this format.
    pub layout: Option<LayoutSummary>,
    pub elapsed_ms: u128,
}

/// Counts from the sheet layout (`.xlsx` and `.xls`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LayoutSummary {
    pub merged_ranges: u64,
    pub hidden_rows: u64,
    pub hidden_columns: u64,
    /// Formula cells with no saved value (the file was written by a tool
    /// that doesn't calculate); they read as empty. `.xlsx` only.
    pub formulas_without_value: u64,
}

/// Reads the selected sheet of the file at `path` and reports its format,
/// header, row count and column types.
pub fn inspect(path: &Path, options: ExcelOptions) -> Result<ExcelInspection, ExcelError> {
    let started = Instant::now();
    let bytes = std::fs::metadata(path)?.len();
    let codepage = options.xls_codepage;
    let mut reader = ExcelReader::open(path, options)?;
    let headers = reader.headers().to_vec();
    let mut inference = ColumnInference::new(&headers);
    let csv_options = CsvOptions {
        null_values: vec![String::new()],
        ..CsvOptions::default()
    };
    // The layout scan reads the sheet a second time; run it alongside.
    let scan_layout = !reader.was_encrypted();
    let (format, sheet) = (reader.info().format, reader.info().sheet.clone());
    let (counts, layout) = std::thread::scope(|scope| {
        let layout = scope.spawn(|| {
            if !scan_layout {
                return None;
            }
            crate::layout::scan(path, format, &sheet, codepage).map(|l| LayoutSummary {
                merged_ranges: l.merged.len() as u64,
                hidden_rows: l.hidden_rows.len() as u64,
                hidden_columns: l.hidden_cols.len() as u64,
                formulas_without_value: l.formulas_without_value,
            })
        });
        let counts = (|| -> Result<_, ExcelError> {
            let (mut rows, mut errors, mut wide) = (0u64, 0u64, 0u64);
            let (mut first, mut last) = (None, None);
            let mut fields = Vec::with_capacity(headers.len());
            for row in reader.by_ref() {
                let row = row?;
                rows += 1;
                first.get_or_insert(row.row);
                last = Some(row.row);
                if row.cells.len() > headers.len() {
                    wide += 1;
                }
                fields.clear();
                for c in &row.cells {
                    if matches!(c, Cell::Error(_)) {
                        errors += 1;
                    }
                    fields.push(c.to_text());
                }
                fields.resize(headers.len(), String::new());
                inference.add(&fields[..headers.len()], &csv_options);
            }
            Ok((rows, errors, wide, first, last))
        })();
        // A panic in the scan is a bug; let it surface.
        (counts, layout.join().expect("layout scan"))
    });
    let (rows, errors, wide, first, last) = counts?;
    let info = reader.info().clone();
    let file = path.to_string_lossy().into_owned();
    Ok(ExcelInspection {
        period: Period::from_file_name(&file).map(Period::key),
        file,
        bytes,
        format: info.format,
        disguised_as: info.disguised_as,
        sheets: info.sheets,
        sheet: info.sheet,
        date1904: info.date1904,
        header_row: info.header_row,
        rows,
        first_row: first,
        last_row: last,
        error_cells: errors,
        wide_rows: wide,
        columns: inference.columns().to_vec(),
        layout,
        elapsed_ms: started.elapsed().as_millis(),
    })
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
    format!("{s}{}", " ".repeat(width.saturating_sub(display_width(s))))
}

impl ExcelInspection {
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
        let mut format = self.format.name().to_string();
        if let Some(ext) = &self.disguised_as {
            let _ = write!(format, " (saved with a .{ext} extension)");
        }
        kv("Format", format);
        kv(
            "Sheet",
            format!(
                "{} ({} of {}: {})",
                self.sheet,
                self.sheets
                    .iter()
                    .position(|n| *n == self.sheet)
                    .map_or(0, |i| i + 1),
                self.sheets.len(),
                self.sheets.join(", ")
            ),
        );
        if self.date1904 {
            kv("Date system", "1904 (old Mac Excel)".into());
        }
        kv(
            "Header",
            match self.header_row {
                Some(r) => format!("row {r}"),
                None => "none".into(),
            },
        );
        kv(
            "Rows",
            match (self.first_row, self.last_row) {
                (Some(a), Some(b)) => format!("{} (rows {a}-{b})", thousands(self.rows)),
                _ => thousands(self.rows),
            },
        );
        kv("Columns", self.columns.len().to_string());
        if self.error_cells > 0 {
            kv("Error cells", thousands(self.error_cells));
        }
        if self.wide_rows > 0 {
            kv(
                "Wide rows",
                format!(
                    "{} (cells right of the last header column; check --header-row)",
                    thousands(self.wide_rows)
                ),
            );
        }
        if let Some(l) = &self.layout {
            let mut parts = Vec::new();
            if l.merged_ranges > 0 {
                parts.push(format!(
                    "{} merged ranges (--merged fill)",
                    thousands(l.merged_ranges)
                ));
            }
            if l.hidden_rows + l.hidden_columns > 0 {
                parts.push(format!(
                    "{} hidden rows, {} hidden columns (--skip-hidden)",
                    thousands(l.hidden_rows),
                    thousands(l.hidden_columns)
                ));
            }
            if !parts.is_empty() {
                kv("Layout", parts.join("; "));
            }
            if l.formulas_without_value > 0 {
                kv(
                    "Formulas",
                    format!(
                        "{} formula cells have no saved value and read as empty; \
                         open and save the file in Excel or LibreOffice to calculate them",
                        thousands(l.formulas_without_value)
                    ),
                );
            }
        }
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
            "  {}  {:<9}  {:>10}  {:>9}",
            pad("name", width),
            "type",
            "nulls",
            "max chars"
        );
        for c in &self.columns {
            let _ = writeln!(
                s,
                "  {}  {:<9}  {:>10}  {:>9}",
                pad(&c.name, width),
                c.ty.to_string(),
                thousands(c.nulls),
                c.max_chars
            );
        }
        s
    }
}
