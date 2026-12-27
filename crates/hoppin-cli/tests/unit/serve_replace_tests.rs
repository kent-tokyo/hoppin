use super::*;

#[test]
fn a_run_stops_when_a_file_changed_after_the_review() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sales_202611.csv");
    std::fs::write(&file, "YM,AMOUNT\n202611,100\n").unwrap();
    let args: Vec<String> = [
        "--table",
        "DB.S.T",
        "--month-column",
        "YM",
        "--columns",
        "YM,AMOUNT",
        "--period",
        "202611",
        "--connection",
        "hoppintestunset",
        &file.to_string_lossy(),
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    let reviewed = plan_view(&args).unwrap().digest;
    assert!(!reviewed.is_empty());
    // The same files make the same digest, although each plan is new.
    assert_eq!(plan_view(&args).unwrap().digest, reviewed);
    // As reviewed: it gets as far as connecting.
    match run(&args, &reviewed) {
        Err(RunError::Failed(e)) => assert!(e.contains("HOPPINTESTUNSET"), "{e}"),
        other => panic!("{other:?}"),
    }
    std::fs::write(&file, "YM,AMOUNT\n202611,999\n").unwrap();
    assert_eq!(run(&args, &reviewed).unwrap_err(), RunError::Changed);
}
