use super::*;

fn w(s: &str) -> Wide {
    Wide::parse(s).unwrap_or_else(|| panic!("{s}"))
}

const MAX: &str = "99999999999999999999999999999999999999";

#[test]
fn reads_up_to_38_digits_and_never_rounds() {
    assert_eq!(w(MAX).to_string(), MAX);
    assert_eq!(w("-0.000").to_string(), "0.000");
    assert_eq!(w("1.50").to_string(), "1.50");
    assert_eq!(
        w("0.00000000000000000000000000000000000001").to_string(),
        "0.00000000000000000000000000000000000001"
    );
    // Zeros at the end are dropped only to fit.
    assert_eq!(
        w("123456789012345678901234567890.1000000000000").to_string(),
        "123456789012345678901234567890.10000000"
    );
    assert!(Wide::parse(&format!("{MAX}9")).is_none());
    assert!(Wide::parse("0.000000000000000000000000000000000000001").is_none());
    for bad in ["", "-", ".", "1e5", "1,5", "a"] {
        assert!(Wide::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn adds_and_multiplies_exactly_or_not_at_all() {
    assert_eq!(w(MAX).add(w(MAX).neg()).unwrap().to_string(), "0");
    assert_eq!(w(MAX).add(w("1")), Err(Error::TooLong));
    assert_eq!(w(MAX).add(w("0.1")), Err(Error::TooLong));
    assert_eq!(
        w("12345678901234567890.12")
            .add(w("0.000000000000000001"))
            .unwrap()
            .to_string(),
        "12345678901234567890.120000000000000001"
    );
    assert_eq!(
        w("12345678901234567.89")
            .mul(w("98765432109876543.21"))
            .unwrap()
            .to_string(),
        "1219326311370217952237463801111263.5269"
    );
    assert_eq!(w(MAX).mul(w("10")), Err(Error::TooLong));
    assert!(Wide::parse("100000000000000000000000000000000000000").is_none());
}

#[test]
fn divides_to_ten_places_or_the_leading_digits() {
    let div = |a: &str, b: &str| w(a).div(w(b), 10).map(|q| q.to_string());
    assert_eq!(div("1", "3").unwrap(), "0.3333333333");
    assert_eq!(div("-2", "3").unwrap(), "-0.6666666667");
    assert_eq!(
        div("1", "3000000000000").unwrap(),
        "0.0000000000003333333333"
    );
    assert_eq!(div("10", "4").unwrap(), "2.5");
    assert_eq!(div("0", "7").unwrap(), "0");
    // Too large for ten places: as many as fit.
    assert_eq!(
        div("10000000000000000000000000000000000", "3").unwrap(),
        "3333333333333333333333333333333333.3333"
    );
    assert_eq!(div(MAX, "0.1"), Err(Error::TooLong));
    assert_eq!(
        div("0.00000000000000000000000000000000000001", MAX),
        Err(Error::TooSmall)
    );
}

/// What an expression of the columns `a` and `b` gives, or its error.
fn calculated(expression: &str, a: &str, b: &str) -> Result<String, String> {
    use hoppin_core::data::{DataType, Field, Schema, Value};
    let ty = DataType::Decimal {
        precision: 38,
        scale: 0,
    };
    let mut x = crate::expr::parse(expression)?;
    x.resolve(&Schema::new(vec![Field::new("a", ty), Field::new("b", ty)]))?;
    let row = [a, b].map(|v| Value::Decimal(v.into()));
    Ok(x.value(&row)?.to_string())
}

#[test]
fn the_ends_of_38_digits() {
    let max = "9".repeat(38);
    let max = max.as_str();
    let below = format!("-{max}");
    let tiny = format!("0.{}1", "0".repeat(37));
    let tiny = tiny.as_str();
    let less = format!("-{tiny}");
    let half = format!("{}.5", "9".repeat(37));
    let carried = format!("1{}", "0".repeat(37));
    let even = "1234567890123456789012345678901234566.5";
    let odd = "1234567890123456789012345678901234567.5";
    let padded = format!("{max}.00");
    for (expression, a, b, want) in [
        ("a + 0", max, "0", max),
        ("abs(a)", &below, "0", max),
        ("a * b", max, "1", max),
        ("a / b", max, "1", max),
        ("round(a)", max, "0", max),
        ("to_number(a)", max, "0", max),
        ("to_text(a, 2)", max, "0", &padded),
        // A carry may use the last digit.
        ("round(a)", &half, "0", &carried),
        ("round_half_even(a)", even, "0", &even[..37]),
        (
            "round_half_even(a)",
            odd,
            "0",
            "1234567890123456789012345678901234568",
        ),
        // 38 places.
        ("round(a, 38)", tiny, "0", tiny),
        ("round(a, 37)", tiny, "0", "0"),
        ("ceil(a)", tiny, "0", "1"),
        ("floor(a)", tiny, "0", "0"),
        ("ceil(a)", &less, "0", "0"),
        ("floor(a)", &less, "0", "-1"),
        ("b / a", max, "1", tiny),
        // Quotients that do not fit in 28 digits keep their 10 places.
        (
            "a / b",
            "1000000000000000000000",
            "3",
            "333333333333333333333.3333333333",
        ),
        (
            "a / b",
            "2",
            "3000000000000000000000",
            "0.0000000000000000000006666666667",
        ),
    ] {
        let got = calculated(expression, a, b);
        // `37` places of 0 are 0.
        let got = got.map(|g| {
            if g.contains('.') && g.trim_end_matches(['0', '.']).is_empty() {
                "0".into()
            } else {
                g
            }
        });
        assert_eq!(got.as_deref(), Ok(want), "{expression}: a={a} b={b}");
    }
    for (expression, a, b) in [
        ("a + b", max, "1"),
        ("a - b", &below, "1"),
        ("a + b", max, "0.1"),
        ("a * b", max, "10"),
        ("a * b", tiny, tiny),
        ("round(a, -1)", max, "0"),
        ("a + 0", "1000000000000000000000000000000000000000", "0"),
    ] {
        let got = calculated(expression, a, b);
        assert!(got.is_err(), "{expression}: a={a} b={b}: {got:?}");
    }
}
