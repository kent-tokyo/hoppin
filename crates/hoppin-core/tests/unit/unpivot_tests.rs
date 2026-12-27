use super::*;

fn h(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn v(values: &[Option<&str>]) -> Vec<Option<String>> {
    values.iter().map(|v| v.map(str::to_string)).collect()
}

#[test]
fn month_labels() {
    for (label, want) in [
        ("2026年4月", (2026, 4)),
        ("令和8年4月", (2026, 4)),
        ("2026/04", (2026, 4)),
        ("2026-4", (2026, 4)),
        ("202604", (2026, 4)),
        ("2026년 4월", (2026, 4)),
        ("2026/04/01", (2026, 4)),
        (" 2027年3月 ", (2027, 3)),
    ] {
        assert_eq!(
            month_of_label(label),
            Period::month(want.0, want.1),
            "{label}"
        );
    }
    for label in ["4月", "合計", "", "2026年13月", "店舗"] {
        assert_eq!(month_of_label(label), None, "{label}");
    }
}

#[test]
fn range_to_month_rows() {
    let mut u = Unpivot::parse("2026年4月..2026年6月", Some("対象月,金額")).unwrap();
    u.labels = LabelFormat::YearMonth;
    let header = h(&["店舗", "2026年4月", "2026年5月", "2026年6月", "備考"]);
    let b = u.bind("予算.xlsx", &header).unwrap();
    assert_eq!(b.header, h(&["店舗", "備考", "対象月", "金額"]));
    let (rows, empty) = u.expand(
        &b,
        &v(&[Some("本店"), Some("100"), None, Some("300"), Some("x")]),
    );
    assert_eq!(empty, 1);
    assert_eq!(
        rows,
        vec![
            v(&[Some("本店"), Some("x"), Some("202604"), Some("100")]),
            v(&[Some("本店"), Some("x"), Some("202606"), Some("300")]),
        ]
    );
    u.keep_empty = true;
    u.labels = LabelFormat::FirstDay;
    let b = u.bind("予算.xlsx", &header).unwrap();
    let (rows, empty) = u.expand(&b, &v(&[Some("本店"), None, None, None, None]));
    assert_eq!((rows.len(), empty), (3, 0));
    assert_eq!(rows[1][2].as_deref(), Some("2026-05-01"));
}

#[test]
fn only_the_months_being_loaded() {
    let mut u = Unpivot::parse("2026年9月..2026年11月", Some("対象月,金額")).unwrap();
    u.labels = LabelFormat::YearMonth;
    u.only = Some(vec!["202611".into()]);
    let header = h(&["店舗", "2026年9月", "2026年10月", "2026年11月"]);
    let b = u.bind("推移_202611.xlsx", &header).unwrap();
    assert_eq!(b.left_out, h(&["2026年9月", "2026年10月"]));
    let (rows, _) = u.expand(&b, &v(&[Some("本店"), Some("1"), Some("2"), Some("3")]));
    assert_eq!(rows, vec![v(&[Some("本店"), Some("202611"), Some("3")])]);
    u.only = Some(vec!["202612".into()]);
    let e = u.bind("推移_202611.xlsx", &header).unwrap_err();
    assert!(e.contains("202612"), "{e}");
}

#[test]
fn list_keeps_labels_as_written() {
    let u = Unpivot::parse("4月, 5月", Some("月,数量")).unwrap();
    let b = u.bind("a.csv", &h(&["品名", "4月", "5月"])).unwrap();
    let (rows, _) = u.expand(&b, &v(&[Some("りんご"), Some("3"), Some("4")]));
    assert_eq!(rows[1], v(&[Some("りんご"), Some("5月"), Some("4")]));
}

#[test]
fn friendly_errors() {
    let e = Unpivot::parse("4月..3月", None).unwrap_err();
    assert!(e.contains("--unpivot-to 対象月,金額"), "{e}");
    let e = Unpivot::parse("4月..", Some("a,b")).unwrap_err();
    assert!(e.contains("first and a last"), "{e}");
    let e = Unpivot::parse("4月", Some("月")).unwrap_err();
    assert!(e.contains("two column names"), "{e}");

    let mut u = Unpivot::parse("4月..3月", Some("対象月,金額")).unwrap();
    let header = h(&["店舗", "4月", "5月", "3月"]);
    u.labels = LabelFormat::YearMonth;
    let e = u.bind("予算.xlsx", &header).unwrap_err();
    assert!(e.contains("\"4月\""), "{e}");
    assert!(e.contains("2026年4月"), "{e}");
    let e = Unpivot::parse("3月..4月", Some("対象月,金額"))
        .unwrap()
        .bind("予算.xlsx", &header)
        .unwrap_err();
    assert!(e.contains("4月..3月"), "{e}");
    let e = Unpivot::parse("6月", Some("対象月,金額"))
        .unwrap()
        .bind("予算.xlsx", &header)
        .unwrap_err();
    assert!(e.contains("店舗, 4月, 5月, 3月"), "{e}");
    let e = Unpivot::parse("4月", Some("店舗,金額"))
        .unwrap()
        .bind("予算.xlsx", &header)
        .unwrap_err();
    assert!(e.contains("already a column"), "{e}");
}
