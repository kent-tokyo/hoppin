use super::*;
fn t(s: &str) -> Value {
    Value::Text(s.into())
}
#[test]
fn hop_conversion_orders_null_default_padding_and_trim() {
    assert_eq!(convert(t(""), "NULL", "", "none").unwrap(), Value::Null);
    assert_eq!(convert(t("NULL"), "NULL", "", "none").unwrap(), Value::Null);
    assert_eq!(convert(t("null  "), "NULL", "", "none").unwrap(), t(""));
    assert_eq!(
        convert(t("null  "), "NULL", "default", "none").unwrap(),
        t("default")
    );
    assert_eq!(
        convert(t(""), "NULL", "default", "none").unwrap(),
        t("default")
    );
    assert_eq!(
        convert(t("  "), "", "default", "none").unwrap(),
        t("default")
    );
    assert_eq!(convert(t("\t"), "", "default", "none").unwrap(), t(""));
    assert_eq!(
        convert(t("  Tokyo  "), "", "", "left").unwrap(),
        t("Tokyo  ")
    );
    assert_eq!(
        convert(t("  Tokyo  "), "", "", "right").unwrap(),
        t("  Tokyo")
    );
    assert_eq!(convert(t("  Tokyo  "), "", "", "both").unwrap(), t("Tokyo"));
    assert_eq!(
        convert(t("\u{a0}Tokyo\u{a0}"), "", "", "both").unwrap(),
        t("\u{a0}Tokyo\u{a0}")
    );
    assert_eq!(convert(t("NULL"), "", "", "none").unwrap(), t("NULL"));
    assert!(convert(t("K"), "K", "", "none").is_err());
    assert!(convert(t("ſ"), "s", "", "none").is_err());
    assert_eq!(
        convert(t("KOTHER"), "KNULL", "", "none").unwrap(),
        t("KOTHER")
    );
    assert_eq!(convert(t("秘密"), "秘密", "", "none").unwrap(), Value::Null);
    assert_eq!(convert(t("秘密  "), "秘密", "", "none").unwrap(), t(""));
    assert!(!supported_marker("Ä"));
}
