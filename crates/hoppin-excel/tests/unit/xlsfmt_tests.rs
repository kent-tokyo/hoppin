use super::*;

#[test]
fn biff8_strings() {
    assert_eq!(
        biff8_string(&[3, 0, 0, b'a', b'b', b'c'], true).unwrap(),
        "abc"
    );
    assert_eq!(
        biff8_string(&[1, 1, 0x74, 0x5E], false).unwrap(),
        "\u{5E74}"
    );
}

#[test]
fn biff5_shift_jis() {
    let enc = codepage_encoding(932).unwrap();
    assert_eq!(biff5_string(&[2, 0x94, 0x4E], enc).unwrap(), "年");
}
