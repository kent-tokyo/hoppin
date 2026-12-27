use super::*;

#[test]
fn cp932_extensions_encode() {
    let b = encode_strict("①㈱髙﨑", TextEncoding::ShiftJis).unwrap();
    assert_eq!(b, b"\x87\x40\x87\x8A\xFB\xFC\xFA\xB1");
}

#[test]
fn unmappable_is_reported_with_position() {
    let err = encode_strict("店舗\n東京🍣店", TextEncoding::ShiftJis).unwrap_err();
    assert_eq!(err.ch, '🍣');
    assert_eq!((err.line, err.column), (2, 3));
    assert!(err.to_string().contains("U+1F363"), "{err}");
}

#[test]
fn gbk_vs_gb18030() {
    // U+20000 needs a 4-byte GB18030 sequence; GBK cannot write it.
    let err = encode_strict("𠀀", TextEncoding::Gbk).unwrap_err();
    assert!(err.to_string().contains("gb18030"), "{err}");
    assert_eq!(
        encode_strict("𠀀", TextEncoding::Gb18030).unwrap(),
        b"\x95\x32\x82\x36"
    );
}

#[test]
fn boms() {
    assert_eq!(
        encode_strict("a", TextEncoding::Utf8Bom).unwrap(),
        b"\xEF\xBB\xBFa"
    );
    assert_eq!(
        encode_strict("a", TextEncoding::Utf16Le).unwrap(),
        b"\xFF\xFEa\0"
    );
    assert_eq!(
        encode_strict("a", TextEncoding::Utf16Be).unwrap(),
        b"\xFE\xFF\0a"
    );
}

#[test]
fn long_text_grows_buffer() {
    let text = "한국어 데이터 ".repeat(10_000);
    let b = encode_strict(&text, TextEncoding::EucKr).unwrap();
    assert_eq!(crate::decode_strict(&b, TextEncoding::EucKr).unwrap(), text);
}
