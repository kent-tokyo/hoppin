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
