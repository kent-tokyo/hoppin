use super::*;

#[test]
fn numbers_compare_digit_by_digit() {
    let n = |s: &str| norm(Some(s), Compare::default());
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
    let key = |v: [&str; 2]| natural_key(&v.map(|s| Some(s.to_string())));
    assert_ne!(key(["a\u{1f}b", "c"]), key(["a", "b\u{1f}c"]));
}

#[test]
fn null_empty_and_written_forms_are_different_keys() {
    let text = Compare {
        text: true,
        ..Compare::default()
    };
    assert_ne!(
        natural_key(&[None, Some("東京".into())]),
        natural_key(&[Some(String::new()), Some("東京".into())])
    );
    assert_ne!(norm(None, text), norm(Some(""), text));
    assert_ne!(norm(Some("001"), text), norm(Some("1"), text));
    assert_eq!(norm(Some(" A "), text), norm(Some("A"), text));
    let oracle = Compare {
        text: true,
        empty_is_null: true,
        ..Compare::default()
    };
    assert_eq!(norm(None, oracle), norm(Some(""), oracle));
    assert!(is_text("character varying") && is_text("NVARCHAR2(10)"));
    assert!(!is_text("money") && !is_text("NUMBER(10,0)"));
}

#[test]
fn trim_false_keeps_spaces_except_char_padding() {
    let text = Compare {
        text: true,
        keep_spaces: true,
        ..Compare::default()
    };
    assert_ne!(norm(Some(" A"), text), norm(Some("A"), text));
    assert_ne!(norm(Some("A "), text), norm(Some("A"), text));
    let fixed = Compare {
        fixed: true,
        ..text
    };
    assert_eq!(norm(Some("A   "), fixed), norm(Some("A"), fixed));
    assert_ne!(norm(Some(" A"), fixed), norm(Some("A"), fixed));
    // Numbers are read the same either way.
    let number = Compare {
        keep_spaces: true,
        ..Compare::default()
    };
    assert_eq!(norm(Some(" 1.50 "), number), norm(Some("1.5"), number));
    assert!(is_fixed("CHAR(3)") && is_fixed("bpchar") && is_fixed("nchar(2)"));
    assert!(!is_fixed("VARCHAR(3)") && !is_fixed("character varying") && !is_fixed("TEXT"));
}
