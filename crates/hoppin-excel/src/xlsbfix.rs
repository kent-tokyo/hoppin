//! Repair of `.xlsb` workbooks whose sheet records Calamine can't read.
//!
//! Some writers put an extra 4-byte field into `BrtBundleSh` (the record that
//! lists a sheet in `xl/workbook.bin`) before the relationship id, so
//! Calamine 0.40 reads the id from the wrong place and stops with
//! "Unrecognized sheet relationship id" (Apache POI's `Simple.xlsb`). POI
//! reads these files by looking for the id a field further on. Hoppin does
//! the same: it rewrites such records to the standard layout in a copy of
//! the package held in memory.

use std::io::{Cursor, Read, Seek, Write};

use zip::ZipArchive;
use zip::write::{SimpleFileOptions, ZipWriter};

const BRT_BUNDLE_SH: u32 = 0x009C;

/// Reads a record type or size: 7 bits per byte, high bit = more.
fn varint(d: &[u8], pos: &mut usize, max_bytes: usize) -> Option<u32> {
    let mut v = 0u32;
    for i in 0..max_bytes {
        let b = *d.get(*pos)?;
        *pos += 1;
        v |= u32::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
}

fn push_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i..i + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The UTF-16 string with a 32-bit length at `d[i..]`, and where it ends.
fn wide_str(d: &[u8], i: usize) -> Option<(String, usize)> {
    let n = u32_at(d, i)? as usize;
    let bytes = d.get(i + 4..i + 4 + n.checked_mul(2)?)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    Some((String::from_utf16(&units).ok()?, i + 4 + n * 2))
}

/// Whether a `BrtBundleSh` body reads as standard: id at 8, name after it,
/// ending at the end of the record.
fn standard(body: &[u8]) -> bool {
    if u32_at(body, 8) == Some(u32::MAX) {
        return true;
    }
    wide_str(body, 8)
        .and_then(|(id, end)| {
            let (_, name_end) = wide_str(body, end)?;
            Some(id.starts_with("rId") && name_end == body.len())
        })
        .unwrap_or(false)
}

/// The workbook part with `BrtBundleSh` records in the standard layout, or
/// `None` when nothing needed fixing.
fn fix_workbook(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(d.len());
    let mut changed = false;
    let mut pos = 0;
    while pos < d.len() {
        let start = pos;
        let typ = varint(d, &mut pos, 2)?;
        let len = varint(d, &mut pos, 4)? as usize;
        let body = d.get(pos..pos + len)?;
        pos += len;
        if typ == BRT_BUNDLE_SH && !standard(body) {
            // An extra field before the id: drop bytes 4..8 when the rest
            // then reads as standard.
            let fixed: Vec<u8> = [&body[..4.min(body.len())], body.get(8..)?].concat();
            if standard(&fixed) {
                push_varint(&mut out, typ);
                push_varint(&mut out, fixed.len() as u32);
                out.extend_from_slice(&fixed);
                changed = true;
                continue;
            }
        }
        out.extend_from_slice(&d[start..pos]);
    }
    changed.then_some(out)
}

/// A repaired copy of an `.xlsb` package, or `None` when it has nothing this
/// module fixes.
pub(crate) fn repair<R: Read + Seek>(reader: R) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(reader).ok()?;
    let name = zip
        .file_names()
        .filter_map(Result::ok)
        .find(|n| n.eq_ignore_ascii_case("xl/workbook.bin"))?
        .into_owned();
    let mut wb = Vec::new();
    zip.by_name(&name).ok()?.read_to_end(&mut wb).ok()?;
    let fixed = fix_workbook(&wb)?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).ok()?;
        if file.name().is_ok_and(|n| n == name) {
            drop(file);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            out.start_file(name.as_str(), options).ok()?;
            out.write_all(&fixed).ok()?;
        } else {
            out.raw_copy_file(file).ok()?;
        }
    }
    Some(out.finish().ok()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(s: &str) -> Vec<u8> {
        let mut v = (s.encode_utf16().count() as u32).to_le_bytes().to_vec();
        v.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        v
    }

    #[test]
    fn extra_field_is_dropped() {
        let mut body = vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        body.extend(wide("rId1"));
        body.extend(wide("Sheet1"));
        let mut rec = Vec::new();
        push_varint(&mut rec, BRT_BUNDLE_SH);
        push_varint(&mut rec, body.len() as u32);
        rec.extend(&body);
        let fixed = fix_workbook(&rec).unwrap();
        let mut pos = 0;
        assert_eq!(varint(&fixed, &mut pos, 2), Some(BRT_BUNDLE_SH));
        let len = varint(&fixed, &mut pos, 4).unwrap() as usize;
        assert!(standard(&fixed[pos..pos + len]));
        assert_eq!(len, body.len() - 4);
        // A standard record is left alone.
        assert_eq!(fix_workbook(&fixed), None);
    }
}
