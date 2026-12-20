//! Streaming, ordered, field-by-field comparison of two UTF-8 CSV files.

use std::path::{Path, PathBuf};

const MAX_DETAILS: usize = 20;
const MAX_DISPLAY_CHARS: usize = 200;
const HELP: &str = "\
hoppin compare-csv: compare two UTF-8 CSV outputs by parsed field values

Usage:
  hoppin compare-csv [--delimiter CHAR|tab] [--json] BEFORE AFTER

Both files must have a header and the same header names in the same order.
Rows and fields are compared as text in order, without type inference or
sorting. CSV quoting and embedded newlines are parsed. Empty quoted and
unquoted fields are equal. Output shows at most 20 differences; comparison
continues through both files. Values in reports may contain sensitive data.
Exit status: 0 equal, 2 different, 1 invalid input or I/O error.";

#[derive(Debug)]
struct Report {
    headers_match: bool,
    compared_rows: u64,
    differences: u64,
    details: Vec<serde_json::Value>,
}

impl Report {
    fn new() -> Self {
        Self {
            headers_match: true,
            compared_rows: 0,
            differences: 0,
            details: Vec::new(),
        }
    }

    fn difference(&mut self, make: impl FnOnce() -> serde_json::Value) {
        self.differences += 1;
        if self.details.len() < MAX_DETAILS {
            self.details.push(make());
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "equal": self.differences == 0, "headers_match": self.headers_match,
            "compared_rows": self.compared_rows, "differences": self.differences,
            "details": self.details, "details_truncated": self.differences > self.details.len() as u64,
        })
    }
}

/// Keep reports bounded without using the shortened value for comparison.
fn shown(value: &str) -> (String, bool) {
    let mut chars = value.chars();
    let text: String = chars.by_ref().take(MAX_DISPLAY_CHARS).collect();
    let truncated = chars.next().is_some();
    (text, truncated)
}

fn reader(path: &Path, delimiter: u8) -> Result<csv::Reader<std::fs::File>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(true)
        .flexible(false)
        .from_reader(f))
}

fn compare(before: &Path, after: &Path, delimiter: u8) -> Result<Report, String> {
    let mut a = reader(before, delimiter)?;
    let mut b = reader(after, delimiter)?;
    let headers_a = a
        .headers()
        .map_err(|e| format!("{}: {e}", before.display()))?
        .clone();
    let headers_b = b
        .headers()
        .map_err(|e| format!("{}: {e}", after.display()))?
        .clone();
    if headers_a.is_empty() || headers_b.is_empty() {
        return Err("both CSV files need a header row".into());
    }
    let mut report = Report::new();
    if headers_a != headers_b {
        report.headers_match = false;
        for i in 0..headers_a.len().max(headers_b.len()) {
            let left = headers_a.get(i);
            let right = headers_b.get(i);
            if left != right {
                report.difference(|| {
                    let (left, lt) = left.map_or((None, false), |s| { let (v,t) = shown(s); (Some(v),t) });
                    let (right, rt) = right.map_or((None, false), |s| { let (v,t) = shown(s); (Some(v),t) });
                    serde_json::json!({"kind":"header", "column":i + 1, "before":left, "after":right, "before_truncated":lt, "after_truncated":rt})
                });
            }
        }
        return Ok(report);
    }
    let mut row = 0u64;
    let mut left = csv::StringRecord::new();
    let mut right = csv::StringRecord::new();
    loop {
        let has_a = a
            .read_record(&mut left)
            .map_err(|e| format!("{}: {e}", before.display()))?;
        let has_b = b
            .read_record(&mut right)
            .map_err(|e| format!("{}: {e}", after.display()))?;
        if !has_a && !has_b {
            break;
        }
        row += 1;
        match (has_a, has_b) {
            (true, true) => {
                report.compared_rows += 1;
                for (i, (x, y)) in left.iter().zip(right.iter()).enumerate() {
                    if x != y {
                        report.difference(|| {
                            let (column, ct) = shown(headers_a.get(i).unwrap_or(""));
                            let (before, bt) = shown(x);
                            let (after, at) = shown(y);
                            serde_json::json!({"kind":"value", "row":row, "column":i + 1, "column_name":column, "column_name_truncated":ct, "before":before, "after":after, "before_truncated":bt, "after_truncated":at})
                        });
                    }
                }
            }
            (true, false) => {
                report.difference(|| serde_json::json!({"kind":"missing_after", "row":row}))
            }
            (false, true) => {
                report.difference(|| serde_json::json!({"kind":"missing_before", "row":row}))
            }
            (false, false) => unreachable!(),
        }
    }
    Ok(report)
}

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

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut delim = b',';
    let mut json = false;
    let mut files = Vec::<PathBuf>::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--json" => json = true,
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
    let report = compare(&files[0], &files[1], delim)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.json()).map_err(|e| e.to_string())?
        );
    } else if report.differences == 0 {
        println!("Equal: {} rows compared.", report.compared_rows);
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

    fn temp_files(a: &[u8], b: &[u8]) -> (PathBuf, PathBuf, PathBuf) {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "hoppin-compare-csv-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let a_path = dir.join("前.csv");
        let b_path = dir.join("後.csv");
        std::fs::write(&a_path, a).unwrap();
        std::fs::write(&b_path, b).unwrap();
        (dir, a_path, b_path)
    }

    #[test]
    fn compares_parsed_fields_including_multiline_and_quoted_empty() {
        let (dir, a, b) = temp_files(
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_cells_missing_rows_headers_and_limits_details() {
        let (dir, a, b) = temp_files(b"x,y\n1,a\n2,b\n", b"x,y\n1,z\n");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn supports_tsv_and_compares_values_as_exact_text() {
        let (dir, a, b) = temp_files(b"x\ty\n1\t2.0\n", b"x\ty\n1\t2\n");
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
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_bad_encoding_row_width_and_arguments() {
        let (dir, a, b) = temp_files(b"a,b\n1,2\n", b"a,b\n1\n");
        assert!(compare(&a, &b, b',').is_err());
        std::fs::write(&b, b"a,b\n1,\xff\n").unwrap();
        assert!(compare(&a, &b, b',').is_err());
        assert!(run(&["--delimiter".into(), "\"".into()]).is_err());
        assert!(run(&["--unknown".into()]).is_err());
        assert_eq!(delimiter("tab").unwrap(), b'\t');
        std::fs::remove_dir_all(dir).unwrap();
    }
}
