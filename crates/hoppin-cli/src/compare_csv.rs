//! Command line interface for streaming CSV comparison.

#[cfg(test)]
use hoppin_csv::compare::MAX_DETAILS;
use hoppin_csv::compare::{
    ColumnNull, ComparePolicy, Options, compare_keyed_sorted_with_options_policy,
    compare_keyed_with_options_policy, compare_with_options_policy,
};
#[cfg(test)]
use hoppin_csv::compare::{compare, compare_keyed, compare_keyed_sorted};
use std::path::PathBuf;

const HELP: &str = "\
hoppin compare-csv: compare two CSV outputs by parsed field values

Usage:
  hoppin compare-csv [--delimiter CHAR|tab] [--key COLUMN]... [--sorted] [--numeric COLUMN]... [--null-token VALUE] [--null-column COLUMN BEFORE AFTER]... [--before-encoding NAME] [--after-encoding NAME] [--required-column COLUMN]... [--ignore-column COLUMN]... [--min-rows N] [--no-temp-data] [--max-details N] [--strict-numeric] [--summary-only] [--json] BEFORE AFTER

Both files must have a header and the same header names in the same order.
Rows and fields are compared as text in order, without type inference or
sorting. With --key, rows are matched by one or more named columns using a
disk-backed index; --sorted uses a streaming merge for sorted keys. Empty keys
are errors. JSON reports duplicate keys in keyed modes. CSV quoting
and embedded newlines are parsed. Empty quoted and
unquoted fields are equal. Output shows at most 20 differences; comparison
continues through both files. Values in reports may contain sensitive data;
--summary-only omits difference details and their keys and values.
--strict-numeric rejects invalid values in columns named with --numeric.
--null-before-column and --null-after-column configure one-sided NULL markers;
--literal-column overrides the global NULL marker for both sides.
--required-column rejects empty or NULL values; --ignore-column is reported.
--no-temp-data rejects unsorted keyed comparisons; --min-rows checks both files.
Exit status: 0 equal, 2 different, 1 invalid input or I/O error.";

fn delimiter(value: &str) -> Result<u8, String> {
    if value == "tab" || value == "\\t" {
        return Ok(b'\t');
    }
    let bytes = value.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii() && !matches!(bytes[0], 0 | b'\r' | b'\n' | b'"') {
        Ok(bytes[0])
    } else {
        Err("delimiter must be one ASCII character (other than a quote or newline), or tab".into())
    }
}

/// The options of `hoppin compare-csv`.
struct CompareArgs<'a> {
    delim: u8,
    json: bool,
    keys: Vec<String>,
    numeric: Vec<String>,
    null_token: Option<&'a str>,
    column_nulls: Vec<ColumnNull>,
    before_encoding: Option<hoppin_encoding::TextEncoding>,
    after_encoding: Option<hoppin_encoding::TextEncoding>,
    sorted: bool,
    summary_only: bool,
    strict_numeric: bool,
    required_columns: Vec<String>,
    ignored_columns: Vec<String>,
    min_rows: Option<u64>,
    max_details: Option<usize>,
    files: Vec<PathBuf>,
}

/// `None` after printing the help.
fn parse_compare_args<'a>(args: &'a [String]) -> Result<Option<CompareArgs<'a>>, String> {
    let mut delim = b',';
    let mut json = false;
    let mut keys = Vec::new();
    let mut numeric = Vec::new();
    let mut null_token = None;
    let mut column_nulls = Vec::new();
    let mut before_encoding = None;
    let mut after_encoding = None;
    let mut sorted = false;
    let mut summary_only = false;
    let mut strict_numeric = false;
    let mut required_columns = Vec::new();
    let mut ignored_columns = Vec::new();
    let mut min_rows: Option<u64> = None;
    let mut max_details: Option<usize> = None;
    let mut no_temp_data = false;
    let mut files = Vec::<PathBuf>::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(None);
            }
            "--json" => json = true,
            "--numeric" => {
                i += 1;
                numeric.push(args.get(i).ok_or("--numeric needs a column name")?.clone());
            }
            "--null-token" => {
                i += 1;
                if null_token.is_some() {
                    return Err("--null-token may be specified only once".into());
                }
                null_token = Some(args.get(i).ok_or("--null-token needs a value")?.as_str());
            }
            "--null-column" => {
                let column = args
                    .get(i + 1)
                    .ok_or("--null-column needs a column and two tokens")?;
                let before = args
                    .get(i + 2)
                    .ok_or("--null-column needs a column and two tokens")?;
                let after = args
                    .get(i + 3)
                    .ok_or("--null-column needs a column and two tokens")?;
                if column.is_empty() {
                    return Err("--null-column needs a nonempty column name".into());
                }
                if column_nulls
                    .iter()
                    .any(|rule: &ColumnNull| rule.column == *column)
                {
                    return Err(format!("NULL rule for column {column:?} is repeated"));
                }
                column_nulls.push(ColumnNull {
                    column: column.clone(),
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                });
                i += 3;
            }
            "--literal-column" | "--null-before-column" | "--null-after-column" => {
                let mode = args[i].as_str();
                let column = args
                    .get(i + 1)
                    .ok_or("NULL column option needs a column name")?;
                if column.is_empty() {
                    return Err("NULL column option needs a nonempty name".into());
                }
                if column_nulls
                    .iter()
                    .any(|rule: &ColumnNull| rule.column == *column)
                {
                    return Err(format!("NULL rule for column {column:?} is repeated"));
                }
                let token = if mode == "--literal-column" {
                    None
                } else {
                    Some(
                        args.get(i + 2)
                            .ok_or("NULL column option needs a token")?
                            .clone(),
                    )
                };
                column_nulls.push(ColumnNull {
                    column: column.clone(),
                    before: if mode == "--null-before-column" {
                        token.clone()
                    } else {
                        None
                    },
                    after: if mode == "--null-after-column" {
                        token
                    } else {
                        None
                    },
                });
                i += if mode == "--literal-column" { 1 } else { 2 };
            }
            "--before-encoding" | "--after-encoding" => {
                let before = args[i] == "--before-encoding";
                i += 1;
                let value = args.get(i).ok_or("encoding option needs a name")?;
                let encoding = value
                    .parse::<hoppin_encoding::TextEncoding>()
                    .map_err(|e| e.to_string())?;
                let target = if before {
                    &mut before_encoding
                } else {
                    &mut after_encoding
                };
                if target.replace(encoding).is_some() {
                    return Err("each encoding option may be specified only once".into());
                }
            }
            "--required-column" | "--ignore-column" => {
                let required = args[i] == "--required-column";
                i += 1;
                let value = args.get(i).ok_or("column option needs a name")?;
                if value.is_empty() {
                    return Err("column option needs a nonempty name".into());
                }
                if required {
                    required_columns.push(value.clone());
                } else {
                    ignored_columns.push(value.clone());
                }
            }
            "--min-rows" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or("--min-rows needs a nonnegative integer")?;
                let parsed = value
                    .parse::<u64>()
                    .map_err(|_| "--min-rows needs a nonnegative integer")?;
                if min_rows.replace(parsed).is_some() {
                    return Err("--min-rows may be specified only once".into());
                }
            }
            "--max-details" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or("--max-details needs an integer from 0 to 20")?;
                let parsed = value
                    .parse::<usize>()
                    .map_err(|_| "--max-details needs an integer from 0 to 20")?;
                if parsed > hoppin_csv::compare::MAX_DETAILS {
                    return Err("--max-details needs an integer from 0 to 20".into());
                }
                if max_details.replace(parsed).is_some() {
                    return Err("--max-details may be specified only once".into());
                }
            }
            "--no-temp-data" => no_temp_data = true,
            "--sorted" => sorted = true,
            "--summary-only" => summary_only = true,
            "--strict-numeric" => strict_numeric = true,
            "--key" => {
                i += 1;
                let key = args.get(i).ok_or("--key needs a column name")?;
                if key.is_empty() {
                    return Err("--key needs a nonempty column name".into());
                }
                keys.push(key.clone());
            }
            "--delimiter" => {
                i += 1;
                delim = delimiter(args.get(i).ok_or("--delimiter needs a value")?)?;
            }
            "--" => {
                files.extend(args[i + 1..].iter().map(PathBuf::from));
                break;
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            file => files.push(PathBuf::from(file)),
        }
        i += 1;
    }
    if files.len() != 2 {
        return Err("give exactly two CSV files; see hoppin compare-csv --help".into());
    }
    if no_temp_data && !keys.is_empty() && !sorted {
        return Err("--no-temp-data requires --sorted when comparing by key".into());
    }
    if strict_numeric && numeric.is_empty() {
        return Err("--strict-numeric requires at least one --numeric column".into());
    }
    if sorted && keys.is_empty() {
        return Err("--sorted requires at least one --key".into());
    }
    Ok(Some(CompareArgs {
        delim,
        json,
        keys,
        numeric,
        null_token,
        column_nulls,
        before_encoding,
        after_encoding,
        sorted,
        summary_only,
        strict_numeric,
        required_columns,
        ignored_columns,
        min_rows,
        max_details,
        files,
    }))
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let Some(CompareArgs {
        delim,
        json,
        keys,
        numeric,
        null_token,
        column_nulls,
        before_encoding,
        after_encoding,
        sorted,
        summary_only,
        strict_numeric,
        required_columns,
        ignored_columns,
        min_rows,
        max_details,
        files,
    }) = parse_compare_args(args)?
    else {
        return Ok(0);
    };
    let options = Options {
        numeric: &numeric,
        null_token,
        report_duplicates: json,
    };
    let policy = ComparePolicy {
        before_encoding: before_encoding.unwrap_or(hoppin_encoding::TextEncoding::Utf8),
        after_encoding: after_encoding.unwrap_or(hoppin_encoding::TextEncoding::Utf8),
        strict_numeric,
        column_nulls,
        ignored_columns,
        required_columns,
    };
    let mut report = if sorted {
        compare_keyed_sorted_with_options_policy(
            &files[0], &files[1], delim, &keys, &options, &policy,
        )?
    } else if keys.is_empty() {
        compare_with_options_policy(&files[0], &files[1], delim, &options, &policy)?
    } else {
        compare_keyed_with_options_policy(&files[0], &files[1], delim, &keys, &options, &policy)?
    };
    if let Some(minimum) = min_rows
        && report.headers_match
        && (report.before_rows < minimum || report.after_rows < minimum)
    {
        return Err(format!(
            "minimum {minimum} rows required on each side; before={}, after={}",
            report.before_rows, report.after_rows
        ));
    }
    if summary_only {
        report.details.clear();
    } else if let Some(maximum) = max_details {
        report.details.truncate(maximum);
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.json()).map_err(|e| e.to_string())?
        );
    } else if report.differences == 0 {
        println!("Equal: {} rows compared.", report.compared_rows);
        if !report.ignored_columns.is_empty() {
            println!("Ignored columns: {}", report.ignored_columns.join(", "));
        }
    } else {
        println!(
            "Different: {} difference(s), {} rows compared{}.",
            report.differences,
            report.compared_rows,
            if report.headers_match {
                ""
            } else {
                "; headers differ, rows not compared"
            }
        );
        if !report.ignored_columns.is_empty() {
            println!("Ignored columns: {}", report.ignored_columns.join(", "));
        }
        for detail in &report.details {
            println!(
                "{}",
                serde_json::to_string(detail).map_err(|e| e.to_string())?
            );
        }
        if report.differences > report.details.len() as u64 {
            println!("Further details omitted.");
        }
    }
    Ok(if report.differences == 0 { 0 } else { 2 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_files(a: &[u8], b: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let a_path = dir.path().join("前.csv");
        let b_path = dir.path().join("後.csv");
        std::fs::write(&a_path, a).unwrap();
        std::fs::write(&b_path, b).unwrap();
        (dir, a_path, b_path)
    }

    #[test]
    fn sorted_comparison_merges_composite_keys_and_detects_all_invalid_order() {
        let (_dir, a, b) = temp_files(
            "id,region,value\n1,大阪,\"a,b\n二行\"\n2,東京,old\n4,東京,last\n".as_bytes(),
            "id,region,value\n1,大阪,\"a,b\n二行\"\n2,東京,new\n3,東京,added\n".as_bytes(),
        );
        let keys = vec!["id".into(), "region".into()];
        let report = compare_keyed_sorted(&a, &b, b',', &keys).unwrap();
        assert_eq!((report.compared_rows, report.differences), (2, 3));
        assert_eq!(
            report
                .details
                .iter()
                .map(|x| x["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["value", "missing_before", "missing_after"]
        );
        let indexed = compare_keyed(&a, &b, b',', &keys).unwrap();
        assert_eq!(
            (indexed.compared_rows, indexed.differences),
            (report.compared_rows, report.differences)
        );
        std::fs::write(&a, b"id,region,value\n1,a,x\n1,a,y\n").unwrap();
        assert!(
            compare_keyed_sorted(&a, &b, b',', &keys)
                .unwrap_err()
                .contains("duplicate key")
        );
        std::fs::write(&a, b"id,region,value\n2,a,x\n1,a,y\n").unwrap();
        assert!(
            compare_keyed_sorted(&a, &b, b',', &keys)
                .unwrap_err()
                .contains("out of order")
        );
        // Validate the remaining stream even after the other side reaches EOF.
        std::fs::write(&a, b"id,region,value\n1,a,x\n").unwrap();
        std::fs::write(&b, b"id,region,value\n1,a,x\n3,a,x\n2,a,x\n").unwrap();
        assert!(
            compare_keyed_sorted(&a, &b, b',', &keys)
                .unwrap_err()
                .contains("out of order")
        );
        std::fs::write(&a, b"id,region,value\n1,,x\n").unwrap();
        assert!(
            compare_keyed_sorted(&a, &b, b',', &keys)
                .unwrap_err()
                .contains("empty key")
        );
        assert!(
            run(&[
                "--sorted".into(),
                a.display().to_string(),
                b.display().to_string()
            ])
            .unwrap_err()
            .contains("--key")
        );
    }

    #[test]
    fn keyed_comparison_handles_order_composite_keys_and_multiline() {
        let (_dir, a, b) = temp_files(
            "id,region,value\n1,東京,\"a,b\n二行\"\n1,大阪,x\n2,大阪,old\n".as_bytes(),
            "id,region,value\n2,大阪,new\n1,大阪,x\n1,東京,\"a,b\n二行\"\n".as_bytes(),
        );
        let keys = vec!["id".into(), "region".into()];
        let report = compare_keyed(&a, &b, b',', &keys).unwrap();
        assert_eq!((report.compared_rows, report.differences), (3, 1));
        assert_eq!(report.details[0]["kind"], "value");
        assert_eq!(report.details[0]["key"], serde_json::json!(["2", "大阪"]));
        assert_eq!(report.details[0]["before"], "old");
        assert_eq!(report.details[0]["after"], "new");
    }

    #[test]
    fn keyed_comparison_rejects_duplicate_empty_and_ambiguous_keys() {
        let (_dir, a, b) = temp_files(b"id,v\n1,a\n1,b\n", b"id,v\n1,a\n");
        assert!(
            compare_keyed(&a, &b, b',', &["id".into()])
                .unwrap_err()
                .contains("duplicate key")
        );
        std::fs::write(&a, b"id,v\n,a\n").unwrap();
        assert!(
            compare_keyed(&a, &b, b',', &["id".into()])
                .unwrap_err()
                .contains("empty key")
        );
        std::fs::write(&a, b"id,id\n1,2\n").unwrap();
        std::fs::write(&b, b"id,id\n1,2\n").unwrap();
        assert!(
            compare_keyed(&a, &b, b',', &["id".into()])
                .unwrap_err()
                .contains("exactly once")
        );
    }

    #[test]
    fn keyed_comparison_reports_missing_rows_in_both_directions() {
        let (_dir, a, b) = temp_files(b"id,v\n1,a\n2,b\n", b"id,v\n2,b\n3,c\n");
        let report = compare_keyed(&a, &b, b',', &["id".into()]).unwrap();
        assert_eq!((report.compared_rows, report.differences), (1, 2));
        assert_eq!(report.details[0]["kind"], "missing_after");
        assert_eq!(report.details[1]["kind"], "missing_before");
        assert_eq!(
            run(&[
                "--key".into(),
                "id".into(),
                a.display().to_string(),
                b.display().to_string()
            ])
            .unwrap(),
            2
        );
    }

    #[test]
    fn compares_parsed_fields_including_multiline_and_quoted_empty() {
        let (_dir, a, b) = temp_files(
            "名前,備考\r\n東京,\"a,b\n二行\"\r\n大阪,\"\"\r\n".as_bytes(),
            "名前,備考\n\"東京\",\"a,b\n二行\"\n大阪,\n".as_bytes(),
        );
        let report = compare(&a, &b, b',').unwrap();
        assert_eq!((report.compared_rows, report.differences), (2, 0));
        assert_eq!(
            run(&[
                "--json".into(),
                a.display().to_string(),
                b.display().to_string()
            ])
            .unwrap(),
            0
        );
    }

    #[test]
    fn reports_cells_missing_rows_headers_and_limits_details() {
        let (_dir, a, b) = temp_files(b"x,y\n1,a\n2,b\n", b"x,y\n1,z\n");
        let report = compare(&a, &b, b',').unwrap();
        assert_eq!((report.compared_rows, report.differences), (1, 2));
        assert_eq!(report.details[0]["kind"], "value");
        assert_eq!(report.details[1]["kind"], "missing_after");
        assert_eq!(
            run(&[a.display().to_string(), b.display().to_string()]).unwrap(),
            2
        );
        std::fs::write(&b, b"y,x\n1,z\n").unwrap();
        let header = compare(&a, &b, b',').unwrap();
        assert!(!header.headers_match);
        assert_eq!(header.compared_rows, 0);
        assert_eq!(header.differences, 2);
        let mut f = std::fs::File::create(&b).unwrap();
        writeln!(f, "x,y").unwrap();
        for _ in 0..25 {
            writeln!(f, "long,{}", "a".repeat(250)).unwrap();
        }
        drop(f);
        let mut f = std::fs::File::create(&a).unwrap();
        writeln!(f, "x,y").unwrap();
        for _ in 0..25 {
            writeln!(f, "long,{}", "b".repeat(250)).unwrap();
        }
        drop(f);
        let report = compare(&a, &b, b',').unwrap();
        assert_eq!(report.differences, 25);
        assert_eq!(report.details.len(), MAX_DETAILS);
        assert_eq!(report.details[0]["before_truncated"], true);
        assert_eq!(report.json()["details_truncated"], true);
    }

    #[test]
    fn supports_tsv_and_compares_values_as_exact_text() {
        let (_dir, a, b) = temp_files(b"x\ty\n1\t2.0\n", b"x\ty\n1\t2\n");
        let report = compare(&a, &b, b'\t').unwrap();
        assert_eq!(report.differences, 1);
        assert_eq!(report.details[0]["column_name"], "y");
        assert_eq!(report.details[0]["before"], "2.0");
        assert_eq!(report.details[0]["after"], "2");
        assert_eq!(
            run(&[
                "--delimiter".into(),
                "tab".into(),
                a.display().to_string(),
                b.display().to_string()
            ])
            .unwrap(),
            2
        );
    }

    #[test]
    fn rejects_bad_encoding_row_width_and_arguments() {
        let (_dir, a, b) = temp_files(b"a,b\n1,2\n", b"a,b\n1\n");
        assert!(compare(&a, &b, b',').is_err());
        std::fs::write(&b, b"a,b\n1,\xff\n").unwrap();
        assert!(compare(&a, &b, b',').is_err());
        assert!(run(&["--delimiter".into(), "\"".into()]).is_err());
        assert!(run(&["--unknown".into()]).is_err());
        assert_eq!(delimiter("tab").unwrap(), b'\t');
    }
}
