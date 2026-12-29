use super::*;

#[test]
fn numbers_compare_digit_by_digit() {
    let n = |s: &str| norm(Some(s));
    assert_eq!(n("1.50"), n("1.5"));
    assert_eq!(n("+007"), n("7"));
    assert_eq!(n(".5"), n("0.50"));
    assert_eq!(n("-0.0"), n("0"));
    // Past the 28 places a parsed decimal keeps.
    assert_ne!(
        n("0.123456789012345678901234567891"),
        n("0.123456789012345678901234567892")
    );
    // Not a way Hoppin writes a number.
    assert_ne!(n("1_000"), n("1000"));
}

#[test]
fn natural_keys_keep_their_borders() {
    let key = |v: [&str; 2]| natural_key(v.iter().map(|s| Some(s.to_string())));
    assert_ne!(key(["a\u{1f}b", "c"]), key(["a", "b\u{1f}c"]));
}
