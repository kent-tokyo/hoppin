use super::*;

#[test]
fn formats() {
    for (input, want) in [
        ("1234", "1234"),
        ("1,234", "1234"),
        ("1,234,567.89", "1234567.89"),
        ("-1,234", "-1234"),
        ("(1,234)", "-1234"),
        ("▲1,234", "-1234"),
        ("△ 500", "-500"),
        ("1234-", "-1234"),
        ("¥1,234", "1234"),
        ("￥1,234", "1234"),
        ("-$12.50", "-12.50"),
        ("+3", "3"),
        ("0", "0"),
        ("-0", "0"),
        ("0.5", "0.5"),
    ] {
        assert_eq!(parse_number(input).as_deref(), Some(want), "{input}");
    }
    for bad in [
        "",
        "abc",
        "1,23",
        "12,3456",
        ",123",
        "007",
        "1.",
        "1.2.3",
        "1e5",
        "１２３",
        "1,234 円",
        "()",
    ] {
        assert_eq!(parse_number(bad), None, "{bad}");
    }
}

#[test]
fn totals() {
    let mut t = DecimalTotal::new();
    assert_eq!(t.total(), None);
    for v in ["1234.00", "-234", "0.09", "-34.55"] {
        t.add(v).unwrap();
    }
    assert_eq!(t.total().as_deref(), Some("965.54"));
    assert_eq!(t.count(), 4);
    let mut t = DecimalTotal::new();
    t.add("-0.5").unwrap();
    assert_eq!(t.total().as_deref(), Some("-0.5"));
    t.add("0.5").unwrap();
    assert_eq!(t.total().as_deref(), Some("0.0"));
    let mut t = DecimalTotal::new();
    t.add("99999999999999999999999999999999999999").unwrap();
    assert!(t.add("99999999999999999999999999999999999999").is_err());
    assert!(DecimalTotal::new().add("1,234").is_err());
    assert!(DecimalTotal::new().add("").is_err());
}

#[test]
fn formatted() {
    assert!(!is_formatted("1234"));
    assert!(!is_formatted("-12.5"));
    assert!(is_formatted("1,234"));
    assert!(is_formatted("▲5"));
    assert!(is_formatted("(5)"));
}

#[test]
fn decimal_comma() {
    let c = |s: &str| parse_number_with(s, DecimalMark::Comma);
    assert_eq!(c("1.234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("1 234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("1\u{A0}234\u{A0}567,8").as_deref(), Some("1234567.8"));
    assert_eq!(c("1\u{202F}234,00").as_deref(), Some("1234.00"));
    assert_eq!(c("1'234,5").as_deref(), Some("1234.5"));
    assert_eq!(c("12,50").as_deref(), Some("12.50"));
    assert_eq!(
        c("0,30000000000000004").as_deref(),
        Some("0.30000000000000004")
    );
    assert_eq!(c("-1.234,56").as_deref(), Some("-1234.56"));
    assert_eq!(c("(1.234,50)").as_deref(), Some("-1234.50"));
    assert_eq!(c("1.234").as_deref(), Some("1234"));
    assert_eq!(c("1234").as_deref(), Some("1234"));
    assert_eq!(c("1 234,56 Ft").as_deref(), Some("1234.56"));
    assert_eq!(c("12 500 Ft").as_deref(), Some("12500"));
    assert_eq!(c("1.234,56 €").as_deref(), Some("1234.56"));
    assert_eq!(c("€ 1.234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("-0,00").as_deref(), Some("0.00"));
    for bad in [
        "1.5",
        "1,234.56",
        "12.34,5",
        "1.234 567,8",
        "1,2,3",
        "2026.12.16",
        "007,5",
        ",5",
        "1,",
        "1 23",
        "Ft",
        "06 1 234 5678",
    ] {
        assert_eq!(c(bad), None, "{bad}");
    }
    // Point (the default) is unchanged: 1,234 is a thousand.
    assert_eq!(
        parse_number_with("1,234", DecimalMark::Point).as_deref(),
        Some("1234")
    );
    assert_eq!(parse_number("1 234,56 Ft"), None);
    assert_eq!("comma".parse::<DecimalMark>(), Ok(DecimalMark::Comma));
    assert_eq!(".".parse::<DecimalMark>(), Ok(DecimalMark::Point));
    assert!("semicolon".parse::<DecimalMark>().is_err());
}
