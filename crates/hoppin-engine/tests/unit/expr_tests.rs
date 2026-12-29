use super::*;
use hoppin_core::data::{DataType, Field};

fn schema() -> Schema {
    Schema::new(
        ["金額", "区分", "備考", "有効", "売上 日"]
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    )
}

fn check(cond: &str, row: &[Value]) -> Result<bool, String> {
    let mut e = parse(cond)?;
    e.resolve(&schema())?;
    e.eval(row)
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

#[test]
fn conditions() {
    let row = [t("▲1,234"), t("A"), Value::Null, t("Y"), t("2026-11-30")];
    for (cond, want) in [
        ("金額 < 0", true),
        ("金額 >= -1234", true),
        ("金額 = -1234.00", true),
        ("区分 = 'A' and 金額 < 0", true),
        ("区分 in (\"B\", \"C\")", false),
        ("区分 not in (\"B\", \"C\")", true),
        ("備考 is null", true),
        ("備考 is not null or 区分 <> 'A'", false),
        ("not (区分 = 'A')", false),
        ("備考 = 'x'", false),
        ("有効", true),
        (
            "`売上 日` >= '2026-11-01' AND `売上 日` starts with '2026-11'",
            true,
        ),
        ("区分 contains 'A' and 区分 not ends with 'B'", true),
        ("金額 * 2 < -2000", true),
        ("abs(金額) > 1000 and length(区分) = 1", true),
    ] {
        assert_eq!(check(cond, &row), Ok(want), "{cond}");
    }
}

#[test]
fn if_error_takes_the_second_value_when_the_first_fails() {
    let row = [t("▲1,234"), t("A"), Value::Null, t("Y"), t("2026-11-30")];
    assert_eq!(check("if_error(1 / 0, -1) = -1", &row), Ok(true));
    assert_eq!(check("if_error(金額, 0) < 0", &row), Ok(true));
    assert_eq!(check("if_error(備考, 'x') is null", &row), Ok(true));
}

#[test]
fn row_errors() {
    let row = [t("abc"), t("A"), Value::Null, t("maybe"), t("")];
    let e = check("金額 > 0", &row).unwrap_err();
    assert!(e.contains("column `金額` is `abc`, not a number"), "{e}");
    assert!(
        check("有効", &row)
            .unwrap_err()
            .contains("not true or false")
    );
}

#[test]
fn expressions_too_deep_to_walk_are_refused() {
    // On a thread as small as the server's.
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let n = 100_000;
            for text in [
                format!("{}1{}", "(".repeat(n), ")".repeat(n)),
                format!("{}true", "not ".repeat(n)),
                format!("{}1", "- ".repeat(n)),
                vec!["1"; n].join(" + "),
                vec!["1"; n].join(" * "),
            ] {
                assert!(parse(&text).is_err());
            }
            parse(&format!("{}1{}", "(".repeat(90), ")".repeat(90))).unwrap();
            let calls = "hop_js('add', ".repeat(95);
            let calls = parse(&format!("{calls}'a'{}", ", 'b')".repeat(95))).unwrap();
            assert!(calls.value(&[]).is_ok());
            let long = parse(&vec!["1"; 500].join(" + ")).unwrap();
            assert!(long.value(&[]).is_ok());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn friendly_parse_errors() {
    for (cond, msg) in [
        ("", "empty"),
        ("金額 >", "missing at the end"),
        ("金額 = 'x", "missing its closing '"),
        ("(金額 > 0", "expected `)`"),
        ("金額 > 0 区分 = 'A'", "join conditions with `and`"),
        ("金額 = null", "is null"),
        ("区分 in 'A'", "expected `(`"),
        ("rond(金額)", "did you mean `round`"),
        ("case 金額 end", "expected `when`"),
    ] {
        let e = parse(cond).unwrap_err();
        assert!(e.contains(msg), "{cond}: {e}");
    }
    let mut e = parse("金頟 > 0").unwrap();
    let err = e.resolve(&schema()).unwrap_err();
    assert!(err.contains("did you mean `金額`"), "{err}");
    let mut e = parse("金額*2").unwrap();
    let err = e.resolve(&schema()).unwrap_err();
    assert!(err.contains("put spaces around `*`: `金額 * 2`"), "{err}");
}

fn calc(expr: &str, row: &[Value]) -> Result<Value, String> {
    let mut e = parse(expr)?;
    e.resolve(&schema())?;
    e.value(row).map(|v| v.into_owned())
}

#[test]
fn decimals_are_written_as_display_writes_them() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for i in 0..200_000u32 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // Short and long mantissas, both signs, every scale.
        let mantissa = i128::from(state >> (state % 64)) * if i % 2 == 0 { 1 } else { -1 };
        let d = Decimal::from_i128_with_scale(mantissa, i % 29);
        assert_eq!(dec_string(d), d.to_string());
    }
    for scale in 0..29 {
        for m in [0, 1, -1, 10, -100, i128::from(u64::MAX), -(1i128 << 95) + 1] {
            let d = Decimal::from_i128_with_scale(m, scale);
            assert_eq!(dec_string(d), d.to_string());
        }
    }
    assert_eq!(
        dec_string(-Decimal::new(0, 2)),
        (-Decimal::new(0, 2)).to_string()
    );
}

#[test]
fn arithmetic() {
    let row = [t("1,234"), t("3"), Value::Null, t("0"), t("x")];
    let d = |s: &str| Value::Decimal(s.into());
    assert_eq!(calc("金額 * 1.1", &row), Ok(d("1357.4")));
    assert_eq!(calc("金額 + 区分 * 2", &row), Ok(Value::Int(1240)));
    assert_eq!(calc("(金額 + 区分) * 2", &row), Ok(Value::Int(2474)));
    assert_eq!(calc("金額 - -1", &row), Ok(Value::Int(1235)));
    assert_eq!(calc("10 / 3", &row), Ok(d("3.3333333333")));
    assert_eq!(calc("10 / 4", &row), Ok(d("2.5")));
    assert_eq!(calc("7 % 3", &row), Ok(Value::Int(1)));
    assert_eq!(calc("金額 + 備考", &row), Ok(Value::Null));
    assert_eq!(calc("0.1 + 0.2", &row), Ok(d("0.3")));
    // Numbers as conditions: true unless zero (Hop's Formula AND(2; 3)).
    assert_eq!(calc("2 and 0.5", &row), Ok(Value::Bool(true)));
    assert_eq!(calc("2 and 0.0", &row), Ok(Value::Bool(false)));
    assert_eq!(calc("-3 or 0", &row), Ok(Value::Bool(true)));
    assert_eq!(
        calc("9223372036854775807 + 1", &row),
        Ok(d("9223372036854775808"))
    );
    assert!(
        calc("金額 / 有効", &row)
            .unwrap_err()
            .contains("division by zero (column `有効` is 0)")
    );
    assert!(
        calc("`売上 日` + 1", &row)
            .unwrap_err()
            .contains("column `売上 日` is `x`, not a number")
    );
    assert_eq!(calc("区分 || '-' || 備考", &row), Ok(t("3-")));
    assert_eq!(calc("金額 > 1000", &row), Ok(Value::Bool(true)));
    assert_eq!(
        calc(
            "case when 金額 > 1000 then '大' when 金額 > 100 then '中' else '小' end",
            &row
        ),
        Ok(t("大"))
    );
}

#[test]
fn types() {
    let s = Schema::new(vec![
        Field::new("数量", DataType::Integer),
        Field::new(
            "単価",
            DataType::Decimal {
                precision: 12,
                scale: 2,
            },
        ),
        Field::new("名", DataType::String),
        Field::new("日", DataType::Date),
    ]);
    let ty = |e: &str| {
        let mut x = parse(e).unwrap();
        x.resolve(&s).unwrap();
        x.data_type()
    };
    let dec = |scale| DataType::Decimal {
        precision: 38,
        scale,
    };
    assert_eq!(ty("数量 * 2"), DataType::Integer);
    assert_eq!(ty("数量 * 単価"), dec(2));
    assert_eq!(ty("単価 * 1.08"), dec(4));
    assert_eq!(ty("数量 / 2"), dec(10));
    assert_eq!(ty("名 || 数量"), DataType::String);
    assert_eq!(ty("coalesce(数量, '0')"), DataType::Integer);
    assert_eq!(ty("coalesce(数量, 'なし')"), DataType::String);
    assert_eq!(ty("coalesce(日, '2026-01-01')"), DataType::Date);
    assert_eq!(ty("case when 数量 > 1 then 単価 else 0 end"), dec(2));
    assert_eq!(ty("数量 > 1"), DataType::Boolean);
}

#[test]
fn decimals() {
    assert_eq!(decimal_cmp("10", "9.99"), Ordering::Greater);
    assert_eq!(decimal_cmp("-0", "0.0"), Ordering::Equal);
    assert_eq!(decimal_cmp("-2", "-10"), Ordering::Greater);
    assert_eq!(
        decimal_cmp("12345678901234567.1", "12345678901234567.09"),
        Ordering::Greater
    );
}

/// What the Lean model of `formal/decimal/` is compared with: the normal form
/// and the order of two plain decimals of any length.
#[test]
fn decimal_cases() {
    use hoppin_core::sql::canonical;
    use std::fmt::Write as _;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut number = move || {
        let sign = ["", "", "-", "+"][below(4) as usize];
        // Few digits, so that equal and neighbouring numbers are common,
        // and now and then far more than any decimal type holds.
        let long = if below(5) == 0 { 60 } else { 3 };
        let mut digits = |least: u64| -> String {
            (0..least + below(long))
                .map(|_| char::from(b"0001259"[below(7) as usize]))
                .collect()
        };
        let int = digits(1);
        let frac = digits(0);
        let point = if frac.is_empty() { "" } else { "." };
        format!("{sign}{int}{point}{frac}")
    };
    let mut cases = String::new();
    for _ in 0..20000 {
        let (a, b) = (number(), number());
        // `decimal_cmp` reads what Hoppin writes, which has no `+`.
        let plain = |s: &str| s.trim_start_matches('+').to_string();
        let order = decimal_cmp(&plain(&a), &plain(&b)) as i8;
        assert_eq!(order == 0, canonical(&a) == canonical(&b), "{a} and {b}");
        writeln!(
            cases,
            "{a}\t{b}\t{}\t{}\t{order}",
            canonical(&a),
            canonical(&b)
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_DECIMAL_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
