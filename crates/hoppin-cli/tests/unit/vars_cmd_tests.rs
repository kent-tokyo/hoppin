use super::*;

#[test]
fn masks() {
    assert_eq!(
        mask_url_password("postgres://etl:p@ss@db:5432/dwh"),
        "postgres://etl:********@db:5432/dwh"
    );
    assert_eq!(mask_url_password("sqlite://a.db"), "sqlite://a.db");
    assert!(is_secret("DWH_PASSWORD") && !is_secret("YM"));
    assert_eq!(used_names("a ${YM} ${X:-1} ${YM}"), ["YM"]);
}
