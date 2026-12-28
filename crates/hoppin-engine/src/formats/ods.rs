//! Writing an OpenDocument spreadsheet with one sheet. Cells are typed;
//! a number a spreadsheet cannot keep exactly is written as text.

use std::fs::File;
use std::io::{BufWriter, Seek, Write};

use hoppin_core::data::{Row, Schema, Value};
use hoppin_core::output::OutputFile;
use zip::write::SimpleFileOptions;

const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";
/// The rows and columns of a LibreOffice sheet.
const MAX_ROWS: u64 = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
/// Spreadsheets keep numbers as doubles.
const EXACT_DIGITS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOptions {
    pub sheet: Option<String>,
}

pub(crate) fn sheet_name(name: Option<&str>) -> Result<String, String> {
    let name = name.unwrap_or("Sheet1");
    if name.is_empty()
        || name.contains(['[', ']', '*', '?', ':', '/', '\\'])
        || name.starts_with('\'')
        || name.ends_with('\'')
        || name.chars().any(char::is_control)
    {
        return Err(format!("`sheet`: `{name}` cannot be a sheet name"));
    }
    Ok(name.to_string())
}

pub struct Writer {
    file: Option<OutputFile>,
    sheet: String,
    content: Option<BufWriter<File>>,
    names: Vec<String>,
    rows: u64,
}

impl Writer {
    pub fn new(file: OutputFile, opts: &WriteOptions) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            sheet: sheet_name(opts.sheet.as_deref())?,
            content: None,
            names: Vec::new(),
            rows: 0,
        })
    }
}

fn escape(text: &str, out: &mut String) -> Result<(), String> {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' => out.push(c),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {
                return Err(format!(
                    "the character U+{:04X} cannot be in a spreadsheet",
                    u32::from(c)
                ));
            }
            c => out.push(c),
        }
    }
    Ok(())
}

/// Text as paragraphs; runs of blanks and tabs have elements of their own.
fn paragraphs(text: &str, out: &mut String) -> Result<(), String> {
    for line in text.replace("\r\n", "\n").split(['\n', '\r']) {
        out.push_str("<text:p>");
        let mut chars = line.chars().peekable();
        let mut first = true;
        while let Some(c) = chars.next() {
            match c {
                ' ' => {
                    let mut n = 1;
                    while chars.next_if_eq(&' ').is_some() {
                        n += 1;
                    }
                    // One blank between words may stay as it is.
                    if n == 1 && !first && chars.peek().is_some() {
                        out.push(' ');
                    } else {
                        out.push_str(&format!("<text:s text:c=\"{n}\"/>"));
                    }
                }
                '\t' => out.push_str("<text:tab/>"),
                c => escape(c.encode_utf8(&mut [0; 4]), out)?,
            }
            first = false;
        }
        out.push_str("</text:p>");
    }
    Ok(())
}

fn exact(text: &str) -> bool {
    let digits = text.trim_start_matches(['-', '0', '.']);
    digits.bytes().filter(u8::is_ascii_digit).count() <= EXACT_DIGITS
}

fn cell(value: &Value, out: &mut String) -> Result<(), String> {
    let (ty, attr, text) = match value {
        Value::Null => {
            out.push_str("<table:table-cell/>");
            return Ok(());
        }
        Value::Bool(b) => ("boolean", "boolean-value", b.to_string()),
        Value::Int(_) | Value::Decimal(_) if exact(&value.to_string()) => {
            ("float", "value", value.to_string())
        }
        Value::Float(f) if f.is_finite() => ("float", "value", value.to_string()),
        Value::Date(_) => ("date", "date-value", value.to_string()),
        Value::Timestamp(_) => ("date", "date-value", value.to_string().replace(' ', "T")),
        _ => ("string", "", value.to_string()),
    };
    out.push_str("<table:table-cell ");
    match value {
        Value::Date(_) => out.push_str("table:style-name=\"date\" "),
        Value::Timestamp(_) => out.push_str("table:style-name=\"time\" "),
        _ => {}
    }
    out.push_str("office:value-type=\"");
    out.push_str(ty);
    out.push('"');
    if !attr.is_empty() {
        out.push_str(&format!(" office:{attr}=\"{text}\""));
    }
    out.push('>');
    paragraphs(&text, out)?;
    out.push_str("</table:table-cell>");
    Ok(())
}

impl Writer {
    fn line(&mut self, values: &[Value]) -> Result<(), String> {
        self.rows += 1;
        if self.rows > MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows, the most a sheet holds"));
        }
        let mut out = String::from("<table:table-row>");
        for (value, name) in values.iter().zip(&self.names) {
            cell(value, &mut out)
                .map_err(|e| format!("row {}, column `{name}`: {e}", self.rows - 1))?;
        }
        out.push_str("</table:table-row>");
        self.content
            .as_mut()
            .expect("begun")
            .write_all(out.as_bytes())
            .map_err(|e| e.to_string())
    }
}

const NAMESPACES: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
    xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
    xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
    xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
    xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\" \
    office:version=\"1.2\"";

/// Dates and times shown as 2026-04-01 13:05:09 in any locale.
const STYLES: &str = "<office:automatic-styles>\
    <number:date-style style:name=\"D\"><number:year number:style=\"long\"/><number:text>-</number:text>\
    <number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/></number:date-style>\
    <number:date-style style:name=\"T\"><number:year number:style=\"long\"/><number:text>-</number:text>\
    <number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/><number:text> </number:text>\
    <number:hours number:style=\"long\"/><number:text>:</number:text><number:minutes number:style=\"long\"/><number:text>:</number:text>\
    <number:seconds number:style=\"long\"/></number:date-style>\
    <style:style style:name=\"date\" style:family=\"table-cell\" style:data-style-name=\"D\"/>\
    <style:style style:name=\"time\" style:family=\"table-cell\" style:data-style-name=\"T\"/>\
    </office:automatic-styles>";

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        if schema.fields.len() > MAX_COLUMNS {
            return Err(format!("a sheet holds at most {MAX_COLUMNS} columns"));
        }
        self.names = schema.names().map(str::to_string).collect();
        let mut content = BufWriter::new(tempfile::tempfile().map_err(|e| e.to_string())?);
        let mut sheet = String::new();
        escape(&self.sheet, &mut sheet)?;
        write!(
            content,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document-content {NAMESPACES}>{STYLES}\
             <office:body><office:spreadsheet><table:table table:name=\"{sheet}\">\
             <table:table-column table:number-columns-repeated=\"{}\"/>",
            self.names.len().max(1)
        )
        .map_err(|e| e.to_string())?;
        self.content = Some(content);
        let header: Vec<Value> = self.names.iter().cloned().map(Value::Text).collect();
        self.line(&header)
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.line(&row.values)
    }

    fn finish(&mut self) -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        let zipped = |e: zip::result::ZipError| e.to_string();
        let mut content = self
            .content
            .take()
            .expect("begun")
            .into_inner()
            .map_err(|e| e.to_string())?;
        content
            .write_all(
                b"</table:table></office:spreadsheet></office:body></office:document-content>",
            )
            .map_err(io)?;
        content.rewind().map_err(io)?;
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().map_err(io)?);
        let deflated =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        // The type comes first and uncompressed, so programs can sniff it.
        let stored = deflated.compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).map_err(zipped)?;
        zip.write_all(MIME.as_bytes()).map_err(io)?;
        zip.start_file("META-INF/manifest.xml", deflated)
            .map_err(zipped)?;
        write!(
            zip,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
             <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{MIME}\"/>\
             <manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
             </manifest:manifest>"
        )
        .map_err(io)?;
        zip.start_file("content.xml", deflated.large_file(true))
            .map_err(zipped)?;
        std::io::copy(&mut content, &mut zip).map_err(io)?;
        let mut done = zip.finish().map_err(zipped)?;
        done.rewind().map_err(io)?;
        let out = self.file.as_mut().expect("open");
        std::io::copy(&mut done, out).map_err(io)?;
        out.flush().map_err(io)
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}
