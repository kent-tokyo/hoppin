use super::*;
use crate::expr::parse;
use hoppin_core::data::{Field, Schema};

fn schema() -> Schema {
    Schema::new(vec![
        Field::new("名", DataType::String),
        Field::new(
            "金額",
            DataType::Decimal {
                precision: 12,
                scale: 2,
            },
        ),
        Field::new("日", DataType::Date),
        Field::new("空", DataType::String),
        Field::new("数", DataType::Integer),
    ])
}

fn row() -> Vec<Value> {
    vec![
        Value::Text("　山田 太郎 ".into()),
        Value::Decimal("1234.565".into()),
        Value::Date(Date::new(2024, 1, 31).unwrap()),
        Value::Null,
        Value::Int(-7),
    ]
}

fn calc(e: &str) -> Value {
    let mut x = parse(e).unwrap_or_else(|err| panic!("{e}: {err}"));
    x.resolve(&schema())
        .unwrap_or_else(|err| panic!("{e}: {err}"));
    x.value(&row())
        .unwrap_or_else(|err| panic!("{e}: {err}"))
        .into_owned()
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn javascript_string_operations_preserve_hop_semantics() {
    let cases = [
        ("js_length('A😀B')", Value::Int(4)),
        ("js_substring('abcdef', 4, 1)", Value::Text("bcd".into())),
        ("js_substring('A😀B', 1, 3)", Value::Text("😀".into())),
        ("js_char_at('abc', 9)", Value::Text("".into())),
        ("js_char_at('abc')", Value::Text("a".into())),
        ("js_index_of('A😀B😀', 'B')", Value::Int(3)),
        ("js_index_of('abcabc', 'a', 2)", Value::Int(3)),
        ("js_index_of('abc', '', 99)", Value::Int(3)),
        ("js_includes('abc', 'bc')", Value::Bool(true)),
        ("js_starts_with('abc', 'ab')", Value::Bool(true)),
        ("js_ends_with('abc', 'bc')", Value::Bool(true)),
        ("js_replace('a-a-a', '-', 'X')", Value::Text("aXa-a".into())),
        ("js_replace('abc', '', 'X')", Value::Text("Xabc".into())),
        ("js_replace('abc', 'b', '$&$$')", Value::Text("ab$c".into())),
        ("js_replace('abc', 'b', '$`')", Value::Text("aac".into())),
    ];
    for (expression, expected) in cases {
        assert_eq!(calc(expression), expected, "{expression}");
    }
    for expression in [
        "js_substring('😀', 0, 1)",
        "js_char_at('😀', 0)",
        "js_length(null)",
    ] {
        let mut parsed = parse(expression).unwrap();
        parsed.resolve(&schema()).unwrap();
        assert!(parsed.value(&row()).is_err(), "{expression}");
    }
}

#[test]
fn zoned_time_preserves_constant_and_per_row_timezones() {
    let instant = "2026-12-20T15:00:00.012Z";
    assert_eq!(
        calc(&format!(
            "format_date(zoned_time('Asia/Tokyo', '{instant}'), 'yyyy/MM/dd HH:mm:ss.SSS')"
        )),
        t("2026/12/21 00:00:00.012")
    );
    let mut expr = parse(&format!(
        "format_date(zoned_time(名, '{instant}'), 'yyyy/MM/dd HH:mm:ss.SSS')"
    ))
    .unwrap();
    expr.resolve(&schema()).unwrap();
    let mut values = row();
    values[0] = t("Asia/Tokyo");
    assert_eq!(
        expr.value(&values).unwrap().into_owned(),
        t("2026/12/21 00:00:00.012")
    );
    values[0] = t("Asia/Shanghai");
    assert_eq!(
        expr.value(&values).unwrap().into_owned(),
        t("2026/12/20 23:00:00.012")
    );
    values[0] = t("Invalid/Zone");
    assert!(
        expr.value(&values)
            .unwrap_err()
            .to_string()
            .contains("unknown time zone")
    );
}

#[test]
fn hop_empty_to_null_preserves_nonempty_and_nontext_values() {
    assert_eq!(calc("hop_empty_to_null('')"), Value::Null);
    assert_eq!(calc("hop_empty_to_null(' ')"), t(" "));
    assert_eq!(calc("hop_empty_to_null(空)"), Value::Null);
    assert_eq!(calc("hop_empty_to_null(数)"), Value::Int(-7));
    assert_eq!(
        calc("coalesce(hop_empty_to_null(''), 'fallback')"),
        t("fallback")
    );
}

#[test]
fn json_value() {
    let doc = r#"'{"a":{"b":[1,{"c":"x"},3]},"n":null,"k y":true}'"#;
    assert_eq!(calc(&format!("json_value({doc}, '$.a.b[1].c')")), t("x"));
    assert_eq!(calc(&format!("json_value({doc}, 'a.b[-1]')")), t("3"));
    assert_eq!(
        calc(&format!("json_value({doc}, '$.a.b')")),
        t("[1,{\"c\":\"x\"},3]")
    );
    assert_eq!(calc(&format!("json_value({doc}, \"$['k y']\")")), t("true"));
    assert_eq!(calc(&format!("json_value({doc}, '$.n')")), Value::Null);
    assert_eq!(calc(&format!("json_value({doc}, '$.none.x')")), Value::Null);
    assert_eq!(calc("json_value(空, '$.a')"), Value::Null);
    assert!(json_path("$.a[*].b").is_err());
    assert!(json_path("$..b").is_err());
    assert!(json_path("$.a.length()").is_err());
}

#[test]
fn checksums() {
    assert_eq!(calc("md5('abc')"), t("900150983cd24fb0d6963f7d28e17f72"));
    assert_eq!(
        calc("md5('a', 'bc')"),
        t("900150983cd24fb0d6963f7d28e17f72")
    );
    assert_eq!(
        calc("sha1('abc')"),
        t("a9993e364706816aba3e25717850c26c9cd0d89d")
    );
    assert_eq!(
        calc("sha256('abc')"),
        t("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(calc("crc32('abc')"), Value::Int(0x352441c2));
    assert_eq!(calc("adler32('abc')"), Value::Int(0x024d0127));
}

#[test]
fn text() {
    assert_eq!(calc("trim(名)"), t("山田 太郎"));
    assert_eq!(calc("upper('abc') || lower('DEF')"), t("ABCdef"));
    assert_eq!(calc("initcap('hello wORLD')"), t("Hello World"));
    assert_eq!(calc("length(trim(名))"), Value::Int(5));
    assert_eq!(calc("left('東京都港区', 3)"), t("東京都"));
    assert_eq!(calc("right('東京都港区', 2)"), t("港区"));
    assert_eq!(calc("substr('ABCDEF', 2, 3)"), t("BCD"));
    assert_eq!(calc("substr('ABCDEF', 4)"), t("DEF"));
    assert_eq!(calc("replace('03-1234-5678', '-', '')"), t("0312345678"));
    assert_eq!(
        calc("regex_replace('Tel: 03-1234', '[^0-9]', '')"),
        t("031234")
    );
    assert_eq!(calc("vector_text('[1, 2.5,3]')"), t("[1.0,2.5,3.0]"));
    // Random values: new for each call.
    let Value::Float(r) = calc("random()") else {
        panic!("random() is a number")
    };
    assert!((0.0..1.0).contains(&r));
    let Value::Text(u) = calc("uuid()") else {
        panic!("uuid() is text")
    };
    assert_eq!(u.len(), 36);
    assert_eq!(&u[14..15], "4");
    assert_ne!(calc("uuid()"), calc("uuid()"));
    let Value::Text(r) = calc("random_text()") else {
        panic!("random_text() is text")
    };
    assert_eq!(r.len(), 26);
    assert!(matches!(calc("random_int()"), Value::Int(_)));
    // Empty matches next to another match count, as in Java and Python.
    assert_eq!(calc(r"regex_replace('a b', '\s*', ' ')"), t(" a  b "));
    assert_eq!(calc("regex_replace('x1', '([0-9])', '<$1>')"), t("x<1>"));
    assert_eq!(
        calc("regex_replace('x1', '([0-9])', '$1\\', true)"),
        t("x$1\\")
    );
    assert_eq!(
        calc("regex_match('AB123', '^[A-Z]+[0-9]+$')"),
        Value::Bool(true)
    );
    assert_eq!(
        calc("regex_extract('大阪府大阪市', '(東京都|大阪府)')"),
        t("大阪府")
    );
    assert_eq!(calc("pad_left('42', 5, '0')"), t("00042"));
    assert_eq!(calc("pad_right('ab', 4)"), t("ab  "));
    assert_eq!(calc("concat('a', 空, 'b')"), t("ab"));
    assert_eq!(calc("only_digits('A1-2b3')"), t("123"));
    assert_eq!(calc("split_part('a,b,c', ',', 2)"), t("b"));
    assert_eq!(calc("split_part('a,b', ',', 5)"), Value::Null);
    assert_eq!(
        calc("normalize_width('ＡＢＣ１２３ｱｲｳ')"),
        t("ABC123アイウ")
    );
    assert_eq!(calc("trim(空)"), Value::Null);
}

#[test]
fn hop_xml_operations_match_xml10_and_hop_cdata() {
    assert_eq!(
        hop_escape_xml10("<&>\"'\u{0}\t\n\r\u{7f}\u{85}\u{86}\u{9f}\u{fffe}東京😀"),
        "&lt;&amp;&gt;&quot;&apos;\t\n\r&#127;\u{85}&#134;&#159;東京😀"
    );
    assert_eq!(calc("hop_escape_xml10(空)"), Value::Null);
    assert_eq!(calc("hop_xml_cdata(空)"), Value::Null);
    assert_eq!(calc("hop_xml_cdata('')"), Value::Text(String::new()));
    assert_eq!(
        calc("hop_xml_cdata('a]]>b')"),
        Value::Text("<![CDATA[a]]>b]]>".into())
    );
}

#[test]
fn hop_string_cut_uses_java_positions_and_boundaries() {
    let cases = [
        (2, 5, Some("大阪京")),
        (0, 0, Some("東京大阪京都")),
        (2, 0, None),
        (10, 12, None),
        (4, 2, None),
        (0, -3, Some("阪京都")),
        (-1, -3, Some("阪京")),
        (-3, -1, None),
        (-99, -100, None),
        (-1, -99, Some("東京大阪京")),
        (1, -2, Some("東京大阪京都")),
        (-1, 2, Some("東京大阪京都")),
    ];
    for (from, to, expected) in cases {
        let value = hop_string_cut("東京大阪京都", from, to).unwrap();
        assert_eq!(
            value,
            expected.map_or(Value::Null, |v| Value::Text(v.into())),
            "{from}, {to}"
        );
    }
    assert_eq!(
        hop_string_cut("𠮷野", 0, 2).unwrap(),
        Value::Text("𠮷".into())
    );
    assert!(
        hop_string_cut("𠮷野", 0, 1)
            .unwrap_err()
            .contains("surrogate")
    );
    assert!(hop_string_cut("abc", 0, i32::MIN as i64).is_err());
    assert_eq!(calc("hop_string_cut(空, 0, -1)"), Value::Null);
    assert_eq!(
        calc("hop_string_cut('', 0, -1)"),
        Value::Text(String::new())
    );
}

#[test]
fn hop_padding_repeats_full_filler_and_uses_utf16_units() {
    assert_eq!(calc("hop_pad_left('12', 5, 'ab')"), t("bab12"));
    assert_eq!(calc("hop_pad_right('12', 5, 'ab')"), t("12aba"));
    assert_eq!(calc("hop_pad_left('12', 5, ' 0')"), t("0 012"));
    assert_eq!(calc("hop_pad_right('', 5, '0')"), t(""));
    assert_eq!(calc("hop_pad_left('12', 5, '')"), t("12"));
    assert_eq!(calc("hop_pad_left('😀', 3, 'x')"), t("x😀"));
    let err = |source: &str| {
        let mut expr = parse(source).unwrap();
        expr.resolve(&schema()).unwrap();
        expr.value(&row()).unwrap_err()
    };
    assert!(err("hop_pad_left('1', 2, '😀')").contains("surrogate"));
    assert!(err("hop_pad_right('1', 1000001, 'x')").contains("1000000"));
}

#[test]
fn numbers() {
    let d = |s: &str| Value::Decimal(s.into());
    assert_eq!(calc("round(金額, 2)"), d("1234.57"));
    assert_eq!(calc("round(-2.5)"), d("-3"));
    assert_eq!(calc("round_half_even(2.5)"), d("2"));
    let t = |s: &str| Value::Text(s.into());
    assert_eq!(calc("to_text(60, 1)"), t("60.0"));
    assert_eq!(calc("to_text(2.25, 1)"), t("2.2"));
    assert_eq!(calc("to_text(-0.5, 3)"), t("-0.500"));
    assert_eq!(calc("to_text(1234.5, 0)"), t("1234"));
    assert_eq!(calc("round_up(1.21, 1)"), d("1.3"));
    assert_eq!(calc("round_up(-1.21, 1)"), d("-1.3"));
    assert_eq!(calc("round_down(1.29, 1)"), d("1.2"));
    assert_eq!(calc("power(2, 10)"), Value::Int(1024));
    assert_eq!(calc("power(0.1, 3)"), d("0.001"));
    assert_eq!(calc("power(4, 0.5)"), Value::Float(2.0));
    assert_eq!(
        calc("make_date(2026, 2, 28)"),
        Value::Date(Date::new(2026, 2, 28).unwrap())
    );
    assert!(matches!(calc("today()"), Value::Date(_)));
    assert_eq!(calc("round(1234, -2)"), Value::Int(1200));
    assert_eq!(calc("floor(金額)"), d("1234"));
    assert_eq!(calc("ceil(金額)"), d("1235"));
    assert_eq!(calc("abs(数)"), Value::Int(7));
    assert_eq!(calc("mod(数, 3)"), Value::Int(-1));
    assert_eq!(calc("to_number('▲1,200')"), d("-1200"));
    assert_eq!(calc("to_integer('12')"), Value::Int(12));
    assert_eq!(calc("to_boolean('N')"), Value::Bool(false));
    assert_eq!(calc("to_float('12.34')"), Value::Float(12.34));
    assert_eq!(calc("to_boolean(空)"), Value::Null);
    assert_eq!(calc("coalesce(空, 名, 'x')"), t("　山田 太郎 "));
    assert_eq!(calc("coalesce(空, '0') "), t("0"));
    assert_eq!(calc("null_if(数, -7)"), Value::Null);
    assert_eq!(calc("if(数 < 0, '返品', '売上')"), t("返品"));
}

#[test]
fn nan_survives_rounding_and_numeric_text_format() {
    let schema = Schema::new(vec![Field::new("x", DataType::Float)]);
    let row = [Value::Float(f64::NAN)];
    let mut rounded = parse("round(x, 2)").unwrap();
    rounded.resolve(&schema).unwrap();
    assert!(matches!(rounded.value(&row).unwrap().as_ref(), Value::Float(v) if v.is_nan()));
    let mut formatted = parse("to_text(round(x, 2), 2)").unwrap();
    formatted.resolve(&schema).unwrap();
    assert_eq!(
        formatted.value(&row).unwrap().as_ref(),
        &Value::Text("NaN".into())
    );
}

#[test]
fn hop_timestamp_accepts_standard_jdbc_before_mask() {
    let jdbc = calc("hop_to_timestamp('2026-01-02 03:04:05.123', 'MM-dd-yyyy HH:mm:ss')");
    let masked = calc("hop_to_timestamp('01-02-2026 03:04:05', 'MM-dd-yyyy HH:mm:ss')");
    assert_eq!(jdbc.to_string(), "2026-01-02 03:04:05.123");
    assert_eq!(masked.to_string(), "2026-01-02 03:04:05");
    assert_eq!(
        calc("hop_to_timestamp('2026-1-2 1:2:3.004', 'MM-dd-yyyy HH:mm:ss')").to_string(),
        "2026-01-02 01:02:03.004"
    );
    let mut ordinary = parse("to_timestamp('2026-01-02 03:04:05', 'MM-dd-yyyy HH:mm:ss')").unwrap();
    ordinary.resolve(&schema()).unwrap();
    assert!(ordinary.value(&row()).is_err());
    assert!(hop_jdbc_timestamp("2026-02-30 03:04:05").is_none());
    assert!(hop_jdbc_timestamp("2026-01-02T03:04:05").is_none());
    assert!(hop_jdbc_timestamp("2026-01-02 03:04:60").is_none());
    assert!(hop_jdbc_timestamp("2026-001-02 03:04:05").is_none());
    assert!(hop_jdbc_timestamp("2026-01-02 03:04").is_none());
    assert!(hop_jdbc_timestamp("2026-01-02 03:04:05.").is_none());
    assert!(hop_jdbc_timestamp("2026-01-02 03:04:05.1234567890").is_none());
    let mut invalid = parse("hop_to_timestamp('bad', 'MM-dd-yyyy HH:mm:ss')").unwrap();
    invalid.resolve(&Schema::new(vec![])).unwrap();
    assert!(invalid.value(&[]).is_err());
}

#[test]
fn hop_week_year_uses_explicit_locale_rules() {
    // Expected values were produced by java.util.GregorianCalendar.
    for (date, first, minimum, expected) in [
        ("2021-01-01", 7, 1, 1),
        ("2021-01-03", 7, 1, 2),
        ("2021-01-03", 1, 4, 53),
        ("2020-12-31", 7, 1, 1),
        ("2020-12-31", 1, 4, 53),
        ("2016-01-01", 1, 4, 53),
        ("2000-12-31", 7, 1, 1),
        ("2100-01-01", 3, 7, 52),
        ("1900-01-01", 7, 1, 1),
    ] {
        assert_eq!(
            hop_week_of_year(parse_date(date).unwrap(), first, minimum),
            expected,
            "{date}, {first}, {minimum}"
        );
    }
    assert_eq!(calc("hop_week_of_year('2021-01-03', 7, 1)"), Value::Int(2));
    assert_eq!(calc("hop_week_of_year('2021-01-03', 1, 4)"), Value::Int(53));
    assert_eq!(calc("hop_week_of_year(空, 7, 1)"), Value::Null);
    let mut expr = parse("hop_week_of_year('2021-01-03', 0, 1)").unwrap();
    expr.resolve(&schema()).unwrap();
    assert!(expr.value(&row()).unwrap_err().contains("1 through 7"));
    assert!((1..=53).contains(&hop_week_of_year(Date::new(1, 1, 1).unwrap(), 1, 4)));
    assert!((1..=53).contains(&hop_week_of_year(Date::new(65535, 12, 31).unwrap(), 1, 4)));
}

#[test]
#[ignore = "requires HOPPIN_WEEK_PROBE generated by WeekNumberProbe.java"]
fn hop_week_year_matches_jdk_probe() {
    let path = std::env::var_os("HOPPIN_WEEK_PROBE").expect("set HOPPIN_WEEK_PROBE");
    let input = std::fs::read_to_string(path).unwrap();
    let mut count = 0;
    for line in input.lines() {
        let values: Vec<_> = line.split(',').collect();
        assert_eq!(values.len(), 4, "{line}");
        let date = parse_date(values[0]).unwrap();
        let first = values[1].parse().unwrap();
        let minimum = values[2].parse().unwrap();
        let expected: i64 = values[3].parse().unwrap();
        assert_eq!(hop_week_of_year(date, first, minimum), expected, "{line}");
        count += 1;
    }
    assert_eq!(count, 11760);
}

#[test]
fn hop_date_diff_uses_signed_milliseconds_and_truncates_toward_zero() {
    let a = "'2026-01-02 00:00:00.900123'";
    let b = "'2026-01-01 23:59:59.400999'";
    for (unit, expected) in [("ms", 1500), ("s", 1), ("mn", 0), ("h", 0), ("d", 0)] {
        assert_eq!(
            calc(&format!("hop_date_diff({a}, {b}, '{unit}')")),
            Value::Int(expected)
        );
        assert_eq!(
            calc(&format!("hop_date_diff({b}, {a}, '{unit}')")),
            Value::Int(-expected)
        );
    }
    assert_eq!(
        calc("hop_date_diff('2026-01-03 00:00:00', '2026-01-01 23:59:59', 'd')"),
        Value::Int(1)
    );
    assert_eq!(
        calc("hop_date_diff('1969-12-31 23:59:59.999', '1970-01-01 00:00:00', 'ms')"),
        Value::Int(-1)
    );
    assert_eq!(calc("hop_date_diff('not-a-date', 空, 'ms')"), Value::Null);
    let mut expr = parse("hop_date_diff('1500-01-01', '1600-01-01', 'd')").unwrap();
    expr.resolve(&schema()).unwrap();
    assert!(expr.value(&row()).unwrap_err().contains("1582"));
}

#[test]
fn dates() {
    let date = |y, m, d| Value::Date(Date::new(y, m, d).unwrap());
    assert_eq!(calc("year(日) * 100 + month(日)"), Value::Int(202401));
    assert_eq!(calc("add_months(日, 1)"), date(2024, 2, 29));
    assert_eq!(calc("add_months(日, -13)"), date(2022, 12, 31));
    assert_eq!(calc("add_days(日, 1)"), date(2024, 2, 1));
    assert_eq!(calc("add_days('2024/03/01', -1)"), date(2024, 2, 29));
    assert_eq!(calc("days_between('2024-01-01', 日)"), Value::Int(30));
    assert_eq!(calc("first_day(日)"), date(2024, 1, 1));
    assert_eq!(calc("last_day('2023-02-10')"), date(2023, 2, 28));
    assert_eq!(calc("day_of_week(日)"), Value::Int(3));
    assert_eq!(calc("week_of_year('2021-01-03')"), Value::Int(53));
    assert_eq!(calc("iso_week_year('2021-01-03')"), Value::Int(2020));
    assert_eq!(calc("iso_week_year('2019-12-30')"), Value::Int(2020));
    assert_eq!(calc("iso_week_year('2021-01-04')"), Value::Int(2021));
    assert_eq!(calc("iso_week_year(空)"), Value::Null);
    assert_eq!(calc("date_to_jde_julian('1900-01-01')"), Value::Int(1));
    assert_eq!(calc("date_to_jde_julian('1995-01-01')"), Value::Int(95001));
    assert_eq!(calc("date_to_jde_julian('2000-12-31')"), Value::Int(100366));
    assert_eq!(calc("jde_julian_to_date(100366)"), date(2000, 12, 31));
    assert_eq!(calc("jde_julian_to_date(109001)"), date(2009, 1, 1));
    assert_eq!(calc("jde_julian_to_date(1)"), date(1900, 1, 1));
    assert_eq!(calc("jde_julian_to_date(空)"), Value::Null);
    assert_eq!(calc("jde_julian_to_date('')"), Value::Null);
    for expression in [
        "date_to_jde_julian('1899-12-31')",
        "jde_julian_to_date(0)",
        "jde_julian_to_date(99366)",
        "jde_julian_to_date(366)",
        "jde_julian_to_date(100000)",
        "jde_julian_to_date(-1)",
        "jde_julian_to_date(100001.5)",
        "jde_julian_to_date(99999999999999999999.0)",
    ] {
        let mut parsed = parse(expression).unwrap();
        parsed.resolve(&schema()).unwrap();
        assert!(parsed.value(&row()).is_err(), "{expression}");
    }
    // 2026-12-18 is a Friday.
    assert_eq!(
        calc("workdays_between('2026-12-18', '2026-12-21')"),
        Value::Int(2)
    );
    assert_eq!(
        calc("workdays_between('2026-12-21', '2026-12-18')"),
        Value::Int(-2)
    );
    assert_eq!(
        calc("workdays_between('2026-12-19', '2026-12-20')"),
        Value::Int(0)
    );
    assert_eq!(
        calc("workdays_between('2026-12-01', '2026-12-31')"),
        Value::Int(23)
    );
    assert_eq!(
        calc("base64_encode('日本')"),
        Value::Text("5pel5pys".into())
    );
    assert_eq!(calc("base64_encode('ab')"), Value::Text("YWI=".into()));
    assert_eq!(calc("base64_decode('YWI')"), Value::Text("ab".into()));
    assert_eq!(
        calc("base64_decode(base64_encode('true'))"),
        Value::Text("true".into())
    );
    let mut x = parse("base64_decode('a*b')").unwrap();
    x.resolve(&schema()).unwrap();
    assert!(x.value(&row()).unwrap_err().contains("not Base64"));
    assert_eq!(calc("quarter(日)"), Value::Int(1));
    assert_eq!(calc("day_of_year('2024-12-31')"), Value::Int(366));
    assert_eq!(calc("format_date(日, 'yyyyMM')"), t("202401"));
    assert_eq!(calc("format_date(日, 'yyyy年M月d日')"), t("2024年1月31日"));
    assert_eq!(
        calc("to_date('31.01.2024', 'dd.MM.yyyy')"),
        date(2024, 1, 31)
    );
    assert_eq!(calc("to_date('令和6年1月31日')"), date(2024, 1, 31));
    assert_eq!(
        calc("format_date(add_hours(to_timestamp('2024-01-31 23:30:00'), 1), 'yyyy-MM-dd HH:mm')"),
        t("2024-02-01 00:30")
    );
}

#[test]
fn errors() {
    let err = |e: &str| {
        let mut x = match parse(e) {
            Ok(x) => x,
            Err(err) => return err,
        };
        if let Err(err) = x.resolve(&schema()) {
            return err;
        }
        x.value(&row()).unwrap_err()
    };
    assert!(err("round()").contains("round() takes 1 to 2 arguments, not 0"));
    assert!(err("left('a')").contains("for example left(コード, 3)"));
    assert!(err("year(名)").contains("year(): column `名` is `　山田 太郎 `, not a date"));
    assert!(err("regex_replace(名, 空, '')").contains("must be text in quotes"));
    assert!(err("regex_match(名, '(')").contains("bad pattern"));
    assert!(err("format_date(日, 'yyyy-QQ')").contains("unknown letter `Q`"));
    assert!(err("to_date('2024-13-01', 'yyyy-MM-dd')").contains("does not match the pattern"));
    assert!(err("to_integer(1.5)").contains("not a whole number"));
    assert!(err("to_boolean('maybe')").contains("valid boolean"));
    assert!(err("to_float('not a number')").contains("valid float"));
}

/// Writes what the rounding functions answer, for
/// `formal/rounding/Check.lean` to compare with its model.
#[test]
fn rounding_matrix() {
    let Ok(file) = std::env::var("HOPPIN_ROUNDING_CASES") else {
        return;
    };
    // Around zero, around halves, and near the most digits a number holds.
    let mut units: Vec<i128> = (-260..=260).collect();
    for big in [10i128.pow(18), 10i128.pow(27), 7 * 10i128.pow(27)] {
        for near in [-1, 0, 1, 500, 2500] {
            units.extend([big + near, -(big + near)]);
        }
    }
    let mut out = String::new();
    for function in [
        "round",
        "round_half_even",
        "round_up",
        "round_down",
        "hop_round",
    ] {
        for places in -22i32..=4 {
            let mut x = parse(&format!("{function}(金額, {places})")).unwrap();
            x.resolve(&schema()).unwrap();
            for scale in [0u32, 1, 2, 3, 20] {
                for &n in &units {
                    let mut row = row();
                    let d = rust_decimal::Decimal::from_i128_with_scale(n, scale);
                    row[1] = Value::Decimal(d.to_string().parse().unwrap());
                    let Value::Decimal(r) = x.value(&row).unwrap().into_owned() else {
                        panic!("{function}({d}, {places}): not a decimal");
                    };
                    let r: rust_decimal::Decimal = r.to_string().parse().unwrap();
                    // In the units of the number asked about (written out,
                    // as that can be more than a decimal holds).
                    let zeros = scale.checked_sub(r.scale()).expect("no more decimals");
                    let units = match r.mantissa() {
                        0 => "0".to_string(),
                        m => format!("{m}{}", "0".repeat(zeros as usize)),
                    };
                    out.push_str(&format!("{function} {n} {scale} {places} {units}\n"));
                }
            }
        }
    }
    std::fs::write(file, out).unwrap();
}

#[test]
fn rounding_to_tens_and_more_is_exact_and_never_panics() {
    let value = |e: &str| {
        let mut x = parse(e).unwrap();
        x.resolve(&schema()).unwrap();
        x.value(&row()).map(|v| v.into_owned().to_string())
    };
    assert_eq!(
        value("round(123456789012345678901, -19)").unwrap(),
        "120000000000000000000"
    );
    assert_eq!(
        value("round_half_even(25.00000000000000000000000001, -1)").unwrap(),
        "30"
    );
    for too_large in [
        "round_up(79228162514264337593543950335, -1)",
        "round_up(79228162514264337593543950335, -18)",
        "round(9000000000000000000, -19)",
    ] {
        assert!(value(too_large).is_err(), "{too_large}");
    }
}
