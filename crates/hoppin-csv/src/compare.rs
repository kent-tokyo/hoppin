//! Compare CSV records in order or by a disk-backed key.

use hoppin_encoding::{DecodeReader, ErrorMode, TextEncoding};
use std::io::Read;
use std::path::Path;

mod keyed;
mod rules;
mod sorted;
use keyed::{KeyedInputs, open_keyed};
pub use keyed::{
    compare_keyed, compare_keyed_with_options, compare_keyed_with_options_policy,
    compare_keyed_with_options_validated,
};
use rules::Rules;

pub use sorted::{
    compare_keyed_sorted, compare_keyed_sorted_with_options,
    compare_keyed_sorted_with_options_policy, compare_keyed_sorted_with_options_validated,
};

pub const MAX_DETAILS: usize = 20;
const MAX_DISPLAY_CHARS: usize = 200;

#[derive(Debug)]
pub struct Report {
    pub headers_match: bool,
    pub compared_rows: u64,
    pub before_rows: u64,
    pub after_rows: u64,
    pub differences: u64,
    pub details: Vec<serde_json::Value>,
    pub missing_before: u64,
    pub missing_after: u64,
    pub duplicate_before: u64,
    pub duplicate_after: u64,
    pub null_counts: Vec<serde_json::Value>,
    pub ignored_columns: Vec<String>,
}

impl Report {
    fn new() -> Self {
        Self {
            headers_match: true,
            compared_rows: 0,
            before_rows: 0,
            after_rows: 0,
            differences: 0,
            details: Vec::new(),
            missing_before: 0,
            missing_after: 0,
            duplicate_before: 0,
            duplicate_after: 0,
            null_counts: Vec::new(),
            ignored_columns: Vec::new(),
        }
    }

    fn difference(&mut self, make: impl FnOnce() -> serde_json::Value) {
        self.differences += 1;
        if self.details.len() < MAX_DETAILS {
            self.details.push(make());
        }
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "equal": self.differences == 0, "headers_match": self.headers_match,
            "compared_rows": self.compared_rows, "before_rows": self.headers_match.then_some(self.before_rows), "after_rows": self.headers_match.then_some(self.after_rows), "differences": self.differences,
            "missing_before": self.missing_before, "missing_after": self.missing_after,
            "duplicate_before": self.duplicate_before, "duplicate_after": self.duplicate_after,
            "null_counts": self.null_counts, "ignored_columns": self.ignored_columns,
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

type CsvReader = csv::Reader<Box<dyn std::io::Read>>;

fn reader(path: &Path, delimiter: u8, encoding: TextEncoding) -> Result<CsvReader, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut stream: Box<dyn Read> = Box::new(f);
    // Only Unicode BOMs are unambiguous when the declared encoding is Unicode.
    // Legacy byte sequences may happen to begin with the same bytes.
    if matches!(encoding, TextEncoding::Utf16Le | TextEncoding::Utf16Be) {
        let mut prefix = [0u8; 3];
        let mut used = 0;
        while used < prefix.len() {
            let n = stream
                .read(&mut prefix[used..])
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            used += n;
        }
        let bom = if prefix[..used].starts_with(&[0xEF, 0xBB, 0xBF]) {
            Some(TextEncoding::Utf8)
        } else if prefix[..used].starts_with(&[0xFF, 0xFE]) {
            Some(TextEncoding::Utf16Le)
        } else if prefix[..used].starts_with(&[0xFE, 0xFF]) {
            Some(TextEncoding::Utf16Be)
        } else {
            None
        };
        let expected = if encoding == TextEncoding::Utf8Bom {
            TextEncoding::Utf8
        } else {
            encoding
        };
        if bom.is_some_and(|bom| bom != expected) {
            return Err(format!(
                "{}: BOM conflicts with declared encoding",
                path.display()
            ));
        }
        stream = Box::new(std::io::Cursor::new(prefix[..used].to_vec()).chain(stream));
    }
    if !matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom) {
        stream = Box::new(DecodeReader::new(stream, encoding, ErrorMode::Strict));
    }
    Ok(csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(true)
        .flexible(false)
        .from_reader(stream))
}

#[derive(Default)]
pub struct Options<'a> {
    pub numeric: &'a [String],
    pub null_token: Option<&'a str>,
    pub report_duplicates: bool,
}

/// Per-column NULL representation in each input. Other columns keep the global token.
#[derive(Debug, Clone)]
pub struct ColumnNull {
    pub column: String,
    /// `None` means the before side has no NULL marker in this column.
    pub before: Option<String>,
    /// `None` means the after side has no NULL marker in this column.
    pub after: Option<String>,
}

/// Extra migration rules; the default keeps UTF-8 and existing NULL behavior.
#[derive(Debug, Clone)]
pub struct ComparePolicy {
    pub before_encoding: TextEncoding,
    pub after_encoding: TextEncoding,
    pub strict_numeric: bool,
    pub column_nulls: Vec<ColumnNull>,
    pub ignored_columns: Vec<String>,
    pub required_columns: Vec<String>,
}

impl Default for ComparePolicy {
    fn default() -> Self {
        Self {
            before_encoding: TextEncoding::Utf8,
            after_encoding: TextEncoding::Utf8,
            strict_numeric: false,
            column_nulls: Vec::new(),
            ignored_columns: Vec::new(),
            required_columns: Vec::new(),
        }
    }
}

pub fn compare(before: &Path, after: &Path, delimiter: u8) -> Result<Report, String> {
    compare_with_options(before, after, delimiter, &Options::default())
}

pub fn compare_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_with_options_validated(before, after, delimiter, options, false)
}

pub fn compare_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_with_options_policy(
        before,
        after,
        delimiter,
        options,
        &ComparePolicy {
            strict_numeric,
            ..Default::default()
        },
    )
}

pub fn compare_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
    let mut a = reader(before, delimiter, policy.before_encoding)?;
    let mut b = reader(after, delimiter, policy.after_encoding)?;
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
    let mut rules = Rules::new(&headers_a, options, policy)?;
    report.ignored_columns.clone_from(&policy.ignored_columns);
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
        if has_a {
            rules.validate(before, row, 0, &left)?;
            report.before_rows += 1;
            rules.count(0, &left);
        }
        if has_b {
            rules.validate(after, row, 1, &right)?;
            report.after_rows += 1;
            rules.count(1, &right);
        }
        match (has_a, has_b) {
            (true, true) => {
                report.compared_rows += 1;
                for (i, (x, y)) in left.iter().zip(right.iter()).enumerate() {
                    if !rules.equal(i, x, y) {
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
                report.missing_after += 1;
                report.difference(|| serde_json::json!({"kind":"missing_after", "row":row}))
            }
            (false, true) => {
                report.missing_before += 1;
                report.difference(|| serde_json::json!({"kind":"missing_before", "row":row}))
            }
            (false, false) => unreachable!(),
        }
    }
    rules.finish(&mut report, &headers_a);
    Ok(report)
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn column_and_side_null_rules_are_consistent_across_modes() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(
            &a,
            "id,code,memo,amount\n1,00123,NULL,NULL\n2,NULL,plain,3\n",
        )
        .unwrap();
        std::fs::write(&b, "id,code,memo,amount\n1,00123,\\N,\\N\n2,NULL,plain,3\n").unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: None,
            report_duplicates: true,
        };
        let policy = ComparePolicy {
            strict_numeric: true,
            column_nulls: vec![
                ColumnNull {
                    column: "memo".into(),
                    before: Some("NULL".into()),
                    after: Some("\\N".into()),
                },
                ColumnNull {
                    column: "amount".into(),
                    before: Some("NULL".into()),
                    after: Some("\\N".into()),
                },
            ],
            ..Default::default()
        };
        let keys = vec!["id".into()];
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            let report = result.unwrap();
            assert_eq!(report.differences, 0);
            assert_eq!(report.null_counts[2]["before"], 1);
            assert_eq!(report.null_counts[2]["after"], 1);
            assert_eq!(report.null_counts[1]["before"], 0);
        }
        // Identical text is not equivalent if only one side treats it as NULL.
        std::fs::write(
            &b,
            "id,code,memo,amount\n1,00123,NULL,\\N\n2,NULL,plain,3\n",
        )
        .unwrap();
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            assert_eq!(result.unwrap().differences, 1);
        }
        let mut invalid = policy.clone();
        invalid.column_nulls.push(invalid.column_nulls[0].clone());
        assert!(
            compare_with_options_policy(&a, &b, b',', &options, &invalid)
                .unwrap_err()
                .contains("repeated")
        );
        invalid.column_nulls = vec![ColumnNull {
            column: "missing".into(),
            before: Some("private-a".into()),
            after: Some("private-b".into()),
        }];
        let error = compare_with_options_policy(&a, &b, b',', &options, &invalid).unwrap_err();
        assert!(error.contains("exactly once") && !error.contains("private-"));
    }

    #[test]
    fn side_specific_null_key_is_rejected_in_both_keyed_modes() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        std::fs::write(&a, "id,value\nNULL,a\n").unwrap();
        std::fs::write(&b, "id,value\nNULL,a\n").unwrap();
        let policy = ComparePolicy {
            column_nulls: vec![ColumnNull {
                column: "id".into(),
                before: Some("NULL".into()),
                after: Some("\\N".into()),
            }],
            ..Default::default()
        };
        let keys = vec!["id".into()];
        assert!(
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &Options::default(), &policy)
                .is_err()
        );
        assert!(
            compare_keyed_sorted_with_options_policy(
                &a,
                &b,
                b',',
                &keys,
                &Options::default(),
                &policy
            )
            .is_err()
        );
    }

    #[test]
    fn required_and_ignored_columns_are_explicit_and_safe_in_every_mode() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        std::fs::write(&a, "id,date,stamp\n1,2024/02/29,before\n").unwrap();
        std::fs::write(&b, "id,date,stamp\n1,2024/02/29,after\n").unwrap();
        let policy = ComparePolicy {
            required_columns: vec!["date".into()],
            ignored_columns: vec!["stamp".into()],
            ..Default::default()
        };
        let options = Options::default();
        let keys = vec!["id".into()];
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            let report = result.unwrap();
            assert_eq!(report.differences, 0);
            assert_eq!(
                report.json()["ignored_columns"],
                serde_json::json!(["stamp"])
            );
        }
        std::fs::write(&b, "id,date,stamp\n1,,after\n").unwrap();
        for result in [
            compare_with_options_policy(&a, &b, b',', &options, &policy),
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy),
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy),
        ] {
            assert!(result.unwrap_err().contains("required value"));
        }
        let key_ignored = ComparePolicy {
            ignored_columns: keys.clone(),
            ..Default::default()
        };
        assert!(
            compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &key_ignored)
                .unwrap_err()
                .contains("key column")
        );
        assert!(
            compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &key_ignored)
                .unwrap_err()
                .contains("key column")
        );
        let invalid = Options {
            numeric: &["stamp".into()],
            ..Default::default()
        };
        assert!(
            compare_with_options_policy(&a, &b, b',', &invalid, &policy)
                .unwrap_err()
                .contains("numeric column")
        );
    }

    #[test]
    fn strict_streaming_decoding_compares_windows31j_utf8_and_utf16() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.csv");
        let b = temp.path().join("b.csv");
        let text = "id,名前\n00123,\"東京\n大阪\"\n";
        let options = Options::default();
        for (first, second) in [
            (TextEncoding::ShiftJis, TextEncoding::Utf8),
            (TextEncoding::Utf16Le, TextEncoding::Utf16Be),
            (TextEncoding::Utf8Bom, TextEncoding::ShiftJis),
        ] {
            std::fs::write(&a, hoppin_encoding::encode_strict(text, first).unwrap()).unwrap();
            std::fs::write(&b, hoppin_encoding::encode_strict(text, second).unwrap()).unwrap();
            let policy = ComparePolicy {
                before_encoding: first,
                after_encoding: second,
                ..Default::default()
            };
            let keys = vec!["id".into()];
            assert_eq!(
                compare_with_options_policy(&a, &b, b',', &options, &policy)
                    .unwrap_or_else(|e| panic!("{first:?} {second:?}: {e}"))
                    .differences,
                0
            );
            assert_eq!(
                compare_keyed_with_options_policy(&a, &b, b',', &keys, &options, &policy)
                    .unwrap()
                    .differences,
                0
            );
            assert_eq!(
                compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &options, &policy)
                    .unwrap()
                    .differences,
                0
            );
        }
        std::fs::write(
            &a,
            hoppin_encoding::encode_strict(text, TextEncoding::Utf16Be).unwrap(),
        )
        .unwrap();
        std::fs::write(&b, text).unwrap();
        let wrong_bom = ComparePolicy {
            before_encoding: TextEncoding::Utf16Le,
            ..Default::default()
        };
        assert!(
            compare_with_options_policy(&a, &b, b',', &options, &wrong_bom)
                .unwrap_err()
                .contains("BOM conflicts")
        );
        std::fs::write(&a, b"id,name\n1,\x82").unwrap();
        std::fs::write(&b, b"id,name\n1,x\n").unwrap();
        let policy = ComparePolicy {
            before_encoding: TextEncoding::ShiftJis,
            ..Default::default()
        };
        assert!(compare_with_options_policy(&a, &b, b',', &options, &policy).is_err());
    }

    #[test]
    fn sorted_rules_match_indexed_comparison_and_count_all_rows() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(&a, "id,code,amount,memo\n1,00123,\"1,000\",NULL\n2,x,-0.00,\\N\n3,a,1,\\N\n3,b,2,\\N\n4,c,8,\\N\n").unwrap();
        std::fs::write(
            &b,
            "id,code,amount,memo\n1,123,1000.00,NULL\n2,x,0,\\N\n3,a,1,\\N\n3,b,2,\\N\n5,z,9,\\N\n",
        )
        .unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("\\N"),
            report_duplicates: true,
        };
        let keys = vec!["id".into()];
        let indexed =
            compare_keyed_with_options_validated(&a, &b, b',', &keys, &options, true).unwrap();
        let sorted =
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true)
                .unwrap();
        assert_eq!((sorted.before_rows, sorted.after_rows), (5, 5));
        assert_eq!((sorted.missing_before, sorted.missing_after), (1, 1));
        assert_eq!((sorted.duplicate_before, sorted.duplicate_after), (1, 1));
        assert_eq!(sorted.compared_rows, 2);
        assert_eq!(sorted.differences, indexed.differences);
        assert_eq!(sorted.null_counts, indexed.null_counts);
        assert_eq!(sorted.null_counts[3]["before"], 4);
        assert_eq!(sorted.null_counts[3]["after"], 4);
        assert_eq!(sorted.null_counts[3]["delta"], 0);
        assert!(
            sorted
                .details
                .iter()
                .any(|item| item["column_name"] == "code")
        );
        let mut strict_duplicates = options;
        strict_duplicates.report_duplicates = false;
        assert!(
            compare_keyed_sorted_with_options(&a, &b, b',', &keys, &strict_duplicates)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn null_deltas_and_row_counts_cover_unmatched_records_and_different_headers() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(&a, "id,memo\n1,NULL\n2,NULL\n").unwrap();
        std::fs::write(&b, "id,memo\n1,NULL\n").unwrap();
        let options = Options {
            null_token: Some("NULL"),
            ..Default::default()
        };
        for result in [
            compare_with_options(&a, &b, b',', &options),
            compare_keyed_with_options(&a, &b, b',', &["id".into()], &options),
            compare_keyed_sorted_with_options(&a, &b, b',', &["id".into()], &options),
        ] {
            let report = result.unwrap();
            assert_eq!((report.before_rows, report.after_rows), (2, 1));
            assert_eq!(report.null_counts[1]["delta"], -1);
            assert_eq!(report.missing_after, 1);
        }
        std::fs::write(&b, "id,other\n1,x\n").unwrap();
        let report = compare_with_options(&a, &b, b',', &options).unwrap().json();
        assert_eq!(report["before_rows"], serde_json::Value::Null);
        assert_eq!(report["after_rows"], serde_json::Value::Null);
    }

    #[test]
    fn sorted_rejects_null_keys_and_strict_numeric_rejects_invalid_equal_values() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        let keys = vec!["id".into()];
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("NULL"),
            report_duplicates: true,
        };
        std::fs::write(&a, "id,amount\nNULL,1\n").unwrap();
        std::fs::write(&b, "id,amount\n1,1\n").unwrap();
        assert!(
            compare_keyed_sorted_with_options(&a, &b, b',', &keys, &options)
                .unwrap_err()
                .contains("empty key")
        );
        std::fs::write(&a, "id,amount\n1,secret-invalid\n").unwrap();
        std::fs::write(&b, "id,amount\n1,secret-invalid\n").unwrap();
        for result in [
            compare_with_options_validated(&a, &b, b',', &options, true),
            compare_keyed_with_options_validated(&a, &b, b',', &keys, &options, true),
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true),
        ] {
            let error = result.unwrap_err();
            assert!(error.contains("invalid numeric value"));
            assert!(!error.contains("secret-invalid"));
        }
        std::fs::write(&a, "id,amount\n1,NULL\n").unwrap();
        std::fs::write(&b, "id,amount\n1,NULL\n").unwrap();
        assert_eq!(
            compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true)
                .unwrap()
                .differences,
            0
        );
    }

    #[test]
    fn keyed_numeric_columns_keep_codes_exact_and_report_nulls_and_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("before.csv");
        let b = temp.path().join("after.csv");
        std::fs::write(
            &a,
            "id,code,amount,memo\n1,00123,\"1,000\",NULL\n2,a,10,\\N\n3,same,1,\n3,same,2,\n",
        )
        .unwrap();
        std::fs::write(
            &b,
            "id,code,amount,memo\n3,same,2,\n1,123,1000.00,NULL\n4,b,10,\n",
        )
        .unwrap();
        let options = Options {
            numeric: &["amount".into()],
            null_token: Some("\\N"),
            report_duplicates: true,
        };
        let report = compare_keyed_with_options(&a, &b, b',', &["id".into()], &options).unwrap();
        assert_eq!(report.compared_rows, 1);
        assert_eq!(report.missing_after, 1);
        assert_eq!(report.missing_before, 1);
        assert_eq!(report.duplicate_before, 1);
        assert_eq!(report.differences, 4);
        assert!(
            report
                .details
                .iter()
                .any(|detail| detail["column_name"] == "code")
        );
        assert_eq!(report.null_counts[3]["before"], 1);
        assert_eq!(report.null_counts[3]["after"], 0);
    }
}
