//! Number formats of `.xls` cells, read straight from the BIFF records.
//!
//! Calamine 0.40 decides date or number per cell from its own format table,
//! but it reads BIFF5 `FORMAT` strings with the wrong length field, so plain
//! numbers in Excel 95 files come back as dates, and it does not know the
//! Japanese era tokens. Its `.xls` range also does not say which XF (cell
//! style) a cell uses. This module reads the workbook globals and one sheet's
//! cell records to build a `(row, col) -> FormatKind` map, which the producer
//! uses to correct Calamine's values.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use encoding_rs::Encoding;

use crate::layout::{Layout, Merge};
use crate::numfmt::{FormatKind, builtin_kind, classify};

/// Format kinds of the numeric cells of one sheet, and its layout.
#[derive(Debug, Default)]
pub(crate) struct XlsFormats {
    cells: HashMap<(u32, u32), FormatKind>,
    pub layout: Layout,
    /// Rows and columns of the used area (`DIMENSIONS`).
    pub dims: Option<(u32, u32)>,
}

impl XlsFormats {
    pub(crate) fn kind(&self, row: u32, col: u32) -> Option<FormatKind> {
        self.cells.get(&(row, col)).copied()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Biff {
    V5,
    V8,
}

struct Record<'a> {
    typ: u16,
    data: &'a [u8],
}

fn records(stream: &[u8], start: usize) -> impl Iterator<Item = Record<'_>> {
    let mut pos = start;
    std::iter::from_fn(move || {
        let head = stream.get(pos..pos + 4)?;
        let typ = u16::from_le_bytes([head[0], head[1]]);
        let len = u16::from_le_bytes([head[2], head[3]]) as usize;
        let data = stream.get(pos + 4..pos + 4 + len)?;
        pos += 4 + len;
        Some(Record { typ, data })
    })
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    d.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i..i + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The encoding_rs encoding for a Windows code page, for BIFF5 strings.
pub(crate) fn codepage_encoding(cp: u16) -> Option<&'static Encoding> {
    let label = match cp {
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        874 => "windows-874",
        1250..=1258 => return Encoding::for_label(format!("windows-{cp}").as_bytes()),
        10000 => "macintosh",
        367 | 20127 | 32769 => "windows-1252",
        _ => return None,
    };
    Encoding::for_label(label.as_bytes())
}

fn decode_bytes(bytes: &[u8], enc: &'static Encoding) -> String {
    enc.decode_without_bom_handling(bytes).0.into_owned()
}

/// A BIFF8 `XLUnicodeString` (16-bit length) or `ShortXLUnicodeString`
/// (8-bit length) starting at `d[0]`.
fn biff8_string(d: &[u8], long_len: bool) -> Option<String> {
    let (cch, rest) = if long_len {
        (u16_at(d, 0)? as usize, d.get(2..)?)
    } else {
        (*d.first()? as usize, d.get(1..)?)
    };
    let flags = *rest.first()?;
    let chars = rest.get(1..)?;
    if flags & 1 == 0 {
        Some(chars.iter().take(cch).map(|&b| b as char).collect())
    } else {
        let units: Vec<u16> = chars
            .as_chunks::<2>()
            .0
            .iter()
            .take(cch)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// A BIFF5 string with an 8-bit length, in the workbook code page.
fn biff5_string(d: &[u8], enc: &'static Encoding) -> Option<String> {
    let cch = *d.first()? as usize;
    let bytes = d.get(1..1 + cch).or_else(|| d.get(1..))?;
    Some(decode_bytes(bytes, enc))
}

/// Reads the format kinds of `sheet` (by name, else by `index` among the
/// workbook's sheets). Returns `None` when the file can't be read this way,
/// for example when it is encrypted; the caller then keeps Calamine's values.
pub(crate) fn read(
    path: &Path,
    sheet: &str,
    index: usize,
    force_codepage: Option<u16>,
) -> Option<XlsFormats> {
    read_from(
        std::fs::File::open(path).ok()?,
        sheet,
        index,
        force_codepage,
    )
}

/// [`read`] from a compound file in memory or on disk.
pub(crate) fn read_from<R: Read + std::io::Seek>(
    file: R,
    sheet: &str,
    index: usize,
    force_codepage: Option<u16>,
) -> Option<XlsFormats> {
    let mut cf = cfb::CompoundFile::open(file).ok()?;
    let name = ["/Workbook", "/Book", "/WORKBOOK", "/BOOK"]
        .into_iter()
        .find(|n| cf.is_stream(n))?;
    let mut stream = Vec::new();
    cf.open_stream(name).ok()?.read_to_end(&mut stream).ok()?;

    let mut biff = Biff::V8;
    let mut enc: &'static Encoding = encoding_rs::WINDOWS_1252;
    if let Some(cp) = force_codepage.and_then(codepage_encoding) {
        enc = cp;
    }
    let mut formats: HashMap<u16, FormatKind> = HashMap::new();
    let mut xfs: Vec<u16> = Vec::new();
    let mut sheets: Vec<(u32, String)> = Vec::new();
    for (i, r) in records(&stream, 0).enumerate() {
        match r.typ {
            // BOF: the version of the globals substream.
            0x0809 if i == 0 => {
                if u16_at(r.data, 0)? != 0x0600 {
                    biff = Biff::V5;
                }
            }
            // FILEPASS: encrypted, the records below are not readable.
            0x002F => return None,
            // CODEPAGE
            0x0042 if force_codepage.is_none() => {
                if let Some(e) = u16_at(r.data, 0).and_then(codepage_encoding) {
                    enc = e;
                }
            }
            // FORMAT
            0x041E => {
                let id = u16_at(r.data, 0)?;
                let rest = r.data.get(2..)?;
                let code = match biff {
                    Biff::V5 => biff5_string(rest, enc),
                    Biff::V8 => biff8_string(rest, true),
                };
                if let Some(code) = code {
                    formats.insert(id, classify(&code));
                }
            }
            // XF: the format id is the second field in BIFF5 and BIFF8.
            0x00E0 => xfs.push(u16_at(r.data, 2)?),
            // BOUNDSHEET
            0x0085 => {
                let pos = u32_at(r.data, 0)?;
                let rest = r.data.get(6..)?;
                let name = match biff {
                    Biff::V5 => biff5_string(rest, enc),
                    Biff::V8 => biff8_string(rest, false),
                }
                .unwrap_or_default();
                sheets.push((pos, name));
            }
            0x000A => break,
            _ => {}
        }
    }
    let kinds: Vec<FormatKind> = xfs
        .iter()
        .map(|id| match formats.get(id) {
            Some(&k) if k != FormatKind::General => k,
            _ => builtin_kind(u32::from(*id)).unwrap_or(FormatKind::General),
        })
        .collect();
    let start = sheets
        .iter()
        .find(|(_, n)| n == sheet)
        .or_else(|| sheets.get(index))
        .map(|(p, _)| *p as usize)?;

    let mut out = XlsFormats::default();
    let mut cells = HashMap::new();
    let mut put = |row: u16, col: u16, xf: u16| {
        if let Some(&k) = kinds.get(xf as usize) {
            cells.insert((row as u32, col as u32), k);
        }
    };
    for r in records(&stream, start).skip(1) {
        let d = r.data;
        match r.typ {
            // DIMENSIONS: first row, last row + 1, first col, last col + 1
            0x0200 => {
                out.dims = match biff {
                    Biff::V8 => Some((
                        u32_at(d, 4)?.saturating_sub(u32_at(d, 0)?),
                        u32::from(u16_at(d, 10)?.saturating_sub(u16_at(d, 8)?)),
                    )),
                    Biff::V5 => Some((
                        u32::from(u16_at(d, 2)?.saturating_sub(u16_at(d, 0)?)),
                        u32::from(u16_at(d, 6)?.saturating_sub(u16_at(d, 4)?)),
                    )),
                };
            }
            // ROW: flags at 12, bit 5 = hidden (zero height)
            0x0208 => {
                if u16_at(d, 12)? & 0x0020 != 0 {
                    out.layout.hidden_rows.insert(u32::from(u16_at(d, 0)?));
                }
            }
            // COLINFO: first col, last col, width, xf, flags (bit 0 = hidden)
            0x007D => {
                if u16_at(d, 8)? & 1 != 0 {
                    let (first, last) = (u16_at(d, 0)?, u16_at(d, 2)?.min(255));
                    out.layout.hidden_cols.extend((first..=last).map(u32::from));
                }
            }
            // MERGEDCELLS (BIFF8): count, then (first row, last row, first col, last col)*
            0x00E5 => {
                for c in d.get(2..)?.as_chunks::<8>().0 {
                    let w = |i: usize| u32::from(u16::from_le_bytes([c[i], c[i + 1]]));
                    out.layout.merged.push(Merge {
                        first_row: w(0),
                        last_row: w(2),
                        first_col: w(4),
                        last_col: w(6),
                    });
                }
            }
            // NUMBER, RK, FORMULA (BIFF5 and BIFF8)
            0x0203 | 0x027E | 0x0006 => put(u16_at(d, 0)?, u16_at(d, 2)?, u16_at(d, 4)?),
            // MULRK: row, first column, (xf, rk)*, last column
            0x00BD => {
                let row = u16_at(d, 0)?;
                let first = u16_at(d, 2)?;
                let body = d.get(4..d.len().saturating_sub(2))?;
                for (i, chunk) in body.as_chunks::<6>().0.iter().enumerate() {
                    put(
                        row,
                        first + i as u16,
                        u16::from_le_bytes([chunk[0], chunk[1]]),
                    );
                }
            }
            0x000A => break,
            _ => {}
        }
    }
    out.cells = cells;
    out.layout.hidden_cols.sort_unstable();
    out.layout.hidden_cols.dedup();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biff8_strings() {
        assert_eq!(
            biff8_string(&[3, 0, 0, b'a', b'b', b'c'], true).unwrap(),
            "abc"
        );
        assert_eq!(
            biff8_string(&[1, 1, 0x74, 0x5E], false).unwrap(),
            "\u{5E74}"
        );
    }

    #[test]
    fn biff5_shift_jis() {
        let enc = codepage_encoding(932).unwrap();
        assert_eq!(biff5_string(&[2, 0x94, 0x4E], enc).unwrap(), "年");
    }
}
