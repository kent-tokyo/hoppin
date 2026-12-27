use super::translate;

#[test]
fn formulas() {
    let t = |s| translate(s).unwrap();
    assert_eq!(t("[foo] & \" - \" & [bar]"), "concat(foo, ' - ', bar)");
    assert_eq!(
        t("IF([one]=[two];[foo];[bar])"),
        "if(hop_compare(one, '=', two, true), foo, bar)"
    );
    assert_eq!(
        t("AND([one] <= [two], [foo] <> [bar])"),
        "(hop_compare(one, '<=', two, true) and hop_compare(foo, '<>', bar, true))"
    );
    assert_eq!(t("[one]+([ten]-[three])"), "one + (ten - three)");
    assert_eq!(t("[three]%"), "(three / 100)");
    assert_eq!(t("2^[n]"), "power(2, n)");
    assert_eq!(
        t("IF(1=2, DATE(2000,1,1), [d])"),
        "if(hop_compare(1, '=', 2, true), make_date(2000, 1, 1), d)"
    );
    assert_eq!(t("ISEVEN([n])"), "mod(round_down(n, 0), 2) = 0");
    assert_eq!(t("MONTH(TODAY())"), "month(today())");
    assert_eq!(t("[売上 金額]*2"), "`売上 金額` * 2");
    assert_eq!(t("IF(ISNA([p]); \"N\"; [p])"), "if(p is null, 'N', p)");
    assert_eq!(t("NA()"), "null");
    assert_eq!(t("NETWORKDAYS([a]; [b])"), "workdays_between(a, b)");
    assert_eq!(t("SUM(NA(),1)"), "(null + 1)");
    assert_eq!(t("IFERROR(1/0, -1)"), "if_error(1 / 0, (0 - 1))");
    assert!(translate("${FORMULA}").unwrap_err().contains("variable"));
}

#[test]
fn even_and_odd_truncate_negative_fractions_toward_zero() {
    use hoppin_core::data::{DataType, Field, Schema, Value};
    let schema = Schema::new(vec![Field::new("n", DataType::Float)]);
    for (n, even) in [
        (-3.9, false),
        (-2.9, true),
        (-0.9, true),
        (0.9, true),
        (2.9, true),
        (3.9, false),
    ] {
        for (function, expected) in [("ISEVEN", even), ("ISODD", !even)] {
            let translated = translate(&format!("{function}([n])")).unwrap();
            let mut expr = hoppin_engine::expr::parse(&translated).unwrap();
            expr.resolve(&schema).unwrap();
            assert_eq!(
                expr.value(&[Value::Float(n)]).unwrap().into_owned(),
                Value::Bool(expected),
                "{function}({n})"
            );
        }
    }
}

#[test]
fn date_arithmetic_uses_calendar_days() {
    use hoppin_core::data::{DataType, Schema, Value};
    let evaluate = |source: &str| {
        let translated = translate(source).unwrap();
        let mut expression = hoppin_engine::expr::parse(&translated).unwrap();
        expression.resolve(&Schema::new(vec![])).unwrap();
        (
            expression.data_type(),
            expression.value(&[]).unwrap().into_owned(),
        )
    };
    assert_eq!(
        evaluate("DATE(2024,2,28)+1"),
        (
            DataType::Date,
            Value::Date(hoppin_core::date::Date::new(2024, 2, 29).unwrap())
        )
    );
    assert_eq!(
        evaluate("1+DATE(2024,2,28)").1,
        Value::Date(hoppin_core::date::Date::new(2024, 2, 29).unwrap())
    );
    assert_eq!(evaluate("DATE(2024,3,1)-DATE(2024,2,28)").1, Value::Int(2));
    assert!(translate("TODAY()+1.5").unwrap_err().contains("whole-day"));
    assert!(
        translate("NOW()-TODAY()")
            .unwrap_err()
            .contains("whole-day")
    );
    assert!(translate("TODAY()+[n]").unwrap_err().contains("whole-day"));
}

#[test]
fn blank_fields_and_na_are_distinct_in_hop_formulas() {
    use super::translate_with_na;
    use hoppin_core::data::{DataType, Field, Schema, Value};
    let schema = Schema::new(vec![Field::new("n", DataType::Integer)]);
    let eval = |source: &str, set_na: bool| {
        let translated = translate_with_na(source, set_na).unwrap();
        let mut expr = hoppin_engine::expr::parse(&translated).unwrap();
        expr.resolve(&schema).unwrap();
        expr.value(&[Value::Null]).unwrap().into_owned()
    };
    assert_eq!(eval("([n]) / 2", false).to_string(), "0");
    assert_eq!(eval("([n]) / 2", true), Value::Null);
    assert_eq!(eval("ISNA([n])", false), Value::Bool(false));
    assert_eq!(eval("ISNA([n])", true), Value::Bool(true));
    assert_eq!(eval("ISNA(NA())", false), Value::Bool(true));
    assert_eq!(eval("ISBLANK([n])", false), Value::Bool(true));
    assert_eq!(eval("SUM([n], 2)", false).to_string(), "2");
    assert_eq!(eval("ISNA(1)", false), Value::Bool(false));
    let missing = translate_with_na("ISNA([missing])", false).unwrap();
    assert!(
        hoppin_engine::expr::parse(&missing)
            .unwrap()
            .resolve(&schema)
            .is_err()
    );
    assert!(translate_with_na("ISNA(IF([n] > 1, NA(), [n]))", false).is_err());
}

/// Unary minus and `%` keep their precedence: each translation is
/// evaluated with Hoppin's expressions (price 100, quantity 3).
#[test]
fn unary_minus_and_percent_keep_precedence() {
    use hoppin_core::data::{DataType, Field, Schema, Value};
    let schema = Schema::new(vec![
        Field::new("単価", DataType::Integer),
        Field::new("数量", DataType::Integer),
    ]);
    let row = [Value::Int(100), Value::Int(3)];
    let eval = |f: &str| -> String {
        let e = translate(f).unwrap();
        let mut x = hoppin_engine::expr::parse(&e).unwrap();
        x.resolve(&schema).unwrap();
        let v = x.value(&row).unwrap().into_owned();
        let s = v.to_string();
        // 200.00 and 200 are the same number.
        let s = if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        };
        format!("{f} = {s} ({e})")
    };
    for (f, want) in [
        ("2 * -3", "-6"),
        ("2 - -3", "5"),
        ("10 / 5%", "200"),
        ("2 * (-3)", "-6"),
        ("10 / (5%)", "200"),
        ("[単価] * -[数量]", "-300"),
        ("-2 * 3", "-6"),
        ("-2^2", "4"),
        ("50% * 4", "2"),
        ("-[単価]%", "-1"),
        ("1 - -[数量] * 2", "7"),
    ] {
        let got = eval(f);
        assert!(
            got.starts_with(&format!("{f} = {want} (")),
            "{got}, want {want}"
        );
    }
}

#[test]
fn formulas_nested_too_deeply_are_refused() {
    let deep = |n| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    assert!(translate(&deep(100_000)).is_err());
    assert!(translate(&deep(50)).is_ok());
}
