use super::*;

#[test]
fn values() {
    use ColumnType::*;
    for (v, want) in [
        ("0", Integer),
        ("-42", Integer),
        ("1500", Integer),
        ("007", String),
        ("0120444444", String),
        ("1234567890123456789", String),
        ("3.50", Decimal),
        ("-0.5", Decimal),
        ("1.", String),
        ("1,234", Integer),
        ("(1,234.5)", Decimal),
        ("▲500", Integer),
        ("¥1,234", Integer),
        ("12,34", String),
        ("true", Boolean),
        ("2026/11/01", Date),
        ("20261101", Integer),
        ("令和8年11月4日", Date),
        ("2026-11-01 09:00:00", Timestamp),
        ("東京", String),
        ("１２３", String),
    ] {
        assert_eq!(classify(v), want, "{v}");
    }
}

#[test]
fn widening() {
    let o = CsvOptions::default();
    let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    let mut inf = ColumnInference::new(&names);
    let rows = [
        ["1", "2026-11-01", "x", ""],
        ["2.25", "2026-11-02 10:00:00", "1", "NULL"],
        ["", "令和8年11月3日", "y", ""],
    ];
    for r in rows {
        inf.add(&r.map(String::from), &o);
    }
    let c = inf.columns();
    assert_eq!(c[0].ty, ColumnType::Decimal);
    assert_eq!((c[0].nulls, c[0].max_scale, c[0].max_precision), (1, 2, 3));
    assert_eq!(c[1].ty, ColumnType::Timestamp);
    assert!(c[1].non_ascii);
    assert_eq!(c[2].ty, ColumnType::String);
    assert_eq!(c[3].ty, ColumnType::Empty);
    assert_eq!(c[3].nulls, 3);
}

#[test]
fn formatted_numbers_and_overrides() {
    let o = CsvOptions::default();
    let names: Vec<String> = ["金額", "コード", "日付"].map(String::from).to_vec();
    let mut inf = ColumnInference::new(&names);
    inf.set_type("コード", ColumnType::String).unwrap();
    inf.set_type("日付", ColumnType::Date).unwrap();
    assert!(inf.set_type("なし", ColumnType::Date).is_err());
    let rows = [["1,234", "100", "2026/11/01"], ["▲1,000.5", "200", "不明"]];
    for (i, r) in rows.into_iter().enumerate() {
        inf.add_at(i as u64 + 2, &r.map(String::from), &o);
    }
    let c = inf.columns();
    assert_eq!(c[0].ty, ColumnType::Decimal);
    assert_eq!(
        (c[0].formatted_numbers, c[0].max_precision, c[0].max_scale),
        (2, 5, 1)
    );
    assert_eq!(c[1].ty, ColumnType::String);
    assert!(c[1].overridden);
    assert_eq!((c[2].type_errors, c[2].first_type_error_line), (1, Some(3)));
}

#[test]
fn european_formats() {
    use ColumnType::*;
    let hu = ValueFormat::for_locale("hu").unwrap();
    let de = ValueFormat::for_locale("de").unwrap();
    for (v, want) in [
        ("1 234,56", Decimal),
        ("1.234,56", Decimal),
        ("1.234", Integer),
        ("12,5", Decimal),
        ("1234", Integer),
        ("007", String),
        ("1.5", String),
        ("1,234.56", String),
        ("12 500 Ft", Integer),
        ("2026.12.16.", Date),
        ("2026. 12. 16. 14:30", Timestamp),
        ("16.12.2026", String),
    ] {
        assert_eq!(classify_with(v, &hu), want, "{v}");
    }
    assert_eq!(classify_with("16.12.2026", &de), Date);
    assert_eq!(classify_with("16.12.2026 08:00", &de), Timestamp);
    // The default format is unchanged.
    assert_eq!(classify("2026.12.16."), Date);
    assert_eq!(classify("1 234,56"), String);
    assert_eq!(classify("1.5"), Decimal);

    let o = CsvOptions {
        format: hu,
        ..CsvOptions::default()
    };
    let names: Vec<std::string::String> =
        ["Összeg", "Dátum"].map(std::string::String::from).to_vec();
    let mut inf = ColumnInference::new(&names);
    for r in [
        ["1 234,56", "2026.12.16."],
        ["-12,5", "2026. 12. 01."],
        ["1.000", "2026.11.30."],
    ] {
        inf.add(&r.map(std::string::String::from), &o);
    }
    let c = inf.columns();
    assert_eq!(c[0].ty, Decimal);
    assert_eq!((c[0].max_precision, c[0].max_scale), (6, 2));
    assert_eq!(c[0].formatted_numbers, 3);
    assert_eq!(c[1].ty, Date);
}
