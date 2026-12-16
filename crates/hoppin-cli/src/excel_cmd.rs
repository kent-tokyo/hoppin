//! `hoppin inspect` for Excel workbooks (and `.xls` files that are really
//! HTML, SpreadsheetML 2003 or CSV).

use std::path::Path;

use hoppin_encoding::LangHint;
use hoppin_excel::{ExcelOptions, Password, inspect};

use crate::csv_cmd::expand_patterns;

pub const HELP: &str = "\
hoppin inspect (Excel): show how Hoppin reads a worksheet

Usage:
  hoppin inspect [options] <files...>

Used for .xlsx, .xlsm, .xlsb, .xls and .ods files. Prints the real file
format (an .xls file may be HTML, SpreadsheetML 2003 or CSV inside), the
sheets, the header row Hoppin chose, row counts, error cells and the
inferred type of each column. Dates written with Japanese era, Chinese or
Korean number formats are read as dates.

Options:
  --sheet NAME|N        sheet name, or 1-based index (default: the first sheet)
  --header-row auto|N|none
                        header row: found automatically below title rows
                        (default), a 1-based row number, or no header
  --xls-codepage N      code page of an old .xls file whose text comes out
                        garbled (932 Japanese, 936 Simplified Chinese,
                        949 Korean, 950 Traditional Chinese)
  --lang LANG           expected language of HTML / CSV files saved as .xls:
                        ja, zh-Hans, zh-Hant, ko
  --max-cells N         stop with an error after N non-empty cells
  --password-env VAR    read the password of an encrypted .xlsx / .xlsb from
                        the environment variable VAR (never on the command line)
  --allow-no-match      a pattern that matches no file is not an error
  --json                print JSON (one object per file, in an array)
";

const EXTENSIONS: [&str; 7] = ["xlsx", "xlsm", "xltx", "xltm", "xlsb", "xls", "ods"];
const EXCEL_OPTIONS: [&str; 4] = [
    "--sheet",
    "--header-row",
    "--xls-codepage",
    "--password-env",
];
const VALUE_OPTIONS: [&str; 6] = [
    "--password-env",
    "--sheet",
    "--header-row",
    "--xls-codepage",
    "--lang",
    "--max-cells",
];

fn is_excel_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Whether `hoppin inspect` was called for spreadsheets: an Excel option is
/// given, or the files (or patterns) have spreadsheet extensions.
pub fn wants(args: &[String]) -> bool {
    if args.iter().any(|a| EXCEL_OPTIONS.contains(&a.as_str())) {
        return true;
    }
    let files = positional(args);
    !files.is_empty() && files.iter().all(|f| is_excel_name(f))
}

/// Whether `hoppin convert` was called with a spreadsheet as input.
pub fn wants_convert(args: &[String]) -> bool {
    args.iter().any(|a| EXCEL_OPTIONS.contains(&a.as_str()))
        || positional(args).first().is_some_and(|f| is_excel_name(f))
}

/// Arguments that are not options or option values, as far as this
/// command's options go.
fn positional(args: &[String]) -> Vec<&String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if a.starts_with("--") {
            skip =
                VALUE_OPTIONS.contains(&a.as_str()) || !a.contains('=') && is_csv_value_option(a);
        } else {
            out.push(a);
        }
    }
    out
}

/// CSV options that take a value, so that their values aren't taken for files.
fn is_csv_value_option(a: &str) -> bool {
    matches!(
        a,
        "--encoding"
            | "--delimiter"
            | "--header"
            | "--null"
            | "--to"
            | "--out-delimiter"
            | "--reject"
    )
}

struct Args {
    files: Vec<String>,
    options: ExcelOptions,
    json: bool,
    allow_no_match: bool,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        files: Vec::new(),
        options: ExcelOptions::default(),
        json: false,
        allow_no_match: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--password-env" => {
                let var = value()?;
                out.options.password = Some(password_from(&var, |v| std::env::var(v).ok())?);
            }
            "--json" => out.json = true,
            "--allow-no-match" => out.allow_no_match = true,
            s if s.starts_with('-') && s.len() > 1 && is_excel_value_option(s) => {
                parse_excel_option(s, &value()?, &mut out.options)?;
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!(
                    "{s} is not an option for spreadsheets (see `hoppin inspect --help`)"
                ));
            }
            _ => out.files.push(a.clone()),
        }
    }
    Ok(out)
}

fn is_excel_value_option(name: &str) -> bool {
    matches!(
        name,
        "--sheet" | "--header-row" | "--xls-codepage" | "--lang" | "--max-cells"
    )
}

/// Applies one read option that takes a value. Returns `false` for a name
/// that is not one of them.
pub(crate) fn parse_excel_option(
    name: &str,
    v: &str,
    options: &mut ExcelOptions,
) -> Result<bool, String> {
    let number = |what: &str| format!("{name}: not a number: {what}");
    match name {
        "--sheet" => options.sheet = Some(v.parse()?),
        "--header-row" => options.header = v.parse()?,
        "--xls-codepage" => options.xls_codepage = Some(v.parse().map_err(|_| number(v))?),
        "--lang" => options.lang = Some(v.parse::<LangHint>()?),
        "--max-cells" => options.max_cells = Some(v.parse().map_err(|_| number(v))?),
        _ => return Ok(false),
    }
    Ok(true)
}

/// The password held by the environment variable `var`.
pub(crate) fn password_from(
    var: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Password, String> {
    env(var)
        .map(Password)
        .ok_or_else(|| format!("--password-env: environment variable {var} is not set"))
}

/// Returns the exit status.
pub fn run_inspect(args: &[String]) -> Result<u8, String> {
    let mut a = parse_args(args)?;
    if a.files.is_empty() {
        return Err("no input file (see `hoppin inspect --help`)".into());
    }
    a.files = expand_patterns(&a.files, a.allow_no_match)?;
    let mut reports = Vec::new();
    for (i, f) in a.files.iter().enumerate() {
        let report = inspect(Path::new(f), a.options.clone()).map_err(|e| format!("{f}: {e}"))?;
        if a.json {
            reports.push(report);
        } else {
            if i > 0 {
                println!();
            }
            print!("{}", report.to_text());
        }
    }
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn dispatch() {
        assert!(wants(&args("売上_202611.xlsx")));
        assert!(wants(&args("data/*.XLS --json")));
        assert!(wants(&args("--sheet 2 export.html")));
        assert!(!wants(&args("a.csv")));
        assert!(!wants(&args("a.csv b.xlsx")));
        assert!(!wants(&args("--encoding cp932 a.tsv")));
        assert!(!wants(&args("--help")));
    }

    #[test]
    fn options() {
        let a = parse_args(&args(
            "--sheet 11月 --header-row 4 --xls-codepage 932 a.xls",
        ))
        .unwrap();
        assert_eq!(a.files, ["a.xls"]);
        assert_eq!(a.options.xls_codepage, Some(932));
        assert!(parse_args(&args("--delimiter tab a.xlsx")).is_err());
    }

    #[test]
    fn password_from_environment() {
        let env = |v: &str| (v == "PW").then(|| "hoppin".to_string());
        assert_eq!(password_from("PW", env), Ok(Password("hoppin".into())));
        let err = password_from("NOPE", env).unwrap_err();
        assert!(err.contains("NOPE"), "{err}");
        assert!(wants(&args("--password-env PW book.bin")));
    }

    #[test]
    fn inspects_a_fixture() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/excel/report_layout.xlsx"
        );
        assert_eq!(run_inspect(&[path.to_string()]), Ok(0));
    }
}
