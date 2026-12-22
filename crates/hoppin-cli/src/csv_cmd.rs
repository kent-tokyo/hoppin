//! `hoppin inspect` and `hoppin convert`: CSV files in any CJK encoding.

use std::io::Write;
use std::path::{Path, PathBuf};

use hoppin_core::data::{Item, RecordSink, RecordSource, Value};
use hoppin_core::output::OutputFile;
use hoppin_csv::record::CsvSource;
use hoppin_csv::write::{ConvertOptions, convert};
use hoppin_csv::{ColumnType, CsvOptions, CsvReader, HeaderMode, inspect_with_types};
use hoppin_encoding::{LangHint, TextEncoding};
use hoppin_excel::XlsxSink;

pub const INSPECT_HELP: &str = "\
hoppin inspect: show how Hoppin reads a CSV / TSV file

Usage:
  hoppin inspect [options] <files...>

Prints the encoding, delimiter, header, row and column counts, isolated
(invalid) rows, suspected mojibake, the period in the file name and the
inferred type of each column. Reads the whole file in constant memory.

Read options (also for `hoppin convert`):
  --encoding NAME       auto (default), utf-8, utf-8-bom, utf-16le, utf-16be,
                        cp932 (shift_jis), euc-jp, gbk, gb18030, big5,
                        cp949 (euc-kr), windows-1250 (cp1250, Hungarian,
                        Polish, Czech...), iso-8859-2 (latin2), windows-1252
                        (cp1252, latin1), iso-8859-15, windows-1251 (Cyrillic),
                        windows-1253 (Greek), windows-1254 (Turkish),
                        windows-1257 (Baltic)
  --lang LANG           expected language for auto-detection:
                        ja, zh-Hans, zh-Hant, ko, or a European language
                        such as hu, pl, cs, de, fr, ru, el, tr, lt
  --delimiter D         auto (default), comma, tab, semicolon, pipe or one character
  --header MODE         auto (default), yes, no
  --null VALUE          treat VALUE as NULL (repeatable; default: empty, NULL, null, \\N)
  --empty-is-text       an empty field is an empty string, not NULL
  --normalize-width     full-width ASCII to half-width, half-width katakana to
                        full-width (ＡＢＣ１ → ABC1, ｶﾞｲﾄﾞ → ガイド)

Files may be gzip-compressed (`.csv.gz`). A pattern such as `data/*.csv` is
expanded by Hoppin on every OS; a pattern that matches no file is an error
unless --allow-no-match is given.

Numbers in business formats are recognized and converted exactly (no
floating point): 1,234  (1,234)  ▲1,234  △1,234  ¥1,234  1234-
European formats (1.234,56, 16.12.2026) are read with --decimal,
--date-order or --locale (see below); Hungarian 2026.12.16. always is.

Inspect options:
  --type COL=TYPE       use TYPE for column COL instead of inferring it, and count
                        values that do not fit (repeatable or comma-separated;
                        string, integer, decimal, date, timestamp, boolean)
  --allow-no-match      a pattern that matches no file is not an error
  --json                print JSON (one object per file, in an array)
  --fail-on-invalid     exit with status 2 if any row is invalid or looks like mojibake

Excel files (.xlsx, .xlsm, .xlsb, .xls, .ods) have their own options:
  --sheet, --header-row, --xls-codepage, --max-cells (see below).
";

pub const CONVERT_HELP: &str = "\
hoppin convert: re-encode a CSV file (e.g. CP932 to UTF-8 for Snowflake)

Usage:
  hoppin convert [options] <input> <output>

Rows that are invalid, or that contain characters the output encoding cannot
hold, are never dropped silently: they are counted and written to the reject
file (UTF-8 CSV: line, reason, fields...) when --reject is given. The exit
status is 2 when any row was rejected.

Options:
  --to NAME             output encoding (default utf-8); same names as --encoding
  --out-delimiter D     output delimiter (default: comma)
  --reject FILE         write rejected rows here
  --cp932-compat        when writing cp932, replace 〜 − ‖ — ¢ £ ¬ ¦ with the
                        look-alikes Windows uses (～ － ∥ ― ￠ ￡ ￢ ￤)
  --crlf                end lines with CRLF (Windows / Excel)
  plus the read options of `hoppin inspect --help`

An output ending in .xlsx is written as an Excel workbook (one sheet, the
header as its first row). Plain numbers (1234, -0.5) become number cells
when Excel can hold them exactly (15 significant digits); codes with
leading zeros (0012), formatted amounts (1,234) and longer numbers stay
text, so nothing is changed. --all-text keeps every value as text.
--to, --out-delimiter, --cp932-compat and --crlf are for CSV output only.
Other spreadsheet outputs (.xls, .xlsb, .ods, ...) are refused.
";

#[derive(Default)]
struct Common {
    options: CsvOptions,
    nulls_given: bool,
    json: bool,
    fail_on_invalid: bool,
    to: Option<TextEncoding>,
    out_delimiter: Option<u8>,
    reject: Option<PathBuf>,
    cp932_compat: bool,
    crlf: bool,
    all_text: bool,
    allow_no_match: bool,
    types: Vec<(String, ColumnType)>,
    files: Vec<String>,
}

/// Expands `*`, `?` and `[...]` patterns (the shell does not on Windows).
/// A pattern without matches is an error unless `allow_no_match`.
pub fn expand_patterns(args: &[String], allow_no_match: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for a in args {
        if !a.contains(['*', '?', '[']) {
            out.push(a.clone());
            continue;
        }
        let mut matched: Vec<String> = glob::glob(a)
            .map_err(|e| format!("invalid pattern `{a}`: {e}"))?
            .filter_map(Result::ok)
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if matched.is_empty() && !allow_no_match {
            return Err(format!("pattern `{a}` matched no file"));
        }
        matched.sort();
        out.extend(matched);
    }
    Ok(out)
}

fn parse_delimiter(s: &str) -> Result<Option<u8>, String> {
    Ok(Some(match s {
        "auto" => return Ok(None),
        "comma" | "," => b',',
        "tab" | "\\t" | "\t" => b'\t',
        "semicolon" | ";" => b';',
        "pipe" | "|" => b'|',
        s if s.len() == 1 && s.is_ascii() => s.as_bytes()[0],
        _ => return Err(format!("invalid delimiter `{s}`")),
    }))
}

fn parse_args(args: &[String], convert: bool) -> Result<Common, String> {
    let mut c = Common::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "--encoding" => {
                let v = value(a)?;
                c.options.encoding = if v == "auto" {
                    None
                } else {
                    Some(v.parse().map_err(|e| format!("{e}"))?)
                };
            }
            "--lang" => c.options.lang = Some(value(a)?.parse::<LangHint>()?),
            s if crate::format_opts::is_format_option(s) => {
                crate::format_opts::apply(s, &value(a)?, &mut c.options.format)?;
            }
            "--delimiter" => c.options.delimiter = parse_delimiter(&value(a)?)?,
            "--header" => {
                c.options.header = match value(a)?.as_str() {
                    "auto" => HeaderMode::Auto,
                    "yes" | "true" => HeaderMode::Yes,
                    "no" | "false" => HeaderMode::No,
                    v => return Err(format!("--header must be auto, yes or no, not `{v}`")),
                }
            }
            "--null" => {
                let v = value(a)?;
                if !c.nulls_given {
                    c.options.null_values.clear();
                    c.nulls_given = true;
                }
                c.options.null_values.push(v);
            }
            "--normalize-width" => c.options.normalize_width = true,
            "--empty-is-text" => c.options.null_values.retain(|v| !v.is_empty()),
            "--type" if !convert => {
                for pair in value(a)?.split(',') {
                    let (col, ty) = pair
                        .rsplit_once('=')
                        .ok_or_else(|| format!("--type expects COL=TYPE, not `{pair}`"))?;
                    c.types.push((col.trim().to_string(), ty.trim().parse()?));
                }
            }
            "--json" if !convert => c.json = true,
            "--allow-no-match" if !convert => c.allow_no_match = true,
            "--fail-on-invalid" if !convert => c.fail_on_invalid = true,
            "--to" if convert => c.to = Some(value(a)?.parse().map_err(|e| format!("{e}"))?),
            "--out-delimiter" if convert => c.out_delimiter = parse_delimiter(&value(a)?)?,
            "--reject" if convert => c.reject = Some(PathBuf::from(value(a)?)),
            "--cp932-compat" if convert => c.cp932_compat = true,
            "--crlf" if convert => c.crlf = true,
            "--all-text" if convert => c.all_text = true,
            s if s.starts_with("--") => return Err(format!("unknown option `{s}`")),
            _ => c.files.push(a.clone()),
        }
    }
    Ok(c)
}

/// Returns the exit status.
pub fn run_inspect(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!(
            "{INSPECT_HELP}\nNumber and date formats (also for `hoppin db load`):\n{}\n{}",
            crate::format_opts::HELP,
            crate::excel_cmd::HELP
        );
        return Ok(0);
    }
    let mut c = parse_args(args, false)?;
    if c.files.is_empty() {
        return Err("no input file (see `hoppin inspect --help`)".into());
    }
    c.files = expand_patterns(&c.files, c.allow_no_match)?;
    let mut reports = Vec::new();
    let mut problems = false;
    for (i, f) in c.files.iter().enumerate() {
        let report = inspect_with_types(Path::new(f), c.options.clone(), &c.types)
            .map_err(|e| format!("{f}: {e}"))?;
        problems |= report.invalid_rows > 0 || report.mojibake_rows > 0;
        if c.json {
            reports.push(report);
        } else {
            if i > 0 {
                println!();
            }
            print!("{}", report.to_text());
        }
    }
    if c.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?
        );
    }
    Ok(if c.fail_on_invalid && problems { 2 } else { 0 })
}

/// Returns the exit status.
pub fn run_convert(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{CONVERT_HELP}\n{}", crate::excel_convert::HELP);
        return Ok(0);
    }
    let c = parse_args(args, true)?;
    let [input, output] = c.files.as_slice() else {
        return Err("give one input and one output file (see `hoppin convert --help`)".into());
    };
    let mut outputs = vec![Path::new(output)];
    if let Some(p) = &c.reject {
        outputs.push(p.as_path());
    }
    hoppin_core::output::check_paths(&[Path::new(input)], &outputs).map_err(|e| e.to_string())?;
    match crate::excel_cmd::output_kind(output)? {
        crate::excel_cmd::OutputKind::Xlsx => return csv_to_xlsx(&c, input, output),
        crate::excel_cmd::OutputKind::Text => {}
    }
    if c.all_text {
        return Err("--all-text is for .xlsx output".into());
    }
    let mut reader =
        CsvReader::open(input, c.options.clone()).map_err(|e| format!("{input}: {e}"))?;
    let mut out = OutputFile::create(output).map_err(|e| format!("{output}: {e}"))?;
    let mut reject_file = match &c.reject {
        Some(p) => Some(OutputFile::create(p).map_err(|e| format!("{}: {e}", p.display()))?),
        None => None,
    };
    let options = ConvertOptions {
        encoding: c.to.unwrap_or(TextEncoding::Utf8),
        delimiter: c.out_delimiter.unwrap_or(b','),
        cp932_compat: c.cp932_compat,
        crlf: c.crlf,
        ..ConvertOptions::default()
    };
    let summary = convert(
        &mut reader,
        &mut out,
        reject_file.as_mut().map(|w| w as &mut dyn Write),
        &options,
    )
    .map_err(|e| format!("{input}: {e}"))?;
    // Outputs replace their targets only once everything was written.
    out.commit().map_err(|e| format!("{output}: {e}"))?;
    if let (Some(w), Some(p)) = (reject_file, &c.reject) {
        w.commit().map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let d = reader.detection();
    eprintln!(
        "{input} ({}, {}) -> {output} ({}): {} rows written, {} rejected{}",
        d.encoding,
        d.reason,
        options.encoding,
        hoppin_csv::inspect::thousands(summary.written),
        hoppin_csv::inspect::thousands(summary.rejected),
        match (&c.reject, summary.rejected) {
            (_, 0) => String::new(),
            (Some(p), _) => format!(" (see {})", p.display()),
            (None, _) => " (use --reject FILE to keep them)".into(),
        }
    );
    Ok(if summary.rejected > 0 { 2 } else { 0 })
}

/// A CSV value as an .xlsx cell: a plain number Excel shows as written
/// (no leading zeros, no `+`, no thousands separators) becomes a number;
/// everything else stays text. The sink keeps numbers of more than 15
/// significant digits as text.
fn xlsx_value(v: Value, all_text: bool) -> Value {
    let Value::Text(t) = v else { return v };
    if all_text || !is_plain_number(&t) {
        return Value::Text(t);
    }
    Value::Decimal(t)
}

/// `0`, `-12`, `1234.50`, `0.5`; not `007`, `+1`, `1.`, `.5`, `-0`, `1e3`.
fn is_plain_number(t: &str) -> bool {
    let digits = t.strip_prefix('-').unwrap_or(t);
    let (int, frac) = match digits.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (digits, None),
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(int) || (int.len() > 1 && int.starts_with('0')) {
        return false;
    }
    if frac.is_some_and(|f| !all_digits(f)) {
        return false;
    }
    // `-0` and `-0.00` would lose their sign in a number cell.
    !(t.starts_with('-') && digits.bytes().all(|b| b == b'0' || b == b'.'))
}

/// `hoppin convert in.csv out.xlsx`. Returns the exit status.
fn csv_to_xlsx(c: &Common, input: &str, output: &str) -> Result<u8, String> {
    if c.to.is_some() || c.out_delimiter.is_some() || c.cp932_compat || c.crlf {
        return Err(
            "--to, --out-delimiter, --cp932-compat and --crlf are for CSV output, not .xlsx".into(),
        );
    }
    let reader = CsvReader::open(input, c.options.clone()).map_err(|e| format!("{input}: {e}"))?;
    let mut src = CsvSource::from_reader(reader, input);
    let mut sink = XlsxSink::create(output).map_err(|e| e.to_string())?;
    let mut rejects = match &c.reject {
        Some(p) => {
            let f = OutputFile::create(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut w = csv::WriterBuilder::new().flexible(true).from_writer(f);
            w.write_record(["line", "reason", "fields..."])
                .map_err(|e| e.to_string())?;
            Some(w)
        }
        None => None,
    };
    sink.begin(src.schema()).map_err(|e| e.to_string())?;
    let (mut written, mut rejected) = (0u64, 0u64);
    while let Some(item) = src.next_item().map_err(|e| e.to_string())? {
        let (line, reason, raw) = match item {
            Item::Row(mut r) => {
                r.values = std::mem::take(&mut r.values)
                    .into_iter()
                    .map(|v| xlsx_value(v, c.all_text))
                    .collect();
                match sink.write(&r).map_err(|e| e.to_string())? {
                    None => {
                        written += 1;
                        continue;
                    }
                    // Typing a value keeps its text, so the fields are as read.
                    Some(reason) => {
                        let raw = r.values.iter().map(ToString::to_string).collect();
                        (r.row, reason, raw)
                    }
                }
            }
            Item::Rejected(r) => (r.location.row.unwrap_or(0), r.reason, r.raw),
        };
        rejected += 1;
        if let Some(w) = rejects.as_mut() {
            let mut rec = vec![line.to_string(), reason];
            rec.extend(raw);
            w.write_record(&rec).map_err(|e| e.to_string())?;
        }
    }
    sink.finish().map_err(|e| e.to_string())?;
    if let Some(w) = rejects {
        let f = w.into_inner().map_err(|e| e.to_string())?;
        f.commit().map_err(|e| e.to_string())?;
    }
    let d = src.reader().detection();
    eprintln!(
        "{input} ({}, {}) -> {output} (xlsx): {} rows written, {} rejected{}",
        d.encoding,
        d.reason,
        hoppin_csv::inspect::thousands(written),
        hoppin_csv::inspect::thousands(rejected),
        match (&c.reject, rejected) {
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

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn parses_options() {
        let c = parse_args(
            &args(&[
                "--encoding",
                "sjis",
                "--lang",
                "ja",
                "--delimiter",
                "tab",
                "--null",
                "-",
                "a.csv",
            ]),
            false,
        )
        .unwrap();
        assert_eq!(c.options.encoding, Some(TextEncoding::ShiftJis));
        assert_eq!(c.options.lang, Some(LangHint::Ja));
        assert_eq!(c.options.delimiter, Some(b'\t'));
        assert_eq!(c.options.null_values, vec!["-".to_string()]);
        assert_eq!(c.files, vec!["a.csv".to_string()]);
        let c = parse_args(
            &args(&["--type", "金額=decimal,コード=string", "--empty-is-text"]),
            false,
        )
        .unwrap();
        assert_eq!(
            c.types,
            vec![
                ("金額".to_string(), ColumnType::Decimal),
                ("コード".to_string(), ColumnType::String)
            ]
        );
        assert!(!c.options.null_values.contains(&String::new()));
        assert!(parse_args(&args(&["--type", "金額"]), false).is_err());
        assert!(parse_args(&args(&["--type", "金額=money"]), false).is_err());
    }

    #[test]
    fn patterns() {
        let dir = std::env::temp_dir().join(format!("hoppin-glob-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["売上_202610.csv", "売上_202611.csv", "memo.txt"] {
            std::fs::write(dir.join(f), "a\n").unwrap();
        }
        let pat = dir.join("売上_*.csv").to_string_lossy().into_owned();
        let files = expand_patterns(&[pat], false).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("売上_202610.csv"));
        let none = dir.join("*.xlsx").to_string_lossy().into_owned();
        let err = expand_patterns(std::slice::from_ref(&none), false).unwrap_err();
        assert!(err.contains("matched no file"), "{err}");
        assert!(expand_patterns(&[none], true).unwrap().is_empty());
        assert_eq!(
            expand_patterns(&args(&["plain.csv"]), false).unwrap(),
            ["plain.csv"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_bad_options() {
        assert!(parse_args(&args(&["--encoding", "koi8-r"]), false).is_err());
        assert!(parse_args(&args(&["--to", "utf-8"]), false).is_err());
        assert!(parse_args(&args(&["--header", "maybe"]), false).is_err());
        assert!(parse_args(&args(&["--delimiter", "ab"]), false).is_err());
    }

    fn sandbox(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hoppin-convert-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const SALES: &str = "年月,店舗,金額\n202611,東京,1000\n202611,大阪,2000\n";

    fn convert_in(d: &Path, extra: &[&str]) -> Result<u8, String> {
        let mut a: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
        a.iter_mut()
            .for_each(|s| *s = s.replace("{d}", &d.display().to_string()));
        run_convert(&a)
    }

    #[test]
    fn reject_file_cannot_be_the_input() {
        let d = sandbox("reject-input");
        let input = d.join("sales_202611.csv");
        std::fs::write(&input, SALES).unwrap();
        for reject in [
            "{d}/sales_202611.csv",
            "{d}/./sales_202611.csv",
            "{d}/SALES_202611.CSV",
        ] {
            let err = convert_in(
                &d,
                &["--reject", reject, "{d}/sales_202611.csv", "{d}/out.csv"],
            )
            .unwrap_err();
            assert!(err.contains("is the input file"), "{err}");
            assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
        }
        assert!(!d.join("out.csv").exists());
    }

    #[test]
    fn output_cannot_be_the_input_or_the_reject_file() {
        let d = sandbox("out-input");
        let input = d.join("in.csv");
        std::fs::write(&input, SALES).unwrap();
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let err = convert_in(&d, &["{d}/in.csv", "{d}/sub/../in.csv"]).unwrap_err();
        assert!(err.contains("is the input file"), "{err}");
        let err = convert_in(
            &d,
            &["--reject", "{d}/out.csv", "{d}/in.csv", "{d}/out.csv"],
        )
        .unwrap_err();
        assert!(err.contains("same file"), "{err}");
        assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_input_is_detected() {
        let d = sandbox("symlink");
        let input = d.join("in.csv");
        std::fs::write(&input, SALES).unwrap();
        std::os::unix::fs::symlink(&input, d.join("link.csv")).unwrap();
        let err = convert_in(
            &d,
            &["--reject", "{d}/link.csv", "{d}/in.csv", "{d}/out.csv"],
        )
        .unwrap_err();
        assert!(err.contains("is the input file"), "{err}");
        assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
    }

    #[test]
    fn failed_convert_keeps_existing_output() {
        let d = sandbox("failed");
        std::fs::write(d.join("out.csv"), "previous").unwrap();
        // The input does not exist: nothing is replaced, no temp file is left.
        assert!(convert_in(&d, &["{d}/missing.csv", "{d}/out.csv"]).is_err());
        assert_eq!(
            std::fs::read_to_string(d.join("out.csv")).unwrap(),
            "previous"
        );
        // A successful run replaces it.
        std::fs::write(d.join("in.csv"), SALES).unwrap();
        assert_eq!(convert_in(&d, &["{d}/in.csv", "{d}/out.csv"]).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(d.join("out.csv")).unwrap(), SALES);
        assert_eq!(
            std::fs::read_dir(&d).unwrap().count(),
            2,
            "no temp files left"
        );
    }

    #[test]
    fn plain_numbers_for_xlsx() {
        for yes in ["0", "-12", "1234.50", "0.5", "12345678901234.567"] {
            assert!(is_plain_number(yes), "{yes}");
        }
        for no in [
            "007", "+1", "1.", ".5", "-0", "-0.00", "1e3", "1,234", "", "-", "１２", "0x10",
        ] {
            assert!(!is_plain_number(no), "{no}");
        }
    }

    /// The 0.1.2 review: `hoppin convert a.csv b.xlsx` succeeded but wrote
    /// CSV text into b.xlsx.
    #[test]
    fn csv_to_xlsx_writes_a_workbook() {
        let dir = std::env::temp_dir().join(format!("hoppin-csv2xlsx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("ja.csv");
        let body = "番号,店舗,金額,メモ\r\n0012,髙島屋,1234.50,\r\n0013,本店,-234,\"1,234\"\r\n\
             0014,支店,12345678901234.567,-0\r\n";
        std::fs::write(&csv, body).unwrap();
        let xlsx = dir.join("out.xlsx");
        let back = dir.join("back.csv");
        let p = |p: &std::path::Path| p.to_str().unwrap().to_string();
        assert_eq!(run_convert(&[p(&csv), p(&xlsx)]).unwrap(), 0);
        assert!(std::fs::read(&xlsx).unwrap().starts_with(b"PK\x03\x04"));
        assert_eq!(
            crate::excel_convert::run_convert(&[p(&xlsx), p(&back)]).unwrap(),
            0
        );
        assert_eq!(
            std::fs::read_to_string(&back)
                .unwrap()
                .replace("\r\n", "\n"),
            "番号,店舗,金額,メモ\n0012,髙島屋,1234.5,\n0013,本店,-234,\"1,234\"\n\
             0014,支店,12345678901234.567,-0\n"
        );
        // --all-text keeps 1234.50 as written.
        assert_eq!(
            run_convert(&["--all-text".into(), p(&csv), p(&xlsx)]).unwrap(),
            0
        );
        crate::excel_convert::run_convert(&[p(&xlsx), p(&back)]).unwrap();
        assert!(std::fs::read_to_string(&back).unwrap().contains("1234.50"));
        // Other spreadsheet formats and CSV-only options are refused.
        for bad in ["out.xls", "out.ods", "out.xlsb"] {
            let e = run_convert(&[p(&csv), p(&dir.join(bad))]).unwrap_err();
            assert!(e.contains(".xlsx only"), "{e}");
            assert!(!dir.join(bad).exists());
        }
        assert!(run_convert(&["--to".into(), "cp932".into(), p(&csv), p(&xlsx)]).is_err());
        assert!(run_convert(&["--all-text".into(), p(&csv), p(&back)]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
