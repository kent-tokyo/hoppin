use super::*;

#[test]
fn hints() {
    assert_eq!(closest("colums", ["columns", "file"]), Some("columns"));
    assert_eq!(closest("sales_no", ["SALES_NO"]), Some("SALES_NO"));
    assert_eq!(closest("金頟", ["金額", "区分"]), Some("金額"));
    assert_eq!(closest("xyz", ["columns"]), None);
}
