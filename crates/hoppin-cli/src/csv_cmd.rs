//! `hoppin inspect` and `hoppin convert`: CSV files in any CJK encoding.

use std::io::Write;
use std::path::{Path, PathBuf};

use hoppin_core::data::{Item, RecordSink, RecordSource, Value};
use hoppin_core::output::OutputFile;
use hoppin_csv::mapping::History;
use hoppin_csv::record::CsvSource;
use hoppin_csv::structure::{StructureRules, StructuredReader, analyze};
use hoppin_csv::synth::SynthOptions;
use hoppin_csv::write::{ConvertOptions, convert, convert_structured};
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
  --structure           report the layout instead: title lines, header rows,
                        repeated headers, notes below the table, total rows
  --structure-out FILE  save how to read this layout, for `convert --structure`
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
  --structure auto|FILE read a report-style file by its layout: the header is
                        found below title lines, and title lines, repeated
                        headers and notes below the table are left out (counted,
                        and written to --reject). FILE is what `hoppin inspect
                        --structure-out` saved. Total rows are kept.
  --header-join TEXT    between the parts of a name over several header rows
                        (default _; with --structure)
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
    /// `inspect --structure`, or `convert --structure auto|FILE`.
    structure: Option<String>,
    structure_out: Option<PathBuf>,
    header_join: Option<String>,
}

/// Expands `*`, `?` and `[...]` patterns (the shell does not on Windows).
/// A pattern without matches is an error unless `allow_no_match`. A name that
/// is an existing file is taken as it is, brackets and all.
pub fn expand_patterns(args: &[String], allow_no_match: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for a in args {
        if !a.contains(['*', '?', '[']) || std::path::Path::new(a).is_file() {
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
            "--structure" if !convert => c.structure = Some("auto".into()),
            "--structure-out" if !convert => c.structure_out = Some(PathBuf::from(value(a)?)),
            "--structure" if convert => c.structure = Some(value(a)?),
            "--header-join" if convert => c.header_join = Some(value(a)?),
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
    if c.structure.is_some() || c.structure_out.is_some() {
        return inspect_structure(&c);
    }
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

const MAP_HELP: &str = "\
hoppin map-columns: propose which column of one CSV file goes to which column
of another

Usage:
  hoppin map-columns [options] <source.csv> <target.csv>

<target.csv> is a sample of the destination, or only its header line. Names
are compared with a Japanese / English / Chinese word list; types and the
shape of the first 1,000 values count when the target has rows. The score
(0 to 1) ranks candidates and is not a probability. Columns marked `check`
need a person. The input files are not changed.

Accepted pairs can be remembered:
  --history FILE      propose the pairs saved in FILE first
  --accept SRC=DST    this source column goes to this target column
                      (repeatable; saved to the history)
  --remember          also save the pairs not marked `check`
--accept and --remember need --history.

Options: --json, and the read options --encoding, --lang, --delimiter of
`hoppin inspect --help` (applied to both files).
";

/// `hoppin map-columns`.
pub fn run_map_columns(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{MAP_HELP}");
        return Ok(0);
    }
    let (mut history_path, mut accepted, mut remember) = (None, Vec::new(), false);
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--history" => history_path = Some(PathBuf::from(value()?)),
            "--accept" => {
                let v = value()?;
                let (source, target) = v
                    .split_once('=')
                    .ok_or_else(|| format!("--accept expects SRC=DST, not `{v}`"))?;
                accepted.push((source.to_string(), target.to_string()));
            }
            "--remember" => remember = true,
            _ => rest.push(a.clone()),
        }
    }
    if history_path.is_none() && (remember || !accepted.is_empty()) {
        return Err("--accept and --remember need --history".into());
    }
    let c = parse_args(&rest, false)?;
    let [source, target] = c.files.as_slice() else {
        return Err("give a source and a target file (see `hoppin map-columns --help`)".into());
    };
    let mut history = match &history_path {
        Some(path) => History::load(path).map_err(|e| format!("{}: {e}", path.display()))?,
        None => History::default(),
    };
    for (s, t) in &accepted {
        history.remember(s, t);
    }
    let (source, target) = (Path::new(source), Path::new(target));
    let proposals = hoppin_csv::mapping::propose(source, target, &c.options, &history)
        .map_err(|e| e.to_string())?;
    // A mistyped name would otherwise be saved and never match.
    for (s, t) in &accepted {
        if !proposals
            .iter()
            .any(|p| p.remembered && p.source == *s && p.target.as_deref() == Some(t))
        {
            return Err(format!(
                "--accept {s}={t}: give column names as they are in the two files, each target once"
            ));
        }
    }
    if let Some(path) = &history_path
        && (remember || !accepted.is_empty())
    {
        for p in proposals.iter().filter(|p| !p.review) {
            if let (true, Some(t)) = (remember, &p.target) {
                history.remember(&p.source, t);
            }
        }
        hoppin_core::output::check_paths(&[source, target], &[path.as_path()])
            .map_err(|e| e.to_string())?;
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut out = OutputFile::create(path).map_err(failed)?;
        history.write(&mut out).map_err(failed)?;
        out.commit().map_err(failed)?;
    }
    if c.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&proposals).map_err(|e| e.to_string())?
        );
        return Ok(0);
    }
    for p in &proposals {
        let others: Vec<String> = p
            .others
            .iter()
            .map(|(n, s)| format!("{n} {s:.2}"))
            .collect();
        println!(
            "{}  ->  {}  {:.2}{}{}{}",
            p.source,
            p.target.as_deref().unwrap_or("(none)"),
            p.score,
            if p.remembered { "  remembered" } else { "" },
            if p.review { "  check" } else { "" },
            if p.review && !others.is_empty() {
                format!("  (also: {})", others.join(", "))
            } else {
                String::new()
            }
        );
    }
    Ok(0)
}

const MUTATE_HELP: &str = "\
hoppin mutate: write a copy of a CSV file with known faults, to test whether
your checks catch them

Usage:
  hoppin mutate [options] <input.csv> <output.csv>

Each fault is on another row: a dropped row, a doubled row, a number raised
by one, a blanked value, a code that lost its leading zeros. The faults are
printed as JSON. The output is UTF-8; the input is not changed.

Options:
  --count N     number of faults (default 5)
  --seed N      the same seed gives the same faults (default 0)
  and --encoding, --lang, --delimiter, --header of `hoppin inspect --help`
";

/// `hoppin mutate`.
pub fn run_mutate(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{MUTATE_HELP}");
        return Ok(0);
    }
    let (mut count, mut seed, mut rest) = (5u64, 0u64, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--count" | "--seed" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                let v = v
                    .parse()
                    .map_err(|_| format!("{a}: `{v}` is not a number"))?;
                *(if a == "--count" {
                    &mut count
                } else {
                    &mut seed
                }) = v;
            }
            _ => rest.push(a.clone()),
        }
    }
    let c = parse_args(&rest, false)?;
    let [input, output] = c.files.as_slice() else {
        return Err("give one input and one output file (see `hoppin mutate --help`)".into());
    };
    hoppin_core::output::check_paths(&[Path::new(input)], &[Path::new(output)])
        .map_err(|e| e.to_string())?;
    let mut out = OutputFile::create(output).map_err(|e| format!("{output}: {e}"))?;
    let faults = hoppin_csv::mutate::mutate(Path::new(input), &c.options, &mut out, count, seed)
        .map_err(|e| format!("{input}: {e}"))?;
    out.commit().map_err(|e| format!("{output}: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&faults).map_err(|e| e.to_string())?
    );
    Ok(0)
}

const SYNTH_HELP: &str = "\
hoppin synth: write made-up rows shaped like a CSV file, for tests that must
not carry the real data

Usage:
  hoppin synth [options] <input.csv> <output.csv>

Each column is made on its own: numbers and dates inside the range seen, text
with the same length and punctuation but other letters and digits, empty
values about as often. Column names are copied, as are columns that only hold
true/false or yes/no. Links between columns are not kept. Check the output
before you share it: ranges and punctuation come from the real data.

Options:
  --rows N            rows to write (default: as many as the input)
  --seed N            the same seed gives the same rows (default 0)
  --keep-categories   copy the real values of columns that hold 20 or fewer
                      different values
  and --encoding, --lang, --delimiter, --header of `hoppin inspect --help`
";

/// `hoppin synth`.
pub fn run_synth(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{SYNTH_HELP}");
        return Ok(0);
    }
    let mut synth = SynthOptions::default();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rows" | "--seed" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                let v: u64 = v
                    .parse()
                    .map_err(|_| format!("{a}: `{v}` is not a number"))?;
                if a == "--rows" {
                    synth.rows = Some(v);
                } else {
                    synth.seed = v;
                }
            }
            "--keep-categories" => synth.keep_categories = true,
            _ => rest.push(a.clone()),
        }
    }
    let c = parse_args(&rest, false)?;
    let [input, output] = c.files.as_slice() else {
        return Err("give one input and one output file (see `hoppin synth --help`)".into());
    };
    hoppin_core::output::check_paths(&[Path::new(input)], &[Path::new(output)])
        .map_err(|e| e.to_string())?;
    let mut out = OutputFile::create(output).map_err(|e| format!("{output}: {e}"))?;
    let summary = hoppin_csv::synth::synthesize(Path::new(input), &c.options, &synth, &mut out)
        .map_err(|e| format!("{input}: {e}"))?;
    out.commit().map_err(|e| format!("{output}: {e}"))?;
    eprintln!("{output}: {} made-up rows", summary.rows);
    if summary.skipped > 0 {
        eprintln!(
            "{} invalid rows of the input were not used",
            summary.skipped
        );
    }
    if !summary.kept_values.is_empty() {
        eprintln!("real values are in: {}", summary.kept_values.join(", "));
    }
    Ok(0)
}

/// `hoppin inspect --structure`.
fn inspect_structure(c: &Common) -> Result<u8, String> {
    if !c.types.is_empty() {
        return Err("--type is not used with --structure".into());
    }
    if c.structure_out.is_some() && c.files.len() != 1 {
        return Err("--structure-out takes one input file".into());
    }
    let mut reports = Vec::new();
    let mut problems = false;
    for (i, f) in c.files.iter().enumerate() {
        let report = analyze(Path::new(f), c.options.clone()).map_err(|e| format!("{f}: {e}"))?;
        problems |= report.invalid.count > 0;
        if let Some(p) = &c.structure_out {
            hoppin_core::output::check_paths(&[Path::new(f)], &[p.as_path()])
                .map_err(|e| e.to_string())?;
            let json = serde_json::to_string_pretty(&report.rules).map_err(|e| e.to_string())?;
            let mut out = OutputFile::create(p).map_err(|e| format!("{}: {e}", p.display()))?;
            writeln!(out, "{json}").map_err(|e| format!("{}: {e}", p.display()))?;
            out.commit().map_err(|e| format!("{}: {e}", p.display()))?;
        }
        if c.json {
            reports.push(report);
        } else {
            if i > 0 {
                println!();
            }
            println!("File               {f}");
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

/// `hoppin convert --structure`.
fn convert_by_structure(c: &Common, source: &str, input: &str, output: &str) -> Result<u8, String> {
    let rules = match source {
        "auto" => None,
        file => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            Some(
                serde_json::from_str::<StructureRules>(&text)
                    .map_err(|e| format!("{file}: {e}"))?,
            )
        }
    };
    let mut reader = StructuredReader::open(Path::new(input), c.options.clone(), rules)
        .map_err(|e| format!("{input}: {e}"))?;
    if let Some(join) = &c.header_join {
        let mut rules = reader.rules().clone();
        rules.header_join.clone_from(join);
        reader = StructuredReader::open(Path::new(input), c.options.clone(), Some(rules))
            .map_err(|e| format!("{input}: {e}"))?;
    }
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
    let (summary, excluded) = convert_structured(
        &mut reader,
        &mut out,
        reject_file.as_mut().map(|w| w as &mut dyn Write),
        &options,
    )
    .map_err(|e| format!("{input}: {e}"))?;
    out.commit().map_err(|e| format!("{output}: {e}"))?;
    if let (Some(w), Some(p)) = (reject_file, &c.reject) {
        w.commit().map_err(|e| format!("{}: {e}", p.display()))?;
    }
    eprintln!(
        "{input} -> {output} ({}): {} rows written, {} rejected, {} lines outside the table left out{}",
        options.encoding,
        hoppin_csv::inspect::thousands(summary.written),
        hoppin_csv::inspect::thousands(summary.rejected),
        hoppin_csv::inspect::thousands(excluded),
        match &c.reject {
            Some(p) if summary.rejected + excluded > 0 => format!(" (see {})", p.display()),
            _ => String::new(),
        }
    );
    Ok(if summary.rejected > 0 { 2 } else { 0 })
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
        crate::excel_cmd::OutputKind::Xlsx if c.structure.is_some() => {
            return Err("--structure writes CSV output, not .xlsx".into());
        }
        crate::excel_cmd::OutputKind::Xlsx => return csv_to_xlsx(&c, input, output),
        crate::excel_cmd::OutputKind::Text => {}
    }
    if c.all_text {
        return Err("--all-text is for .xlsx output".into());
    }
    if let Some(source) = &c.structure {
        return convert_by_structure(&c, source, input, output);
    }
    if c.header_join.is_some() {
        return Err("--header-join needs --structure".into());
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
#[path = "../tests/unit/csv_cmd_tests.rs"]
mod tests;
