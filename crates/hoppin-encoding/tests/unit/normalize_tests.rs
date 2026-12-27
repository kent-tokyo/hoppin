use super::*;

#[test]
fn ascii() {
    assert_eq!(halfwidth_ascii("ＡＢＣ－１２３　ｘ"), "ABC-123 x");
    assert!(matches!(halfwidth_ascii("ABC 売上"), Cow::Borrowed(_)));
}

#[test]
fn katakana() {
    assert_eq!(fullwidth_katakana("ｶﾞｲﾄﾞﾌﾞｯｸ"), "ガイドブック");
    assert_eq!(fullwidth_katakana("ﾊﾟﾋﾟﾌﾟﾍﾟﾎﾟ"), "パピプペポ");
    assert_eq!(fullwidth_katakana("ｳﾞｧｲｵﾘﾝ"), "ヴァイオリン");
    assert_eq!(fullwidth_katakana("ｱﾞ"), "ア゛");
    assert_eq!(fullwidth_katakana("｢ﾃｽﾄ｣､ｰ｡"), "「テスト」、ー。");
}

#[test]
fn wave_dash() {
    let fixed = cp932_compat("10〜20個 −5 ¢");
    assert_eq!(fixed, "10～20個 －5 ￠");
    assert!(crate::encode_strict("10〜20", crate::TextEncoding::ShiftJis).is_err());
    assert!(crate::encode_strict(&fixed, crate::TextEncoding::ShiftJis).is_ok());
    assert!(matches!(cp932_compat("abc"), Cow::Borrowed(_)));
}

#[test]
fn both() {
    assert_eq!(normalize_width("ｶﾌﾞｼｷｶﾞｲｼｬＡ１"), "カブシキガイシャA1");
    assert!(matches!(normalize_width("株式会社"), Cow::Borrowed(_)));
}
