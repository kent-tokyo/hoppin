//! Finding the tables on a sheet: a report often holds more than one, with
//! titles between them. Blocks of cells are separated by empty rows and
//! columns; each table comes with its range in A1 notation, for `--range`.

use std::path::Path;

use serde::Serialize;

use crate::range::column_name;
use crate::{Cell, ExcelError, ExcelOptions, ExcelReader, HeaderRow};

/// Sheets with more filled cells than this are not searched.
const MAX_CELLS: u64 = 2_000_000;
const TOTAL_WORDS: [&str; 9] = [
    "合計", "小計", "総計", "合计", "小计", "总计", "합계", "total", "subtotal",
];

/// A table found on a sheet.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Table {
    /// For example `A3:C6`.
    pub range: String,
    /// Rows including the header.
    pub rows: u32,
    pub columns: u32,
    /// The first row, when it is all text.
    pub header: Vec<String>,
    /// Ranges of rows that look like totals. They are part of the table.
    pub possible_totals: Vec<String>,
}

/// Text outside any table: titles and notes.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Note {
    pub cell: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetTables {
    pub sheet: String,
    pub tables: Vec<Table>,
    pub notes: Vec<Note>,
}

/// Filled cells, `rows` by 1-based row number, cells by 0-based column.
type Grid = Vec<(u32, Vec<(u32, Cell)>)>;

/// A rectangle, both ends included.
#[derive(Debug, Clone, Copy)]
struct Area {
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
}

impl Area {
    fn a1(self) -> String {
        format!(
            "{}{}:{}{}",
            column_name(self.left),
            self.top,
            column_name(self.right),
            self.bottom
        )
    }
}

/// The cells of `grid` inside `area`.
fn cells(grid: &Grid, area: Area) -> impl Iterator<Item = (u32, u32, &Cell)> {
    let start = grid.partition_point(|(r, _)| *r < area.top);
    grid[start..]
        .iter()
        .take_while(move |(r, _)| *r <= area.bottom)
        .flat_map(move |(r, row)| {
            row.iter()
                .filter(move |(c, _)| *c >= area.left && *c <= area.right)
                .map(move |(c, v)| (*r, *c, v))
        })
}

/// Runs of consecutive numbers in a sorted, distinct list.
fn runs(values: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &v in values {
        match out.last_mut() {
            Some(last) if last.1 + 1 == v => last.1 = v,
            _ => out.push((v, v)),
        }
    }
    out
}

/// Splits `area` at empty rows, then at empty columns, until neither
/// separates anything.
fn split(grid: &Grid, area: Area, out: &mut Vec<Area>) {
    let mut rows: Vec<u32> = cells(grid, area).map(|(r, _, _)| r).collect();
    rows.dedup();
    let rows = runs(&rows);
    if rows.len() > 1 {
        for (top, bottom) in rows {
            split(
                grid,
                Area {
                    top,
                    bottom,
                    ..area
                },
                out,
            );
        }
        return;
    }
    let mut cols: Vec<u32> = cells(grid, area).map(|(_, c, _)| c).collect();
    cols.sort_unstable();
    cols.dedup();
    let cols = runs(&cols);
    let Some(&(top, bottom)) = rows.first() else {
        return;
    };
    if cols.len() > 1 {
        for (left, right) in cols {
            split(
                grid,
                Area {
                    top,
                    bottom,
                    left,
                    right,
                },
                out,
            );
        }
        return;
    }
    let Some(&(left, right)) = cols.first() else {
        return;
    };
    out.push(Area {
        top,
        bottom,
        left,
        right,
    });
}

fn row_cells(grid: &Grid, area: Area, row: u32) -> Vec<(u32, &Cell)> {
    cells(
        grid,
        Area {
            top: row,
            bottom: row,
            ..area
        },
    )
    .map(|(_, c, v)| (c, v))
    .collect()
}

fn is_total(cell: &Cell) -> bool {
    let Cell::Text(t) = cell else { return false };
    let t: String = t
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    TOTAL_WORDS.iter().any(|w| {
        t.strip_prefix(w)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '：', '(', '（']))
    })
}

fn find(grid: &Grid) -> (Vec<Table>, Vec<Note>) {
    let mut areas = Vec::new();
    let all = Area {
        top: 0,
        bottom: u32::MAX,
        left: 0,
        right: u32::MAX,
    };
    split(grid, all, &mut areas);
    areas.sort_by_key(|a| (a.top, a.left));
    let (mut tables, mut notes) = (Vec::new(), Vec::new());
    // One empty row inside a table: same columns below, starting with values.
    let mut joined: Vec<Area> = Vec::new();
    for a in areas {
        let continues = row_cells(grid, a, a.top)
            .iter()
            .any(|(_, v)| !matches!(v, Cell::Text(_)));
        match joined
            .iter_mut()
            .find(|p| continues && p.left == a.left && p.right == a.right && p.bottom + 2 == a.top)
        {
            Some(p) => p.bottom = a.bottom,
            None => joined.push(a),
        }
    }
    let note = |row: u32, col: u32, v: &Cell| Note {
        cell: format!("{}{row}", column_name(col)),
        text: v.to_text(),
    };
    for mut area in joined {
        // Titles written directly above a table.
        while area.right > area.left && area.bottom > area.top {
            let first = row_cells(grid, area, area.top);
            if let [(c, v @ Cell::Text(_))] = first.as_slice() {
                notes.push(note(area.top, *c, v));
                area.top += 1;
            } else {
                break;
            }
        }
        if area.right == area.left || area.bottom == area.top {
            notes.extend(cells(grid, area).map(|(r, c, v)| note(r, c, v)));
            continue;
        }
        let first = row_cells(grid, area, area.top);
        let header = if first.iter().all(|(_, v)| matches!(v, Cell::Text(_))) {
            first.iter().map(|(_, v)| v.to_text()).collect()
        } else {
            Vec::new()
        };
        let possible_totals = (area.top + 1..=area.bottom)
            .filter(|&r| {
                row_cells(grid, area, r)
                    .iter()
                    .take(2)
                    .any(|(_, v)| is_total(v))
            })
            .map(|r| {
                Area {
                    top: r,
                    bottom: r,
                    ..area
                }
                .a1()
            })
            .collect();
        tables.push(Table {
            range: area.a1(),
            rows: area.bottom - area.top + 1,
            columns: area.right - area.left + 1,
            header,
            possible_totals,
        });
    }
    (tables, notes)
}

/// The tables on the selected sheet of the file at `path`.
pub fn detect_tables(path: &Path, mut options: ExcelOptions) -> Result<SheetTables, ExcelError> {
    if options.range.is_some() || options.data_start.is_some() || options.skip_hidden {
        return Err(ExcelError::OptionUnsupported(
            "--range, --data-start and --skip-hidden are not used to find tables".into(),
        ));
    }
    options.header = HeaderRow::None;
    options.max_cells = Some(options.max_cells.map_or(MAX_CELLS, |m| m.min(MAX_CELLS)));
    let mut reader = ExcelReader::open(path, options)?;
    let sheet = reader.info().sheet.clone();
    let mut grid = Grid::new();
    for row in reader.by_ref() {
        let row = row?;
        let filled = (0u32..)
            .zip(row.cells)
            .filter(|(_, c)| !c.is_null())
            .collect();
        grid.push((row.row, filled));
    }
    let (tables, notes) = find(&grid);
    Ok(SheetTables {
        sheet,
        tables,
        notes,
    })
}

#[cfg(test)]
#[path = "../tests/unit/tables_tests.rs"]
mod tests;
