use super::*;

fn v(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| x.to_string()).collect()
}

#[test]
fn exact_names_pass() {
    let actual = v(&["SALES_NO", "売上日", "amount"]);
    assert!(check_columns("T", &v(&["SALES_NO", "売上日", "amount"]), &actual, true).is_ok());
}

#[test]
fn case_only_differences_get_a_hint() {
    let actual = v(&["SALES_NO", "AMOUNT", "売上日"]);
    let e = check_columns(
        "DB.S.T",
        &v(&["sales_no", "売上日", "Amount"]),
        &actual,
        true,
    )
    .unwrap_err();
    assert!(e.contains("\"sales_no\" (did you mean SALES_NO?)"), "{e}");
    assert!(e.contains("sales_no → SALES_NO, Amount → AMOUNT"), "{e}");
    assert!(e.contains("Table columns: SALES_NO, AMOUNT, 売上日"), "{e}");
    // Case-insensitive databases (MySQL, SQLite) accept them.
    assert!(check_columns("T", &v(&["sales_no", "Amount"]), &actual, false).is_ok());
}

#[test]
fn missing_names_are_listed() {
    let e = check_columns("T", &v(&["売上番号"]), &v(&["SALES_NO"]), true).unwrap_err();
    assert!(e.contains("\"売上番号\" —"), "{e}");
    assert!(!e.contains("case-sensitive"), "{e}");
    let e = check_columns("T", &v(&["x"]), &v(&["a"]), false).unwrap_err();
    assert!(e.contains("not found in table T"), "{e}");
}
