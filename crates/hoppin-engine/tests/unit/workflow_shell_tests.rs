use super::*;

fn bytes(s: &str, e: TextEncoding) -> Vec<u8> {
    e.codec().encode(s).0.into_owned()
}

#[test]
fn output_in_the_console_code_page() {
    let sjis = bytes("処理を開始します\r\nエラー: ①", TextEncoding::ShiftJis);
    let want = "処理を開始します\r\nエラー: ①";
    assert_eq!(text_with(&sjis, None, || Some(932)), want);
    // Nothing to go by but the text.
    assert_eq!(text_with(&sjis, None, || None), want);
    assert_eq!(text_with(&sjis, None, || Some(65001)), want);
    // Half-width katakana.
    let kana = bytes("ﾌｧｲﾙ ｦ ﾖﾐﾏｽ", TextEncoding::ShiftJis);
    assert_eq!(text_with(&kana, None, || Some(932)), "ﾌｧｲﾙ ｦ ﾖﾐﾏｽ");
    let korean = bytes("처리 시작", TextEncoding::EucKr);
    assert_eq!(text_with(&korean, None, || Some(949)), "처리 시작");
}

#[test]
fn utf8_output_does_not_ask_for_the_code_page() {
    let ask = || panic!("asked");
    assert_eq!(text_with("完了\n".as_bytes(), None, ask), "完了");
    assert_eq!(text_with(b"\xEF\xBB\xBFok", None, || panic!()), "ok");
    assert_eq!(text_with(b"", None, || panic!()), "");
}

#[test]
fn output_in_two_encodings() {
    let mut mixed = bytes("開始\r\n", TextEncoding::ShiftJis);
    mixed.extend_from_slice("正常に終了\r\n".as_bytes());
    mixed.extend(bytes("終了", TextEncoding::ShiftJis));
    assert_eq!(
        text_with(&mixed, None, || Some(932)),
        "開始\r\n正常に終了\r\n終了"
    );
}

#[test]
fn a_given_encoding_is_used_as_is() {
    let utf16: Vec<u8> = "一覧\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(text(&utf16, Some(TextEncoding::Utf16Le)), "一覧");
    // `ﾃｽ` in CP932 happens to be valid UTF-8.
    let kana = bytes("ﾃｽ", TextEncoding::ShiftJis);
    assert_eq!(text(&kana, Some(TextEncoding::ShiftJis)), "ﾃｽ");
}

#[test]
fn an_unknown_code_page_is_not_guessed() {
    assert_eq!(text_with(b"caf\x82", None, || Some(437)), "caf\u{fffd}");
}

#[test]
fn reads_the_answer_of_chcp() {
    let ja = bytes("現在のコード ページ: 932\r\n", TextEncoding::ShiftJis);
    assert_eq!(last_number(&ja), Some(932));
    assert_eq!(last_number(b"Aktive Codepage: 850.\r\n"), Some(850));
    assert_eq!(last_number(b""), None);
}
