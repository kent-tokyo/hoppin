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
        compare_keyed_sorted_with_options_policy(&a, &b, b',', &keys, &Options::default(), &policy)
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
        compare_keyed_sorted_with_options_validated(&a, &b, b',', &keys, &options, true).unwrap();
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

/// Every key twice or once, out of order, with values of several lengths.
fn unsorted(rows: u64, seed: u64, repeat: bool) -> String {
    let mut text = String::from("id,branch,memo\n");
    for n in 0..rows {
        let n = (n * 7919 + seed) % rows;
        let id = if repeat { n % (rows * 9 / 10) } else { n };
        let memo = "支".repeat((n % 50) as usize);
        text.push_str(&format!(
            "{id},\"b,{}\",{memo}{}\n",
            n % 3,
            u64::from(n % 97 == seed)
        ));
    }
    text
}

fn keyed_within(
    a: &Path,
    b: &Path,
    duplicates: bool,
    memory: usize,
) -> Result<serde_json::Value, String> {
    let keys = ["branch".to_string(), "id".to_string()];
    let options = Options {
        report_duplicates: duplicates,
        ..Default::default()
    };
    let policy = ComparePolicy::default();
    keyed::compare_keyed_within(a, b, b',', &keys, &options, &policy, memory).map(|r| r.json())
}

#[test]
fn rows_sorted_on_disk_compare_as_those_in_memory() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("before.csv");
    let b = temp.path().join("after.csv");
    for repeat in [false, true] {
        std::fs::write(&a, unsorted(3000, 1, repeat)).unwrap();
        std::fs::write(&b, unsorted(2900, 2, repeat)).unwrap();
        let in_memory = keyed_within(&a, &b, true, usize::MAX).unwrap();
        assert!(in_memory["differences"].as_u64().unwrap() > 20);
        assert_eq!(in_memory["duplicate_before"].as_u64().unwrap() > 0, repeat);
        // One row a run, a few, and only the larger file on the disk.
        for memory in [1, 20_000, 340_000] {
            assert_eq!(keyed_within(&a, &b, true, memory).unwrap(), in_memory);
            assert_eq!(
                keyed_within(&a, &b, false, memory),
                keyed_within(&a, &b, false, usize::MAX)
            );
        }
    }
}

#[test]
fn the_first_fault_of_unsorted_files_is_reported() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("before.csv");
    let b = temp.path().join("after.csv");
    let good = "id,branch,memo\n1,x,\n2,x,\n";
    let cases = [
        // A repeated key before a row without one, and the other way round.
        (
            "id,branch,memo\n9,x,\n1,x,\n9,x,\n1,x,\n,x,\n",
            good,
            "before.csv: duplicate key on data row 3",
        ),
        (
            "id,branch,memo\n9,x,\n,x,\n9,x,\n",
            good,
            "before.csv: empty key on data row 2",
        ),
        // The first file's faults come first, then the second's.
        (
            "id,branch,memo\n9,x,\n9,x,\n",
            "id,branch,memo\n,x,\n",
            "before.csv: duplicate key on data row 2",
        ),
        (
            good,
            "id,branch,memo\n9,x,\n9,x,\n,x,\n",
            "after.csv: duplicate key on data row 2",
        ),
        (
            good,
            "id,branch,memo\n9,x,\n,x,\n",
            "after.csv: empty key on data row 2",
        ),
    ];
    for (before, after, expected) in cases {
        std::fs::write(&a, before).unwrap();
        std::fs::write(&b, after).unwrap();
        for memory in [1, usize::MAX] {
            let error = keyed_within(&a, &b, false, memory).unwrap_err();
            assert!(error.ends_with(expected), "{error}");
        }
    }
}
