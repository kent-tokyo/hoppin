use super::*;

#[test]
fn only_plain_values_are_taken() {
    for ok in ["", "202611", "2026-11-01", "東京", "a_b.c", "12:30", "1,2"] {
        assert!(check_value("X", ok).is_ok(), "{ok}");
    }
    for bad in [
        "1 or 1", "x'y", "../x", "a..b", "a/b", "a\\b", "${HOME}", "a;b", "--x", "-rf", "1--",
        "$(x)", "a\nb", "%PATH%",
    ] {
        assert!(check_value("X", bad).is_err(), "{bad}");
    }
}
