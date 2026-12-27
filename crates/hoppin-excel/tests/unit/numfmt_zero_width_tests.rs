use super::zero_width;

#[test]
fn only_all_zero_formats_pad() {
    assert_eq!(zero_width("000000"), Some(6));
    assert_eq!(zero_width("0000;-0000"), Some(4));
    for code in ["0", "0.00", "#,##0", "000-0000", "General", "yyyy"] {
        assert_eq!(zero_width(code), None, "{code}");
    }
}
