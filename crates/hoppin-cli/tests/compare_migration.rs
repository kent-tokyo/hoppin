use std::process::Command;

#[test]
fn sorted_comparison_supports_numeric_nulls_duplicates_and_private_summary() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("before.csv");
    let after = dir.path().join("after.csv");
    std::fs::write(&before, "id,amount,memo\nsecret-1,\"1,000\",NULL\nsecret-2,3,visible-before\nsecret-2,4,NULL\nsecret-4,-0.00,keep\n").unwrap();
    std::fs::write(&after, "id,amount,memo\nsecret-1,1000.00,NULL\nsecret-2,3,visible-after\nsecret-3,5,NULL\nsecret-4,0,keep\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "compare-csv",
            "--key",
            "id",
            "--sorted",
            "--numeric",
            "amount",
            "--null-token",
            "NULL",
            "--strict-numeric",
            "--summary-only",
            "--json",
            before.to_str().unwrap(),
            after.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !text.contains("secret-") && !text.contains("visible-"),
        "{text}"
    );
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["before_rows"], 4);
    assert_eq!(result["after_rows"], 4);
    assert_eq!(result["compared_rows"], 2);
    assert_eq!(result["duplicate_before"], 1);
    assert_eq!(result["missing_before"], 1);
    assert_eq!(result["null_counts"][2]["delta"], 0);
    assert_eq!(result["details"], serde_json::json!([]));
    assert_eq!(result["details_truncated"], true);
}

#[test]
fn strict_numeric_rejects_equal_invalid_values_without_printing_them() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("before.csv");
    let after = dir.path().join("after.csv");
    std::fs::write(&before, "id,amount\n1,secret-not-a-number\n").unwrap();
    std::fs::copy(&before, &after).unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    for mode in [
        &[][..],
        &["--key", "id"][..],
        &["--key", "id", "--sorted"][..],
    ] {
        let out = Command::new(bin)
            .arg("compare-csv")
            .args(mode)
            .args([
                "--numeric",
                "amount",
                "--strict-numeric",
                "--json",
                before.to_str().unwrap(),
                after.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("invalid numeric value"), "{text}");
        assert!(!text.contains("secret-not-a-number"), "{text}");
    }
}

#[test]
fn migration_policy_handles_encoding_nulls_required_and_ignored_fields() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("before.csv");
    let after = dir.path().join("after.csv");
    let old = "id,名前,memo,stamp\n00123,東京,NULL,old\n";
    let new = "id,名前,memo,stamp\n00123,東京,\\N,new\n";
    std::fs::write(
        &before,
        hoppin_encoding::encode_strict(old, hoppin_encoding::TextEncoding::ShiftJis).unwrap(),
    )
    .unwrap();
    std::fs::write(&after, new).unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    let args = [
        "compare-csv",
        "--key",
        "id",
        "--sorted",
        "--no-temp-data",
        "--before-encoding",
        "windows-31j",
        "--null-column",
        "memo",
        "NULL",
        "\\N",
        "--required-column",
        "名前",
        "--ignore-column",
        "stamp",
        "--min-rows",
        "1",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ];
    let out = Command::new(bin).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["equal"], true);
    assert_eq!(result["ignored_columns"], serde_json::json!(["stamp"]));
    assert_eq!(result["null_counts"][2]["before"], 1);
    assert_eq!(result["null_counts"][2]["after"], 1);
    let no_temp = Command::new(bin)
        .args([
            "compare-csv",
            "--key",
            "id",
            "--no-temp-data",
            before.to_str().unwrap(),
            after.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(no_temp.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_temp.stderr).contains("requires --sorted"));
    std::fs::write(&after, "id,名前,memo,stamp\n").unwrap();
    let empty = Command::new(bin).args(args).output().unwrap();
    assert_eq!(empty.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&empty.stderr).contains("minimum 1 rows"));
}

#[test]
fn max_details_and_required_columns_are_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.csv");
    let b = dir.path().join("b.csv");
    std::fs::write(&a, "id,date,value\n1,2024/02/29,a\n2,2024/03/01,b\n").unwrap();
    std::fs::write(&b, "id,date,value\n1,2024/02/29,x\n2,2024/03/01,y\n").unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    let out = Command::new(bin)
        .args([
            "compare-csv",
            "--max-details",
            "1",
            "--json",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["differences"], 2);
    assert_eq!(report["details"].as_array().unwrap().len(), 1);
    assert_eq!(report["details_truncated"], true);
    std::fs::write(&b, "id,date,value\n1,,x\n2,2024/03/01,y\n").unwrap();
    let bad = Command::new(bin)
        .args([
            "compare-csv",
            "--required-column",
            "date",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("required value"));
}

#[test]
fn literal_and_single_sided_null_rules_do_not_conflate_values() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.csv");
    let b = dir.path().join("b.csv");
    std::fs::write(&a, "id,code,memo\n1,NULL,NULL\n").unwrap();
    std::fs::write(&b, "id,code,memo\n1,NULL,NULL\n").unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    let out = Command::new(bin)
        .args([
            "compare-csv",
            "--null-token",
            "NULL",
            "--literal-column",
            "code",
            "--null-before-column",
            "memo",
            "NULL",
            "--json",
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["differences"], 1);
    assert_eq!(report["details"][0]["column_name"], "memo");
    assert_eq!(report["null_counts"][1]["before"], 0);
    assert_eq!(report["null_counts"][2]["before"], 1);
    assert_eq!(report["null_counts"][2]["after"], 0);
}
