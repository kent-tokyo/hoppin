//! Cell-by-cell comparison of two workbooks, for `verify-migration`.
//! Values are compared as saved: formulas by their stored result, not styles.

use std::path::Path;

use hoppin_excel::{Cell, ExcelOptions, ExcelReader, HeaderRow, SheetRef};
use serde_json::{Value, json};

/// Differences listed in a report; all of them are counted.
const LISTED: usize = 20;

#[derive(Default)]
struct Found {
    count: u64,
    listed: Vec<Value>,
}

impl Found {
    fn add(&mut self, sheet: &str, row: u32, column: usize, what: &str) {
        self.count += 1;
        if self.listed.len() < LISTED {
            self.listed
                .push(json!({"sheet": sheet, "row": row, "column": column, "difference": what}));
        }
    }
}

/// Compares `sheets` (all of them when empty). Returns whether they differ and
/// a report that names places, never values.
pub fn compare(before: &Path, after: &Path, sheets: &[String]) -> Result<(bool, Value), String> {
    let names = |path: &Path| -> Result<Vec<String>, String> {
        Ok(open(path, None)?.info().sheets.clone())
    };
    let (in_before, in_after) = (names(before)?, names(after)?);
    let chosen: Vec<String> = if sheets.is_empty() {
        let mut all = in_before.clone();
        all.extend(in_after.iter().filter(|s| !in_before.contains(s)).cloned());
        all
    } else {
        sheets.to_vec()
    };
    let mut missing = Vec::new();
    let mut found = Found::default();
    for sheet in &chosen {
        match (in_before.contains(sheet), in_after.contains(sheet)) {
            (true, true) => compare_sheet(before, after, sheet, &mut found)?,
            (false, false) => return Err(format!("neither workbook has a sheet `{sheet}`")),
            (b, _) => missing.push(json!({
                "sheet": sheet,
                "missing_in": if b { "after" } else { "before" },
            })),
        }
    }
    let different = found.count > 0 || !missing.is_empty();
    Ok((
        different,
        json!({
            "sheets": chosen,
            "missing_sheets": missing,
            "different_cells": found.count,
            "differences": found.listed,
        }),
    ))
}

fn open(path: &Path, sheet: Option<&str>) -> Result<ExcelReader, String> {
    let options = ExcelOptions {
        sheet: sheet.map(|s| SheetRef::Name(s.to_string())),
        header: HeaderRow::None,
        ..Default::default()
    };
    ExcelReader::open(path, options).map_err(|e| format!("{}: {e}", path.display()))
}

fn compare_sheet(
    before: &Path,
    after: &Path,
    sheet: &str,
    found: &mut Found,
) -> Result<(), String> {
    let mut left = open(before, Some(sheet))?;
    let mut right = open(after, Some(sheet))?;
    let next = |r: &mut ExcelReader| r.next_row().map_err(|e| format!("sheet `{sheet}`: {e}"));
    let (mut a, mut b) = (next(&mut left)?, next(&mut right)?);
    loop {
        // Rows are matched by their number in the sheet; blank rows are not read.
        let row = match (&a, &b) {
            (None, None) => return Ok(()),
            (Some(a), None) => a.row,
            (None, Some(b)) => b.row,
            (Some(a), Some(b)) => a.row.min(b.row),
        };
        let take = |side: &mut Option<hoppin_excel::Row>| {
            side.as_ref()
                .is_some_and(|r| r.row == row)
                .then(|| side.take())
                .flatten()
        };
        let (x, y) = (take(&mut a), take(&mut b));
        let cells = |r: &Option<hoppin_excel::Row>| r.as_ref().map_or(0, |r| r.cells.len());
        for i in 0..cells(&x).max(cells(&y)) {
            let get = |r: &Option<hoppin_excel::Row>| {
                r.as_ref()
                    .and_then(|r| r.cells.get(i).cloned())
                    .unwrap_or(Cell::Null)
            };
            if let Some(what) = differs(&get(&x), &get(&y)) {
                found.add(sheet, row, i + 1, what);
            }
        }
        if x.is_some() {
            a = next(&mut left)?;
        }
        if y.is_some() {
            b = next(&mut right)?;
        }
    }
}

fn differs(a: &Cell, b: &Cell) -> Option<&'static str> {
    match (a, b) {
        _ if a == b => None,
        // A whole number and the same number with decimals are one value.
        (Cell::Int(i), Cell::Float(f)) | (Cell::Float(f), Cell::Int(i)) => {
            (*i as f64 != *f || f.fract() != 0.0 || *f as i64 != *i).then_some("value")
        }
        _ if std::mem::discriminant(a) == std::mem::discriminant(b) => Some("value"),
        (Cell::Null, _) | (_, Cell::Null) => Some("missing"),
        _ => Some("type"),
    }
}
