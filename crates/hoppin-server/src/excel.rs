//! `POST /api/excel`: how Hoppin reads a spreadsheet, for the web UI.
//!
//! The answer has three parts: what `hoppin inspect` reports for the
//! chosen sheet (with the sheet, header and cell range options applied),
//! the first rows as Hoppin reads them, and the top-left corner of the raw
//! sheet, with row numbers and column letters, so the user can pick a
//! header row or a cell range by looking at the sheet itself.

use std::collections::BTreeMap;
use std::path::Path;

use hoppin_encoding::LangHint;
use hoppin_excel::range::column_name;
use hoppin_excel::{
    Cell, CellRange, ExcelError, ExcelInspection, ExcelOptions, ExcelReader, HeaderRow, SheetRef,
};
use serde::{Deserialize, Serialize};

use crate::PREVIEW_ROWS;
use crate::messages::Issue;

/// Rows of the raw sheet shown in the grid.
pub const GRID_ROWS: usize = 100;
/// Columns of the raw sheet shown in the grid.
pub const GRID_COLS: usize = 40;

/// Query of `POST /api/excel`. Empty or `auto` values mean "default".
#[derive(Debug, Default, Deserialize)]
pub struct ExcelQuery {
    pub name: Option<String>,
    /// Sheet name or 1-based position; the first sheet when left out.
    pub sheet: Option<String>,
    /// `auto`, `none` or a 1-based row.
    pub header: Option<String>,
    /// Rows making up the header (1 to 20).
    pub header_rows: Option<String>,
    /// A1 range such as `B3:F200`.
    pub range: Option<String>,
    pub lang: Option<String>,
}

/// Answer of `POST /api/excel`.
#[derive(Debug, Serialize)]
pub struct ExcelPreview {
    #[serde(flatten)]
    pub inspection: ExcelInspection,
    /// The range as read, normalized (`b3:f200` → `B3:F200`).
    pub range: Option<String>,
    pub header_rows: u32,
    pub headers: Vec<String>,
    /// First data rows; `line` is the row in the sheet.
    pub sample: Vec<crate::SampleRow>,
    pub grid: Grid,
    pub issues: Vec<Issue>,
}

/// The top-left corner of the sheet as it is, without header detection.
#[derive(Debug, Serialize)]
pub struct Grid {
    /// Column letters, from `A`.
    pub columns: Vec<String>,
    pub rows: Vec<GridRow>,
    /// Rows or columns beyond the ones shown exist.
    pub more_rows: bool,
    pub more_columns: bool,
}

#[derive(Debug, Serialize)]
pub struct GridRow {
    /// 1-based row in the sheet. Fully empty rows are left out.
    pub row: u32,
    pub cells: Vec<String>,
    /// One letter per cell: `n` number, `d` date or time, `b` boolean,
    /// `e` error, `t` text, `-` empty.
    pub kinds: String,
}

/// A request that can't be read, with a code the UI can translate.
#[derive(Debug)]
pub struct ExcelFailure {
    pub code: &'static str,
    pub params: BTreeMap<&'static str, String>,
    pub message: String,
}

impl ExcelFailure {
    fn new(code: &'static str, message: impl Into<String>) -> ExcelFailure {
        ExcelFailure {
            code,
            params: BTreeMap::new(),
            message: message.into(),
        }
    }

    fn with(mut self, key: &'static str, value: impl Into<String>) -> ExcelFailure {
        self.params.insert(key, value.into());
        self
    }
}

impl From<ExcelError> for ExcelFailure {
    fn from(e: ExcelError) -> Self {
        let message = e.to_string();
        match e {
            ExcelError::Encrypted | ExcelError::WrongPassword => {
                ExcelFailure::new("excel_encrypted", message)
            }
            ExcelError::SheetNotFound { wanted, available } => {
                ExcelFailure::new("excel_sheet_not_found", message)
                    .with("sheet", wanted)
                    .with("sheets", available.join(", "))
            }
            ExcelError::TooLarge { .. } => ExcelFailure::new("excel_too_large", message),
            _ => ExcelFailure::new("other", message),
        }
    }
}

fn given(v: &Option<String>) -> Option<&str> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "auto")
}

/// Builds reader options from the query.
pub fn options_from_query(q: &ExcelQuery) -> Result<ExcelOptions, ExcelFailure> {
    let mut o = ExcelOptions::default();
    if let Some(s) = given(&q.sheet) {
        o.sheet = Some(SheetRef::Name(s.to_string()));
    }
    if let Some(h) = given(&q.header) {
        o.header = h
            .parse::<HeaderRow>()
            .map_err(|e| ExcelFailure::new("excel_bad_header", e).with("value", h))?;
    }
    if let Some(n) = given(&q.header_rows) {
        o.header_rows = match n.parse::<u32>() {
            Ok(n @ 1..=20) => n,
            _ => {
                return Err(ExcelFailure::new(
                    "excel_bad_header_rows",
                    format!("header rows must be a number from 1 to 20, not {n}"),
                )
                .with("value", n));
            }
        };
    }
    if let Some(r) = given(&q.range) {
        o.range = Some(
            r.parse::<CellRange>()
                .map_err(|e| ExcelFailure::new("excel_bad_range", e).with("value", r))?,
        );
    }
    if let Some(l) = given(&q.lang)
        && l != "en"
    {
        o.lang = l.parse::<LangHint>().ok();
    }
    Ok(o)
}

fn kind(c: &Cell) -> char {
    match c {
        Cell::Null => '-',
        Cell::Text(s) if s.trim().is_empty() => '-',
        Cell::Text(_) => 't',
        Cell::Bool(_) => 'b',
        Cell::Int(_) | Cell::Float(_) => 'n',
        Cell::Date(_) | Cell::Timestamp(_) => 'd',
        Cell::Error(_) => 'e',
    }
}

/// Error cells show their value (`#N/A`) in the grid; they read as empty.
fn grid_text(c: &Cell) -> String {
    match c {
        Cell::Error(e) => e.clone(),
        c => c.to_text(),
    }
}

/// The raw top-left corner of the selected sheet.
fn read_grid(path: &Path, options: &ExcelOptions, sheet: &str) -> Result<Grid, ExcelError> {
    let raw = ExcelOptions {
        sheet: Some(SheetRef::Name(sheet.to_string())),
        header: HeaderRow::None,
        header_rows: 1,
        range: None,
        data_start: None,
        ..options.clone()
    };
    let mut reader = ExcelReader::open(path, raw)?;
    let mut rows = Vec::new();
    let (mut width, mut more_columns, mut more_rows) = (0, false, false);
    while let Some(r) = reader.next_row()? {
        if rows.len() == GRID_ROWS {
            more_rows = true;
            break;
        }
        let mut cells = r.cells;
        if cells.len() > GRID_COLS {
            cells.truncate(GRID_COLS);
            more_columns = true;
        }
        width = width.max(cells.len());
        rows.push(GridRow {
            row: r.row,
            kinds: cells.iter().map(kind).collect(),
            cells: cells.iter().map(grid_text).collect(),
        });
    }
    Ok(Grid {
        columns: (0..width as u32).map(column_name).collect(),
        rows,
        more_rows,
        more_columns,
    })
}

/// Reads the sheet chosen by `options` and the raw grid of the same sheet.
/// `display_name` replaces the temporary path in the answer.
pub fn preview_excel(
    path: &Path,
    options: ExcelOptions,
    display_name: &str,
) -> Result<ExcelPreview, ExcelFailure> {
    let mut inspection = hoppin_excel::inspect(path, options.clone())?;
    inspection.file = display_name.to_string();
    let mut reader = ExcelReader::open(path, options.clone())?;
    let headers = reader.headers().to_vec();
    let mut sample = Vec::new();
    while sample.len() < PREVIEW_ROWS {
        let Some(r) = reader.next_row()? else { break };
        let mut fields: Vec<String> = r.cells.iter().map(Cell::to_text).collect();
        fields.resize(headers.len().max(fields.len()), String::new());
        sample.push(crate::SampleRow {
            line: u64::from(r.row),
            fields,
        });
    }
    let grid = read_grid(path, &options, &inspection.sheet)?;
    Ok(ExcelPreview {
        issues: issues(&inspection),
        range: options.range.map(|r| r.to_string()),
        header_rows: options.header_rows.max(1),
        headers,
        sample,
        grid,
        inspection,
    })
}

/// The format as the API names it (`xlsx`, `html`, `spreadsheet-ml2003`).
fn format_code(f: hoppin_excel::FileFormat) -> String {
    serde_json::to_value(f)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| f.name().to_string())
}

/// Things worth a look, as codes for the UI.
pub fn issues(i: &ExcelInspection) -> Vec<Issue> {
    let mut out = Vec::new();
    if let Some(ext) = &i.disguised_as {
        out.push(
            Issue::new(
                "excel_disguised",
                &format!(
                    "the file is named .{ext} but is a {} file; Hoppin reads it as what it is",
                    i.format.name()
                ),
            )
            .with("ext", ext.clone())
            .with("format", format_code(i.format)),
        );
    }
    if i.header_row.is_none() && i.rows > 0 {
        out.push(Issue::new(
            "excel_no_header",
            "no header row was found; columns are named column_1, column_2, ...",
        ));
    }
    if i.error_cells > 0 {
        out.push(
            Issue::new(
                "excel_error_cells",
                &format!(
                    "{} cells hold an Excel error (#N/A, #DIV/0!, ...) and read as empty",
                    i.error_cells
                ),
            )
            .with("count", i.error_cells.to_string()),
        );
    }
    if i.wide_rows > 0 {
        out.push(
            Issue::new(
                "excel_wide_rows",
                &format!(
                    "{} rows have values to the right of the last header column",
                    i.wide_rows
                ),
            )
            .with("count", i.wide_rows.to_string()),
        );
    }
    if let Some(l) = &i.layout {
        if l.formulas_without_value > 0 {
            out.push(
                Issue::new(
                    "excel_formulas_without_value",
                    &format!(
                        "{} formula cells were saved without a value and read as empty",
                        l.formulas_without_value
                    ),
                )
                .with("count", l.formulas_without_value.to_string()),
            );
        }
        if l.merged_ranges > 0 {
            out.push(
                Issue::new(
                    "excel_merged",
                    &format!(
                        "{} merged ranges; only their top-left cell has the value",
                        l.merged_ranges
                    ),
                )
                .with("count", l.merged_ranges.to_string()),
            );
        }
        if l.hidden_rows > 0 || l.hidden_columns > 0 {
            out.push(
                Issue::new(
                    "excel_hidden",
                    &format!(
                        "{} hidden rows and {} hidden columns are read",
                        l.hidden_rows, l.hidden_columns
                    ),
                )
                .with("rows", l.hidden_rows.to_string())
                .with("columns", l.hidden_columns.to_string()),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/excel")
            .join(name)
    }

    #[test]
    fn query_options() {
        let q = ExcelQuery {
            sheet: Some("11月".into()),
            header: Some("4".into()),
            header_rows: Some("2".into()),
            range: Some("b4:e".into()),
            lang: Some("ja".into()),
            ..Default::default()
        };
        let o = options_from_query(&q).unwrap();
        assert_eq!(o.sheet, Some(SheetRef::Name("11月".into())));
        assert_eq!(o.header, HeaderRow::Row(4));
        assert_eq!(o.header_rows, 2);
        assert_eq!(o.range.unwrap().to_string(), "B4:E");
        assert_eq!(o.lang, Some(LangHint::Ja));

        let auto = ExcelQuery {
            header: Some("auto".into()),
            range: Some(" ".into()),
            ..Default::default()
        };
        let o = options_from_query(&auto).unwrap();
        assert_eq!(o.header, HeaderRow::Auto);
        assert_eq!(o.range, None);

        let bad = ExcelQuery {
            range: Some("F3:B1".into()),
            ..Default::default()
        };
        assert_eq!(
            options_from_query(&bad).unwrap_err().code,
            "excel_bad_range"
        );
        let bad = ExcelQuery {
            header: Some("x".into()),
            ..Default::default()
        };
        assert_eq!(
            options_from_query(&bad).unwrap_err().code,
            "excel_bad_header"
        );
    }

    #[test]
    fn preview_report_layout() {
        let p = preview_excel(
            &fixture("report_layout.xlsx"),
            ExcelOptions::default(),
            "report_layout.xlsx",
        )
        .unwrap();
        assert_eq!(p.inspection.header_row, Some(4));
        assert_eq!(p.headers[0], "伝票番号");
        assert_eq!(p.sample[0].line, 5);
        assert_eq!(p.sample[0].fields[0], "0001");
        // The grid starts at the title row, above the header.
        assert!(p.grid.rows[0].row < 4);
        assert_eq!(p.grid.columns[0], "A");
        let header = p.grid.rows.iter().find(|r| r.row == 4).unwrap();
        assert_eq!(header.cells[0], "伝票番号");
        assert!(header.kinds.starts_with('t'));
        let first = p.grid.rows.iter().find(|r| r.row == 5).unwrap();
        assert_eq!(&first.kinds[1..2], "d");

        let ranged = preview_excel(
            &fixture("report_layout.xlsx"),
            ExcelOptions {
                range: Some("B4:C".parse().unwrap()),
                ..ExcelOptions::default()
            },
            "report_layout.xlsx",
        )
        .unwrap();
        assert_eq!(ranged.headers, ["日付", "得意先名"]);
        assert_eq!(ranged.range.as_deref(), Some("B4:C"));
        // The grid still shows the whole sheet.
        assert_eq!(ranged.grid.columns.len(), p.grid.columns.len());
    }

    #[test]
    fn missing_sheet_has_a_code() {
        let e = preview_excel(
            &fixture("ja_basic.xlsx"),
            ExcelOptions {
                sheet: Some(SheetRef::Name("無い".into())),
                ..ExcelOptions::default()
            },
            "ja_basic.xlsx",
        )
        .unwrap_err();
        assert_eq!(e.code, "excel_sheet_not_found");
        assert_eq!(e.params["sheets"], "売上明細");
    }

    #[test]
    fn encrypted_workbook_has_a_code() {
        let e = preview_excel(
            &fixture("encrypted_agile.xlsx"),
            ExcelOptions::default(),
            "encrypted_agile.xlsx",
        )
        .unwrap_err();
        assert_eq!(e.code, "excel_encrypted");
    }

    #[test]
    fn disguised_file_issue() {
        let p = preview_excel(
            &fixture("fake_html.xls"),
            ExcelOptions::default(),
            "fake_html.xls",
        )
        .unwrap();
        let i = p
            .issues
            .iter()
            .find(|i| i.code == "excel_disguised")
            .unwrap();
        assert_eq!(i.params["format"], "html");
        assert_eq!(i.params["ext"], "xls");
    }
}
