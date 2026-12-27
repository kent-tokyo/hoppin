use super::*;

#[test]
fn clean_text() {
    for s in [
        "売上明細表",
        "销售明细",
        "銷售明細",
        "매출 명세",
        "Café",
        "naïve",
        "abc",
        "繝",
    ] {
        assert_eq!(check(s), None, "{s}");
    }
}

#[test]
fn utf8_read_as_cp932() {
    let utf8 = "あいうえお、カタカナ".as_bytes();
    let (wrong, _, _) = encoding_rs::SHIFT_JIS.decode(utf8);
    assert_eq!(check(&wrong), Some(Mojibake::Utf8AsShiftJis), "{wrong}");
}

#[test]
fn utf8_read_as_latin1() {
    let utf8 = "売上".as_bytes();
    let (wrong, _, _) = encoding_rs::WINDOWS_1252.decode(utf8);
    assert_eq!(check(&wrong), Some(Mojibake::Utf8AsLatin1), "{wrong}");
    assert_eq!(check("CafÃ©"), Some(Mojibake::Utf8AsLatin1));
}

#[test]
fn replacement() {
    assert_eq!(check("a\u{FFFD}b"), Some(Mojibake::ReplacementChar));
}
