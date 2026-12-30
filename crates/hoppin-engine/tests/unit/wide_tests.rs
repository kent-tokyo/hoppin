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
