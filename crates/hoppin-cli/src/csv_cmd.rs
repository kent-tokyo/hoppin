//! `hoppin inspect` and `hoppin convert`: CSV files in any CJK encoding.

use std::io::Write;
use std::path::{Path, PathBuf};

use hoppin_core::output::OutputFile;
use hoppin_csv::write::{ConvertOptions, convert};
use hoppin_csv::{ColumnType, CsvOptions, CsvReader, HeaderMode, inspect_with_types};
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
            s if s.starts_with("--") => return Err(format!("unknown option `{s}`")),
            _ => c.files.push(a.clone()),
        }
    }
    Ok(c)
}

/// Returns the exit status.
pub fn run_inspect(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{INSPECT_HELP}\n{}", crate::excel_cmd::HELP);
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
}
