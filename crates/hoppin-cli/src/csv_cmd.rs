//! `hoppin inspect` and `hoppin convert`: CSV files in any CJK encoding.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use hoppin_csv::write::{ConvertOptions, convert};
use hoppin_csv::{CsvOptions, CsvReader, HeaderMode, inspect};
use hoppin_encoding::{LangHint, TextEncoding};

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
                        cp949 (euc-kr)
  --lang LANG           expected language for auto-detection:
                        ja, zh-Hans, zh-Hant, ko
  --delimiter D         auto (default), comma, tab, semicolon, pipe or one character
  --header MODE         auto (default), yes, no
  --null VALUE          treat VALUE as NULL (repeatable; default: empty, NULL, null, \\N)
  --normalize-width     full-width ASCII to half-width, half-width katakana to
                        full-width (ＡＢＣ１ → ABC1, ｶﾞｲﾄﾞ → ガイド)

Inspect options:
  --json                print JSON (one object per file, in an array)
  --fail-on-invalid     exit with status 2 if any row is invalid or looks like mojibake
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
    files: Vec<String>,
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
            "--json" if !convert => c.json = true,
            "--fail-on-invalid" if !convert => c.fail_on_invalid = true,
            "--to" if convert => c.to = Some(value(a)?.parse().map_err(|e| format!("{e}"))?),
            "--out-delimiter" if convert => c.out_delimiter = parse_delimiter(&value(a)?)?,
            "--reject" if convert => c.reject = Some(PathBuf::from(value(a)?)),
            "--cp932-compat" if convert => c.cp932_compat = true,
            "--crlf" if convert => c.crlf = true,
            s if s.starts_with("--") => return Err(format!("unknown option `{s}`")),
            _ => c.files.push(a.clone()),
        }
    }
    Ok(c)
}

/// Returns the exit status.
pub fn run_inspect(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{INSPECT_HELP}");
        return Ok(0);
    }
    let c = parse_args(args, false)?;
    if c.files.is_empty() {
        return Err("no input file (see `hoppin inspect --help`)".into());
    }
    let mut reports = Vec::new();
    let mut problems = false;
    for (i, f) in c.files.iter().enumerate() {
        let report = inspect(Path::new(f), c.options.clone()).map_err(|e| format!("{f}: {e}"))?;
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
        print!("{CONVERT_HELP}");
        return Ok(0);
    }
    let c = parse_args(args, true)?;
    let [input, output] = c.files.as_slice() else {
        return Err("give one input and one output file (see `hoppin convert --help`)".into());
    };
    if Path::new(input) == Path::new(output) {
        return Err("input and output must be different files".into());
    }
    let mut reader =
        CsvReader::open(input, c.options.clone()).map_err(|e| format!("{input}: {e}"))?;
    let mut out = BufWriter::new(File::create(output).map_err(|e| format!("{output}: {e}"))?);
    let mut reject_file = match &c.reject {
        Some(p) => Some(BufWriter::new(
            File::create(p).map_err(|e| format!("{}: {e}", p.display()))?,
        )),
        None => None,
    };
    let options = ConvertOptions {
        encoding: c.to.unwrap_or(TextEncoding::Utf8),
        delimiter: c.out_delimiter.unwrap_or(b','),
        cp932_compat: c.cp932_compat,
        crlf: c.crlf,
    };
    let summary = convert(
        &mut reader,
        &mut out,
        reject_file.as_mut().map(|w| w as &mut dyn Write),
        &options,
    )
    .map_err(|e| format!("{input}: {e}"))?;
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
    }

    #[test]
    fn rejects_bad_options() {
        assert!(parse_args(&args(&["--encoding", "latin1"]), false).is_err());
        assert!(parse_args(&args(&["--to", "utf-8"]), false).is_err());
        assert!(parse_args(&args(&["--header", "maybe"]), false).is_err());
        assert!(parse_args(&args(&["--delimiter", "ab"]), false).is_err());
    }
}
