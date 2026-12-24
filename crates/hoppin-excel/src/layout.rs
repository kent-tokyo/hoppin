//! Sheet layout that the cell readers don't give: merged ranges and hidden
//! rows and columns, and formula cells saved without a value.
//!
//! For `.xlsx` the worksheet XML is scanned once more for `<mergeCell>`,
//! `<row hidden>`, `<col hidden>` and `<f>` without `<v>`; cell values are
//! skipped, so the scan is fast and needs no memory per cell. `.xls` layout
//! comes from the BIFF records ([`crate::xlsfmt`]).

use std::collections::HashSet;
use std::io::{BufReader, Read, Seek};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::Cell;

/// What to do with merged cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MergedCells {
    /// Only the top-left cell of a merged range has the value (as in Excel's
    /// own files).
    #[default]
    Keep,
    /// Copy the value of the top-left cell into every cell of the range.
    Fill,
}

impl std::str::FromStr for MergedCells {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "keep" => Ok(MergedCells::Keep),
            "fill" => Ok(MergedCells::Fill),
            _ => Err(format!("merged cells: keep or fill, not `{s}`")),
        }
    }
}

/// A merged range, 0-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Merge {
    pub first_row: u32,
    pub last_row: u32,
    pub first_col: u32,
    pub last_col: u32,
}

/// Layout of one sheet, 0-based rows and columns.
#[derive(Debug, Default)]
pub(crate) struct Layout {
    pub merged: Vec<Merge>,
    pub hidden_rows: HashSet<u32>,
    /// Hidden columns, sorted.
    pub hidden_cols: Vec<u32>,
    /// Formula cells saved without a calculated value.
    pub formulas_without_value: u64,
}

/// Applies merged-cell fill to rows as they stream past. Rows arrive in
/// order, so the value of each range's top-left cell is known before the
/// rows below it.
#[derive(Debug, Default)]
pub(crate) struct MergeFill {
    /// (range, value of its top-left cell)
    active: Vec<(Merge, Cell)>,
    /// Ranges not started yet, sorted by first row, last first.
    waiting: Vec<Merge>,
}

impl MergeFill {
    pub fn new(mut merged: Vec<Merge>) -> MergeFill {
        merged.sort_by_key(|m| std::cmp::Reverse(m.first_row));
        MergeFill {
            active: Vec::new(),
            waiting: merged,
        }
    }

    /// Fills the cells of row `r` (0-based) that lie in a merged range.
    pub fn apply(&mut self, r: u32, cells: &mut Vec<Cell>) {
        self.active.retain(|(m, _)| m.last_row >= r);
        while let Some(m) = self.waiting.last().copied() {
            if m.first_row > r {
                break;
            }
            self.waiting.pop();
            if m.last_row < r {
                continue;
            }
            let value = if m.first_row == r {
                cells
                    .get(m.first_col as usize)
                    .cloned()
                    .unwrap_or(Cell::Null)
            } else {
                // The top-left row was empty and never arrived.
                Cell::Null
            };
            self.active.push((m, value));
        }
        for (m, value) in &self.active {
            if value.is_null() {
                continue;
            }
            let last = m.last_col as usize;
            if cells.len() <= last {
                cells.resize(last + 1, Cell::Null);
            }
            for c in &mut cells[m.first_col as usize..=last] {
                if c.is_null() {
                    *c = value.clone();
                }
            }
        }
    }
}

/// Drops the hidden columns (sorted) from a row.
pub(crate) fn drop_columns(cells: &mut Vec<Cell>, hidden: &[u32]) {
    if hidden.is_empty() {
        return;
    }
    let mut i = 0u32;
    cells.retain(|_| {
        let keep = hidden.binary_search(&i).is_err();
        i += 1;
        keep
    });
}

/// The layout of `sheet` in an `.xlsx` or `.xls` file; `None` for other
/// formats or when it can't be read.
pub(crate) fn scan(
    path: &std::path::Path,
    format: crate::FileFormat,
    sheet: &str,
    codepage: Option<u16>,
) -> Option<Layout> {
    match format {
        crate::FileFormat::Xlsx => {
            xlsx_layout(BufReader::new(std::fs::File::open(path).ok()?), sheet)
        }
        crate::FileFormat::Xls => {
            // The sheet index is only a fallback when names don't match.
            crate::xlsfmt::read(path, sheet, usize::MAX, codepage).map(|f| f.layout)
        }
        _ => None,
    }
}

/// "B12" -> (11, 1), 0-based (row, col).
fn parse_ref(s: &str) -> Option<(u32, u32)> {
    let s = s.trim_start_matches('$');
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    let mut col = 0u32;
    for b in letters.trim_end_matches('$').bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        col = col * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1);
    }
    let row: u32 = digits.parse().ok()?;
    Some((row.checked_sub(1)?, col.checked_sub(1)?))
}

pub(crate) fn parse_range(s: &str) -> Option<Merge> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let (r0, c0) = parse_ref(a)?;
    let (r1, c1) = parse_ref(b)?;
    Some(Merge {
        first_row: r0.min(r1),
        last_row: r0.max(r1),
        first_col: c0.min(c1),
        last_col: c0.max(c1),
    })
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name)
        .and_then(|a| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

fn is_true(v: Option<String>) -> bool {
    matches!(v.as_deref(), Some("1" | "true"))
}

/// The zip entry named `path`, ignoring case (some tools write part names
/// in a different case than the relationships use).
fn find_entry<R: Read + Seek>(zip: &ZipArchive<R>, path: &str) -> Option<String> {
    let path = path.trim_start_matches('/');
    zip.file_names()
        .filter_map(Result::ok)
        .find(|n| n.eq_ignore_ascii_case(path))
        .map(|n| n.into_owned())
}

fn read_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, path: &str) -> Option<Vec<u8>> {
    let name = find_entry(zip, path)?;
    let mut out = Vec::new();
    zip.by_name(&name).ok()?.read_to_end(&mut out).ok()?;
    Some(out)
}

/// Relationship id -> target, from a `.rels` part.
fn relationships(xml: &[u8]) -> Vec<(String, String, String)> {
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(target)) = (attr(&e, "Id"), attr(&e, "Target")) {
                    out.push((id, attr(&e, "Type").unwrap_or_default(), target));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// Resolves a relationship target against the folder of its source part.
fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The worksheet part of `sheet` in an `.xlsx` package.
fn sheet_part<R: Read + Seek>(zip: &mut ZipArchive<R>, sheet: &str) -> Option<String> {
    let root = read_entry(zip, "_rels/.rels")?;
    let wb_path = relationships(&root)
        .into_iter()
        .find(|(_, t, _)| t.ends_with("/officeDocument"))
        .map(|(_, _, target)| resolve("", &target))?;
    let wb_dir = wb_path.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let wb_name = wb_path
        .rsplit_once('/')
        .map_or(wb_path.as_str(), |(_, n)| n);
    let rels = read_entry(zip, &format!("{wb_dir}/_rels/{wb_name}.rels"))?;
    let rels = relationships(&rels);
    let workbook = read_entry(zip, &wb_path)?;
    let mut r = quick_xml::Reader::from_reader(workbook.as_slice());
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "sheet" => {
                if attr(&e, "name").as_deref() == Some(sheet) {
                    let id = attr(&e, "id")?;
                    let target = rels.iter().find(|(i, _, _)| *i == id)?.2.clone();
                    return Some(resolve(&wb_dir, &target));
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
}

/// Scans the worksheet XML of `sheet` for its layout. `None` when the part
/// can't be found or read.
pub(crate) fn xlsx_layout<R: Read + Seek>(reader: R, sheet: &str) -> Option<Layout> {
    let mut zip = ZipArchive::new(reader).ok()?;
    let part = sheet_part(&mut zip, sheet)?;
    let name = find_entry(&zip, &part)?;
    // Most sheets are plain XML; the others are read again in full.
    if let Some(layout) = crate::layout_fast::scan(zip.by_name(&name).ok()?) {
        return Some(layout);
    }
    parse_sheet(zip.by_name(&name).ok()?)
}

fn parse_sheet<R: Read>(entry: R) -> Option<Layout> {
    let mut r = quick_xml::Reader::from_reader(BufReader::new(entry));
    let mut layout = Layout::default();
    let mut hidden_cols = Vec::new();
    let mut buf = Vec::new();
    // Inside a <c>: whether it has <f> and a non-empty <v>.
    let (mut in_cell, mut has_f, mut has_v, mut in_v) = (false, false, false, false);
    let mut row_index = 0u32;
    loop {
        let ev = r.read_event_into(&mut buf).ok()?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                match e.local_name().as_ref() {
                    "row" => {
                        row_index = attr(e, "r")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(row_index + 1);
                        if is_true(attr(e, "hidden")) {
                            layout.hidden_rows.insert(row_index.saturating_sub(1));
                        }
                    }
                    "col" if is_true(attr(e, "hidden")) => {
                        let min = attr(e, "min").and_then(|v| v.parse::<u32>().ok());
                        let max = attr(e, "max").and_then(|v| v.parse::<u32>().ok());
                        if let (Some(min), Some(max)) = (min, max) {
                            // A <col> can cover every column up to 16384.
                            hidden_cols.extend((min.max(1) - 1)..max.min(16_384));
                        }
                    }
                    "c" if !empty => (in_cell, has_f, has_v) = (true, false, false),
                    "f" if in_cell => has_f = true,
                    "v" if in_cell && !empty => in_v = true,
                    "mergeCell" => {
                        if let Some(m) = attr(e, "ref").as_deref().and_then(parse_range) {
                            layout.merged.push(m);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref t) if in_v && !t.is_empty() => has_v = true,
            Event::End(ref e) if e.local_name().as_ref() == "v" => in_v = false,
            Event::End(ref e) if e.local_name().as_ref() == "c" => {
                if has_f && !has_v {
                    layout.formulas_without_value += 1;
                }
                in_cell = false;
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    hidden_cols.sort_unstable();
    hidden_cols.dedup();
    layout.hidden_cols = hidden_cols;
    Some(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
        "<worksheet xmlns=\"urn:x\" xmlns:x14ac=\"urn:y\"><cols>",
        "<col min=\"2\" max=\"3\" hidden=\"1\"/></cols><sheetData>",
        "<row r=\"1\" x14ac:dyDescent=\"0.2\"><c r=\"A1\" t=\"s\"><v>0</v></c>",
        "<c r=\"B1\"><f>A1&amp;\"x\"</f></c><c r=\"C1\"><f>1</f><v></v></c></row>",
        "<row r='3' hidden='true'><c r=\"A3\" t=\"inlineStr\"><is><t>売上 &lt; 1</t></is></c>",
        "<c r=\"B3\"/></row><x:row hidden=\"1\"></x:row></sheetData>",
        "<mergeCells count=\"1\"><mergeCell ref=\"A1:B2\"/></mergeCells></worksheet>"
    );

    /// Reads a few bytes at a time, so tokens are split between reads.
    struct Slow<'a>(&'a [u8], usize);

    impl Read for Slow<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(buf.len()).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    /// Whether the fast scan answered; it must then agree with the parser.
    fn agrees(xml: &[u8], step: usize) -> bool {
        let Some(fast) = crate::layout_fast::scan(Slow(xml, step)) else {
            return false;
        };
        let full = parse_sheet(xml);
        // The hidden rows are a set, so their order says nothing.
        let parts = |l: Layout| {
            let mut rows: Vec<u32> = l.hidden_rows.into_iter().collect();
            rows.sort_unstable();
            (
                format!("{:?}", l.merged),
                rows,
                l.hidden_cols,
                l.formulas_without_value,
            )
        };
        assert_eq!(
            Some(parts(fast)),
            full.map(parts),
            "{}",
            String::from_utf8_lossy(xml)
        );
        true
    }

    #[test]
    fn fast_scan_reads_a_plain_sheet() {
        for step in [1, 2, 3, 7, 4096] {
            assert!(agrees(SHEET.as_bytes(), step));
        }
        let layout = crate::layout_fast::scan(SHEET.as_bytes()).unwrap();
        assert_eq!(layout.formulas_without_value, 2);
        assert_eq!(layout.hidden_cols, [1, 2]);
        assert_eq!(layout.merged.len(), 1);
    }

    #[test]
    fn fast_scan_never_disagrees_on_damaged_sheets() {
        const PIECES: [&[u8]; 24] = [
            b"<",
            b">",
            b"/",
            b"&",
            b";",
            b"\"",
            b"'",
            b"=",
            b" ",
            b"\t",
            b"!",
            b"?",
            b":",
            b"a",
            b"1",
            b"<!--",
            b"-->",
            b"<![CDATA[",
            b"</c>",
            b"<v>",
            b"</v>",
            b"<f/>",
            b"&amp;",
            b"\xff",
        ];
        // A fixed pseudo-random sequence, the same on every run.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut answered = 0;
        for _ in 0..60_000 {
            let mut xml = SHEET.as_bytes().to_vec();
            for _ in 0..1 + next(4) {
                let at = next(xml.len());
                match next(3) {
                    0 => {
                        xml.remove(at);
                    }
                    1 => {
                        let piece = PIECES[next(PIECES.len())];
                        xml.splice(at..at, piece.iter().copied());
                    }
                    _ => {
                        let piece = PIECES[next(PIECES.len())];
                        xml.splice(at..at + 1, piece.iter().copied());
                    }
                }
            }
            answered += usize::from(agrees(&xml, 1 + next(64)));
        }
        assert!(answered > 1_000, "{answered}");
    }

    #[test]
    fn refs() {
        assert_eq!(parse_ref("A1"), Some((0, 0)));
        assert_eq!(parse_ref("$AB$12"), Some((11, 27)));
        assert_eq!(
            parse_range("B2:C4"),
            Some(Merge {
                first_row: 1,
                last_row: 3,
                first_col: 1,
                last_col: 2
            })
        );
        assert_eq!(
            resolve("xl", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(resolve("xl", "/xl/worksheets/s.xml"), "xl/worksheets/s.xml");
        assert_eq!(resolve("xl/a", "../b.xml"), "xl/b.xml");
    }

    #[test]
    fn fill_and_drop() {
        let mut f = MergeFill::new(vec![Merge {
            first_row: 0,
            last_row: 1,
            first_col: 0,
            last_col: 1,
        }]);
        let mut r0 = vec![Cell::Text("a".into()), Cell::Null, Cell::Int(1)];
        f.apply(0, &mut r0);
        assert_eq!(r0[1], Cell::Text("a".into()));
        let mut r1 = vec![Cell::Null, Cell::Null, Cell::Int(2)];
        f.apply(1, &mut r1);
        assert_eq!(r1[0], Cell::Text("a".into()));
        let mut r2 = vec![Cell::Null];
        f.apply(2, &mut r2);
        assert!(r2[0].is_null());
        let mut cells = vec![Cell::Int(1), Cell::Int(2), Cell::Int(3)];
        drop_columns(&mut cells, &[1]);
        assert_eq!(cells, vec![Cell::Int(1), Cell::Int(3)]);
    }
}
