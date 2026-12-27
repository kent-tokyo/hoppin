use super::lost;

#[test]
fn only_grouping_that_went_away_counts() {
    for (old, new) in [
        ("a + 1 * 2", "(a + 1) * 2"),
        (
            "round(to_number(a + 0 * b), 0)",
            "hop_js('to_integer', hop_js('mul', hop_js('add', hop_empty_to_null(a), 0), b))",
        ),
        (
            "round(a - 1 / 2)",
            "hop_js('round', hop_js('div', hop_js('sub', a, 1), 2))",
        ),
        ("a > 1 or b > 2 and a < 9", "(a > 1 or b > 2) and a < 9"),
    ] {
        assert!(lost(old, new), "{old} / {new}");
    }
    for (old, new) in [
        // Brackets that were kept, in either form of the converter.
        ("(a + 1) * 2", "hop_js('mul', hop_js('add', a, 1), 2)"),
        ("a || ' ' || b", "hop_js('add', a, hop_js('add', ' ', b))"),
        (
            "case when a is null then 'null' else to_text(a) end",
            "hop_js('str', a)",
        ),
        // Another formula is not a lost bracket.
        ("a + 1 * 2", "a + 3"),
    ] {
        assert!(!lost(old, new), "{old} / {new}");
    }
}
