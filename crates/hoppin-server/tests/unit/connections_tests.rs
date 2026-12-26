use super::*;

#[test]
fn names_are_checked() {
    assert!(check_name("SALES_DB").is_ok());
    assert!(check_name("db2").is_ok());
    let e = check_name("売上").unwrap_err();
    assert!(e.contains("SALES_DB"), "{e}");
    assert!(check_name("2DB").is_err());
    assert!(check_name("").is_err());
}
