//! Find out what a file really is, whatever its extension says.
//!
//! Business systems often save other formats with an `.xls` extension: an
//! HTML table, SpreadsheetML 2003 XML, or plain CSV / TSV. Apache POI and
//! Calamine both refuse those; Hoppin reads them with the matching reader.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;

/// The real format of a spreadsheet file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileFormat {
    /// Office Open XML workbook (`.xlsx`, `.xlsm`, `.xltx`, Strict OOXML too).
    Xlsx,
    /// Excel binary workbook (`.xlsb`).
    Xlsb,
    /// Excel 97–2003 (BIFF8) or Excel 5.0/95 (BIFF5) in an OLE container.
    Xls,
    /// OpenDocument spreadsheet.
    Ods,
    /// Password-encrypted Office Open XML workbook (OLE container with an
    /// `EncryptedPackage` stream).
    EncryptedOoxml,
    /// Excel 2.x–4.0 worksheet (BIFF2–4, no OLE container).
    OldBiff,
    /// An HTML table.
    Html,
    /// SpreadsheetML 2003 (Excel "XML Spreadsheet 2003").
    SpreadsheetMl2003,
    /// Delimited text (CSV / TSV).
    Text,
    /// A zip file that is not a spreadsheet, or an unknown binary file.
    Unknown,
}

impl FileFormat {
    pub fn name(self) -> &'static str {
        match self {
            FileFormat::Xlsx => "xlsx",
            FileFormat::Xlsb => "xlsb",
            FileFormat::Xls => "xls",
            FileFormat::Ods => "ods",
            FileFormat::EncryptedOoxml => "encrypted xlsx",
            FileFormat::OldBiff => "Excel 2.x-4.0 worksheet (BIFF2-4)",
            FileFormat::Html => "HTML table",
            FileFormat::SpreadsheetMl2003 => "SpreadsheetML 2003",
            FileFormat::Text => "delimited text (CSV/TSV)",
            FileFormat::Unknown => "unknown",
        }
    }

    /// Whether the extension of `path` claims a different format, e.g. an
    /// `.xls` file that is really HTML.
    pub fn disguised_as(self, path: &Path) -> Option<String> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let expected: &[FileFormat] = match ext.as_str() {
            "xls" | "xlt" | "xla" => &[FileFormat::Xls, FileFormat::OldBiff],
            "xlsx" | "xlsm" | "xltx" | "xltm" | "xlam" => {
                &[FileFormat::Xlsx, FileFormat::EncryptedOoxml]
            }
            "xlsb" => &[FileFormat::Xlsb, FileFormat::EncryptedOoxml],
            "ods" => &[FileFormat::Ods],
            _ => return None,
        };
        (!expected.contains(&self)).then_some(ext)
    }
}

impl fmt::Display for FileFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Detects the format of the file at `path` from its content.
pub fn sniff_path(path: &Path) -> io::Result<FileFormat> {
    let mut f = File::open(path)?;
    let mut head = vec![0u8; 8192];
    let n = read_up_to(&mut f, &mut head)?;
    head.truncate(n);
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        f.seek(SeekFrom::Start(0))?;
        return Ok(sniff_zip(f));
    }
    if head.starts_with(&OLE_MAGIC) {
        f.seek(SeekFrom::Start(0))?;
        return Ok(sniff_ole(f));
    }
    Ok(sniff_bytes(&head))
}

/// Detects the format from the first bytes of a file (OLE and zip files
/// need the whole file; see [`sniff_path`]).
pub fn sniff_bytes(head: &[u8]) -> FileFormat {
    if head.starts_with(&OLE_MAGIC) {
        return FileFormat::Xls;
    }
    if head.starts_with(b"PK\x03\x04") {
        return FileFormat::Xlsx;
    }
    // BIFF2-4 BOF records: 0x0009, 0x0209, 0x0409, 0x0809 (BIFF5+ in a raw stream).
    if head.len() >= 4 && matches!(head[0], 0x09) && matches!(head[1], 0x00 | 0x02 | 0x04 | 0x08) {
        let len = u16::from_le_bytes([head[2], head[3]]);
        if (4..=20).contains(&len) {
            return FileFormat::OldBiff;
        }
    }
    let text = ascii_lower(strip_bom(head));
    let trimmed = text.trim_start();
    if trimmed.starts_with("<?xml") || trimmed.starts_with("<workbook") {
        if text.contains("urn:schemas-microsoft-com:office:spreadsheet") {
            return FileFormat::SpreadsheetMl2003;
        }
        if text.contains("<html") || text.contains("<table") {
            return FileFormat::Html;
        }
    }
    if trimmed.starts_with('<')
        && (text.contains("<html") || text.contains("<table") || text.contains("<!doctype html"))
    {
        return FileFormat::Html;
    }
    if text.contains("urn:schemas-microsoft-com:office:spreadsheet") && text.contains("<workbook") {
        return FileFormat::SpreadsheetMl2003;
    }
    if looks_like_text(head) {
        return FileFormat::Text;
    }
    FileFormat::Unknown
}

fn read_up_to(f: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn strip_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)
}

/// Lowercased ASCII view of the bytes; other bytes become spaces.
fn ascii_lower(b: &[u8]) -> String {
    b.iter()
        .map(|&c| {
            if c.is_ascii() {
                c.to_ascii_lowercase() as char
            } else {
                ' '
            }
        })
        .collect()
}

/// Text if there are no NUL bytes and few control characters (UTF-16 text
/// with a BOM counts as text too).
fn looks_like_text(b: &[u8]) -> bool {
    if b.starts_with(b"\xFF\xFE") || b.starts_with(b"\xFE\xFF") {
        return true;
    }
    if b.is_empty() {
        return false;
    }
    let bad = b
        .iter()
        .filter(|&&c| c == 0 || (c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r' | 0x0C | 0x1A)))
        .count();
    bad * 100 < b.len()
}

pub(crate) fn sniff_zip<R: Read + Seek>(r: R) -> FileFormat {
    let Ok(mut zip) = zip::ZipArchive::new(r) else {
        return FileFormat::Unknown;
    };
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_ascii_lowercase()))
        .collect();
    let has = |n: &str| {
        names
            .iter()
            .any(|x| x == n || x.ends_with(&format!("/{n}")))
    };
    if has("workbook.bin") {
        return FileFormat::Xlsb;
    }
    if has("workbook.xml") || names.iter().any(|n| n.starts_with("xl/")) {
        return FileFormat::Xlsx;
    }
    if names.iter().any(|n| n == "mimetype")
        && let Ok(mut m) = zip.by_name("mimetype")
    {
        let mut s = String::new();
        if m.read_to_string(&mut s).is_ok() && s.contains("opendocument.spreadsheet") {
            return FileFormat::Ods;
        }
    }
    if names.iter().any(|n| n == "content.xml") {
        return FileFormat::Ods;
    }
    FileFormat::Unknown
}

fn sniff_ole<R: Read>(mut r: R) -> FileFormat {
    // Stream names in the OLE directory are UTF-16LE; look for the one that
    // marks an encrypted OOXML package. Reading the whole file is fine here:
    // OLE spreadsheets are small compared with the memory they need anyway.
    let mut buf = Vec::new();
    if r.read_to_end(&mut buf).is_err() {
        return FileFormat::Unknown;
    }
    let needle: Vec<u8> = "EncryptedPackage"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    if buf.windows(needle.len()).any(|w| w == needle.as_slice()) {
        FileFormat::EncryptedOoxml
    } else {
        FileFormat::Xls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_formats() {
        assert_eq!(
            sniff_bytes(b"<html><body><table><tr><td>1</td></tr></table></body></html>"),
            FileFormat::Html
        );
        assert_eq!(
            sniff_bytes(b"\r\n\r\n<table border=1><tr><td>a</td></tr></table>"),
            FileFormat::Html
        );
        assert_eq!(
            sniff_bytes(
                b"<?xml version=\"1.0\"?>\n<?mso-application progid=\"Excel.Sheet\"?>\n<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">"
            ),
            FileFormat::SpreadsheetMl2003
        );
        assert_eq!(
            sniff_bytes("日付,金額\r\n2026/11/01,1000\r\n".as_bytes()),
            FileFormat::Text
        );
        assert_eq!(
            sniff_bytes(b"\x93\xfa\x95t,\x8b\xe0\x8az\r\n"),
            FileFormat::Text
        );
        assert_eq!(
            sniff_bytes(&[0x09, 0x04, 0x06, 0x00, 0, 0, 0x10, 0]),
            FileFormat::OldBiff
        );
        assert_eq!(sniff_bytes(&[0u8; 64]), FileFormat::Unknown);
    }

    #[test]
    fn disguise() {
        assert_eq!(
            FileFormat::Html.disguised_as(Path::new("a.xls")),
            Some("xls".to_string())
        );
        assert_eq!(FileFormat::Xls.disguised_as(Path::new("a.XLS")), None);
        assert_eq!(FileFormat::Html.disguised_as(Path::new("a.html")), None);
    }
}
