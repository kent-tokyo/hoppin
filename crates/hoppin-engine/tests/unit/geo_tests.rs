use super::*;

#[test]
fn a_count_that_differs_from_the_table_fails() {
    assert_eq!(check_count(3, 3), Ok(()));
    let e = check_count(2, 3).unwrap_err();
    assert!(e.contains("read 2 rows, but the table holds 3"), "{e}");
}
