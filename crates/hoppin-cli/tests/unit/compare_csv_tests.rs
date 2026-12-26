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
