//! `hoppin convert` with a spreadsheet as input: one sheet to a CSV file in
//! any supported encoding, with typed values (ISO dates, exact decimals).

use std::cell::RefCell;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use hoppin_core::data::RecordSink;
use hoppin_core::data::{Item, RecordSource};
use hoppin_csv::inspect::thousands;
use hoppin_encoding::normalize::cp932_compat;
use hoppin_encoding::{TextEncoding, encode_strict};
use hoppin_excel::{ExcelOptions, ExcelSource, SheetSelection, XlsxOptions, XlsxSink};

use crate::excel_cmd::{default_options, parse_excel_option, password_from};
use hoppin_core::output::{OutputFile, check_paths};

pub const HELP: &str = "\
hoppin convert (Excel): write worksheets as a CSV file or an .xlsx workbook

Usage:
  hoppin convert [options] <book.xlsx|.xlsm|.xlsb|.xls|.ods> <output.csv|.xlsx>

An output ending in .xlsx is written as one worksheet with the column names
in the first row (bold, frozen, with a filter; streamed, flat memory). Numbers
stay numbers; decimals with more digits than Excel holds (15) are written as
text so no digit is lost; dates and timestamps are date cells. The sheet keeps
its name, columns are sized to their names, and --lang (or kana / Hangul in
the column names) picks a CJK font.

Column types come from the first 1,000 rows. Dates are written as
YYYY-MM-DD (or YYYY-MM-DD HH:MM:SS), numbers exactly as Excel shows them in
General format, empty cells and error cells (#N/A ...) as empty fields.
A row whose value doesn't fit its column's type, or with cells to the right
of the last header column, or with characters the output encoding can't
hold, goes to the reject file (UTF-8 CSV: row, reason, cells...) and the
exit status is 2.

The output and reject files never overwrite the input (also through other
paths to it), and are written under a temporary name and renamed into
place at the end, so a failed run leaves no half-written file.

Options:
  --sheet NAME|N|all|A,B  one sheet (default: the first), every sheet, or a
                        list of names / positions; several sheets must have
                        the same columns, their rows follow each other
  --sheet-column NAME   with several sheets: add a first column NAME holding
                        each row's sheet name
  --header-row auto|N|none, --header-rows N, --data-start N, --range B3:F200,
  --merged keep|fill, --skip-hidden, --xls-codepage N, --lang LANG,
  --max-cells N, --max-memory SIZE, --password-env VAR
                        as for `hoppin inspect`
  --to NAME             output encoding (default utf-8): utf-8, utf-8-bom,
                        cp932, euc-jp, gbk, gb18030, big5, cp949, utf-16le,
                        windows-1250, windows-1252, iso-8859-2 ...
  --out-delimiter D     comma (default), tab, semicolon, pipe or one character
  --reject FILE         write rejected rows here
  --cp932-compat        when writing cp932, replace 〜 − ‖ — ¢ £ ¬ ¦ with the
                        look-alikes Windows uses
  --crlf                end lines with CRLF
";

struct Args {
    input: String,
    output: String,
    options: ExcelOptions,
    /// Several sheets, read one after another.
    sheets: Option<SheetSelection>,
    sheet_column: Option<String>,
    /// Write an `.xlsx` workbook instead of CSV (from the output's extension).
    xlsx: bool,
    to: TextEncoding,
    delimiter: u8,
    reject: Option<PathBuf>,
    cp932_compat: bool,
    crlf: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut options = default_options();
    let (mut sheets, mut sheet_column) = (None, None);
    let mut files = Vec::new();
    let (mut to, mut delimiter, mut reject) = (TextEncoding::Utf8, b',', None);
    let (mut cp932, mut crlf, mut csv_only) = (false, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--to" => {
                csv_only = true;
                to = value()?
                    .parse::<TextEncoding>()
                    .map_err(|e| e.to_string())?
            }
            "--out-delimiter" => {
                csv_only = true;
                delimiter = match value()?.as_str() {
                    "comma" | "," => b',',
                    "tab" | "\\t" => b'\t',
                    "semicolon" | ";" => b';',
                    "pipe" | "|" => b'|',
                    s if s.len() == 1 => s.as_bytes()[0],
                    s => return Err(format!("--out-delimiter: one ASCII character, not {s}")),
                }
            }
            "--reject" => reject = Some(PathBuf::from(value()?)),
            "--cp932-compat" => (cp932, csv_only) = (true, true),
            "--skip-hidden" => options.skip_hidden = true,
            "--sheet" => {
                let v = value()?;
                match v.parse::<SheetSelection>()? {
                    SheetSelection::List(mut l) if l.len() == 1 => options.sheet = l.pop(),
                    sel => sheets = Some(sel),
                }
            }
            "--sheet-column" => sheet_column = Some(value()?),
            "--crlf" => (crlf, csv_only) = (true, true),
            "--password-env" => {
                options.password = Some(password_from(&value()?, |v| std::env::var(v).ok())?);
            }
            s if s.starts_with('-') && s.len() > 1 => {
                let v = value()?;
                if !parse_excel_option(s, &v, &mut options)? {
                    return Err(format!(
                        "{s} is not an option for spreadsheets (see `hoppin convert --help`)"
                    ));
                }
            }
            _ => files.push(a.clone()),
        }
    }
    let [input, output] = <[String; 2]>::try_from(files)
        .map_err(|_| "give one input and one output file (see `hoppin convert --help`)")?;
    let mut outs: Vec<&Path> = vec![Path::new(&output)];
    if let Some(r) = &reject {
        outs.push(r.as_path());
    }
    check_paths(&[Path::new(&input)], &outs).map_err(|e| e.to_string())?;
    if sheet_column.is_some() && sheets.is_none() {
        return Err("--sheet-column needs several sheets (--sheet all, or --sheet A,B)".into());
    }
    let xlsx = matches!(
        crate::excel_cmd::output_kind(&output)?,
        crate::excel_cmd::OutputKind::Xlsx
    );
    if xlsx && csv_only {
        return Err(
            "--to, --out-delimiter, --cp932-compat and --crlf are for CSV output, not .xlsx".into(),
        );
    }
    Ok(Args {
        xlsx,
        input,
        output,
        options,
        sheets,
        sheet_column,
        to,
        delimiter,
        reject,
        cp932_compat: cp932,
        crlf,
    })
}

/// The buffer one CSV record is serialized into.
#[derive(Default, Clone)]
struct SharedBuf(Rc<RefCell<Vec<u8>>>);

impl Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One CSV line in the output encoding, or why it can't be written.
struct LineEncoder {
    writer: csv::Writer<SharedBuf>,
    buf: SharedBuf,
    to: TextEncoding,
    compat: bool,
}

impl LineEncoder {
    fn new(a: &Args) -> LineEncoder {
        let terminator = if a.crlf {
            csv::Terminator::CRLF
        } else {
            csv::Terminator::Any(b'\n')
        };
        let buf = SharedBuf::default();
        LineEncoder {
            buf: buf.clone(),
            writer: csv::WriterBuilder::new()
                .delimiter(a.delimiter)
                .terminator(terminator)
                .flexible(true)
                .from_writer(buf),
            to: a.to,
            compat: a.cp932_compat && a.to == TextEncoding::ShiftJis,
        }
    }

    fn encode(&mut self, fields: &[String]) -> Result<Result<Vec<u8>, String>, String> {
        self.writer
            .write_record(fields)
            .and_then(|_| self.writer.flush().map_err(Into::into))
            .map_err(|e| e.to_string())?;
        let buf = std::mem::take(&mut *self.buf.0.borrow_mut());
        let text = String::from_utf8(buf).map_err(|e| e.to_string())?;
        let text = if self.compat {
            cp932_compat(&text).into_owned()
        } else {
            text
        };
        Ok(match encode_strict(&text, self.to) {
            Ok(mut bytes) => {
                bytes.drain(..self.to.bom().len());
                Ok(bytes)
            }
            Err(e) => {
                let col = fields
                    .iter()
                    .position(|f| f.contains(e.ch))
                    .map_or(0, |i| i + 1);
                Err(format!(
                    "field {col}: `{}` (U+{:04X}) cannot be written in {}",
                    e.ch, e.ch as u32, self.to
                ))
            }
        })
    }
}

/// Where the rows go.
enum Out {
    Csv(OutputFile),
    Xlsx(Box<XlsxSink>),
}

/// Returns the exit status.
pub fn run_convert(args: &[String]) -> Result<u8, String> {
    let a = parse_args(args)?;
    let input = a.input.clone();
    let opened = match &a.sheets {
        Some(sel) => {
            ExcelSource::open_sheets(&input, a.options.clone(), sel, a.sheet_column.clone())
        }
        None => ExcelSource::open(&input, a.options.clone()),
    };
    let mut src = opened.map_err(|e| format!("{input}: {e}"))?;
    let out_err = |e: std::io::Error| format!("{}: {e}", a.output);
    let mut out = if a.xlsx {
        // One sheet keeps its name; several sheets go into one `Sheet1`.
        let options = XlsxOptions {
            sheet_name: match src.sheets() {
                [one] => Some(one.clone()),
                _ => None,
            },
            lang: a.options.lang,
        };
        Out::Xlsx(Box::new(
            XlsxSink::create_with(&a.output, options).map_err(|e| e.to_string())?,
        ))
    } else {
        Out::Csv(OutputFile::create(Path::new(&a.output)).map_err(out_err)?)
    };
    let mut rejects = match &a.reject {
        Some(p) => {
            let f = OutputFile::create(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut w = csv::WriterBuilder::new().flexible(true).from_writer(f);
            w.write_record(["row", "reason", "cells..."])
                .map_err(|e| e.to_string())?;
            Some(w)
        }
        None => None,
    };
    let mut enc = LineEncoder::new(&a);
    match &mut out {
        Out::Csv(f) => {
            f.write_all(a.to.bom()).map_err(out_err)?;
            let headers: Vec<String> = src.schema().names().map(str::to_string).collect();
            match enc.encode(&headers)? {
                Ok(bytes) => f.write_all(&bytes).map_err(out_err)?,
                Err(reason) => return Err(format!("{input}: header: {reason}")),
            }
        }
        Out::Xlsx(sink) => sink.begin(src.schema()).map_err(|e| e.to_string())?,
    }
    let (mut written, mut rejected) = (0u64, 0u64);
    while let Some(item) = src.next_item().map_err(|e| e.to_string())? {
        let (row, reason, raw) = match item {
            Item::Row(r) => {
                let refused = match &mut out {
                    Out::Csv(f) => {
                        let fields: Vec<String> =
                            r.values.iter().map(ToString::to_string).collect();
                        match enc.encode(&fields)? {
                            Ok(bytes) => {
                                f.write_all(&bytes).map_err(out_err)?;
                                None
                            }
                            Err(reason) => Some(reason),
                        }
                    }
                    Out::Xlsx(sink) => sink.write(&r).map_err(|e| e.to_string())?,
                };
                match refused {
                    None => {
                        written += 1;
                        continue;
                    }
                    Some(reason) => (
                        r.row,
                        reason,
                        r.values.iter().map(ToString::to_string).collect(),
                    ),
                }
            }
            Item::Rejected(r) => (r.location.row.unwrap_or(0), r.reason, r.raw),
        };
        rejected += 1;
        if let Some(w) = rejects.as_mut() {
            let mut rec = vec![row.to_string(), reason];
            rec.extend(raw);
            w.write_record(&rec).map_err(|e| e.to_string())?;
        }
    }
    match out {
        Out::Csv(f) => f.commit().map_err(out_err)?,
        Out::Xlsx(mut sink) => sink.finish().map_err(|e| e.to_string())?,
    }
    if let Some(w) = rejects {
        let f = w.into_inner().map_err(|e| e.to_string())?;
        f.commit().map_err(|e| e.to_string())?;
    }
    let info = src.reader().info();
    eprintln!(
        "{input} ({}, {}) -> {} ({}): {} rows written, {} rejected{}",
        info.format.name(),
        match src.sheets() {
            [one] => format!("sheet {one}"),
            many => format!("{} sheets", many.len()),
        },
        a.output,
        if a.xlsx {
            "xlsx".to_string()
        } else {
            a.to.to_string()
        },
        thousands(written),
        thousands(rejected),
        match (&a.reject, rejected) {
            (_, 0) => String::new(),
            (Some(p), _) => format!(" (see {})", p.display()),
            (None, _) => " (use --reject FILE to keep them)".into(),
        }
    );
    Ok(if rejected > 0 { 2 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        format!("{}/../../fixtures/excel/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    fn run(input: &str, extra: &[&str]) -> (u8, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-{input}", std::process::id()));
        let out = dir.with_extension("csv");
        let mut args = vec![fixture(input), out.display().to_string()];
        args.extend(extra.iter().map(|s| s.to_string()));
        let code = run_convert(&args).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        (code, bytes)
    }

    #[test]
    fn report_to_utf8() {
        let (code, bytes) = run("report_layout.xlsx", &[]);
        assert_eq!(code, 0);
        let text = String::from_utf8(bytes).unwrap();
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some("伝票番号,日付,得意先名,数量,金額（税込）")
        );
        assert_eq!(
            lines.next(),
            Some("0001,2026-11-01,株式会社サンプル,3,1650")
        );
        assert_eq!(lines.next(), Some("0002,2026-11-02,髙橋商店,1,550.5"));
    }

    #[test]
    fn to_cp932_rejects_what_it_cannot_hold() {
        // ① and 髙 are in CP932, so nothing is rejected.
        let (code, bytes) = run("ja_basic.xlsx", &["--to", "cp932"]);
        assert_eq!(code, 0);
        let text = hoppin_encoding::decode_strict(&bytes, TextEncoding::ShiftJis).unwrap();
        assert!(text.contains("髙橋の﨑ラーメン①"), "{text}");
        assert!(text.contains("2019-05-01"), "{text}");
    }

    #[test]
    fn options() {
        let a = parse_args(&[
            "a.xlsx".into(),
            "b.csv".into(),
            "--sheet".into(),
            "2".into(),
            "--out-delimiter".into(),
            "tab".into(),
        ])
        .unwrap();
        assert_eq!(a.delimiter, b'\t');
        assert!(a.options.sheet.is_some());
        assert!(parse_args(&["a.xlsx".into()]).is_err());
        assert!(parse_args(&["a.xlsx".into(), "a.xlsx".into()]).is_err());
    }

    #[test]
    fn several_sheets_with_a_sheet_column() {
        let (code, out) = run(
            "monthly_sheets.xlsx",
            &["--sheet", "2026-10,2026-11", "--sheet-column", "月"],
        );
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "月,日付,商品,金額\n2026-10,2026-10-01,りんご,120\n2026-10,2026-10-31,みかん,80\n2026-11,2026-11-02,ぶどう,300.5\n"
        );
        assert!(
            parse_args(&[
                "a.xlsx".into(),
                "b.csv".into(),
                "--sheet-column".into(),
                "x".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn merged_layout_with_options() {
        let (code, out) = run(
            "merged_layout.xlsx",
            &["--header-rows", "2", "--merged", "fill", "--skip-hidden"],
        );
        assert_eq!(code, 0);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.starts_with("地域,支店,売上_数量,売上_金額,予算\n関東,東京,10,1000,1200\n"),
            "{out}"
        );
    }

    #[test]
    fn writes_xlsx() {
        let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-xlsx", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.xlsx").display().to_string();
        let code = run_convert(&[fixture("report_layout.xlsx"), out.clone()]).unwrap();
        assert_eq!(code, 0);
        let r = hoppin_excel::ExcelReader::open(&out, ExcelOptions::default()).unwrap();
        assert_eq!(r.headers()[0], "伝票番号");
        assert!(
            parse_args(&[
                fixture("report_layout.xlsx"),
                out,
                "--to".into(),
                "cp932".into()
            ])
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn never_overwrites_the_input() {
        let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-guard", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("book.xlsx");
        std::fs::copy(fixture("ja_basic.xlsx"), &input).unwrap();
        let before = std::fs::read(&input).unwrap();
        let s = |p: &Path| p.display().to_string();
        let alias = dir.join(".").join("book.xlsx");
        for args in [
            vec![s(&input), s(&alias)],
            vec![
                "--reject".into(),
                s(&alias),
                s(&input),
                s(&dir.join("o.csv")),
            ],
            vec![
                "--reject".into(),
                s(&dir.join("o.csv")),
                s(&input),
                s(&dir.join("o.csv")),
            ],
        ] {
            assert!(run_convert(&args).is_err(), "{args:?}");
        }
        assert_eq!(std::fs::read(&input).unwrap(), before);
        assert!(!dir.join("o.csv").exists());
    }
}
