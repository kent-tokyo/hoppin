//! Optional full-width / half-width normalization for Japanese business data.
//!
//! Off by default: values are kept exactly as they are in the file. When
//! enabled, `ＡＢＣ１２３` becomes `ABC123` and `ｶﾞｲﾄﾞ` becomes `ガイド`
//! (the usual rule for matching keys such as product codes and names).

use std::borrow::Cow;

/// Full-width ASCII (`！`..`～`) and the ideographic space to half-width.
pub fn halfwidth_ascii(s: &str) -> Cow<'_, str> {
    if !s.chars().any(is_fullwidth_ascii) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .map(|c| match c {
                '\u{3000}' => ' ',
                '\u{FF01}'..='\u{FF5E}' => {
                    char::from_u32(c as u32 - 0xFF01 + 0x21).expect("ASCII range")
                }
                _ => c,
            })
            .collect(),
    )
}

/// Half-width katakana (`ｱ`..`ﾝ`, `ﾞ`, `ﾟ`, `｡`, `｢`, `｣`, `､`, `･`) to
/// full-width, combining voiced sound marks: `ｶﾞ` → `ガ`, `ﾊﾟ` → `パ`.
pub fn fullwidth_katakana(s: &str) -> Cow<'_, str> {
    if !s.chars().any(|c| ('\u{FF61}'..='\u{FF9F}').contains(&c)) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let Some(full) = halfwidth_kana(c) else {
            out.push(c);
            continue;
        };
        let combined = match chars.peek() {
            Some('\u{FF9E}') => voiced(full),
            Some('\u{FF9F}') => semi_voiced(full),
            _ => None,
        };
        match combined {
            Some(v) => {
                chars.next();
                out.push(v);
            }
            None => out.push(full),
        }
    }
    Cow::Owned(out)
}

/// Both [`halfwidth_ascii`] and [`fullwidth_katakana`].
pub fn normalize_width(s: &str) -> Cow<'_, str> {
    match fullwidth_katakana(s) {
        Cow::Borrowed(b) => halfwidth_ascii(b),
        Cow::Owned(o) => Cow::Owned(halfwidth_ascii(&o).into_owned()),
    }
}

/// Characters that UTF-8 text (e.g. from a Mac) often uses but CP932 cannot
/// write, replaced with the CP932 character that looks the same and that
/// Windows / Excel use: `〜` (U+301C) → `～`, `−` (U+2212) → `－`,
/// `‖` → `∥`, `—` (U+2014) → `―`, `¢` `£` `¬` `¦` → `￠` `￡` `￢` `￤`.
/// (The "wave dash problem".)
pub fn cp932_compat(s: &str) -> Cow<'_, str> {
    let map = |c: char| match c {
        '\u{301C}' => '\u{FF5E}',
        '\u{2212}' => '\u{FF0D}',
        '\u{2016}' => '\u{2225}',
        '\u{2014}' => '\u{2015}',
        '\u{A2}' => '\u{FFE0}',
        '\u{A3}' => '\u{FFE1}',
        '\u{AC}' => '\u{FFE2}',
        '\u{A6}' => '\u{FFE4}',
        _ => c,
    };
    if s.chars().all(|c| map(c) == c) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.chars().map(map).collect())
    }
}

fn is_fullwidth_ascii(c: char) -> bool {
    c == '\u{3000}' || ('\u{FF01}'..='\u{FF5E}').contains(&c)
}

const HALFWIDTH_KANA: [char; 63] = [
    '。', '「', '」', '、', '・', 'ヲ', 'ァ', 'ィ', 'ゥ', 'ェ', 'ォ', 'ャ', 'ュ', 'ョ', 'ッ', 'ー',
    'ア', 'イ', 'ウ', 'エ', 'オ', 'カ', 'キ', 'ク', 'ケ', 'コ', 'サ', 'シ', 'ス', 'セ', 'ソ', 'タ',
    'チ', 'ツ', 'テ', 'ト', 'ナ', 'ニ', 'ヌ', 'ネ', 'ノ', 'ハ', 'ヒ', 'フ', 'ヘ', 'ホ', 'マ', 'ミ',
    'ム', 'メ', 'モ', 'ヤ', 'ユ', 'ヨ', 'ラ', 'リ', 'ル', 'レ', 'ロ', 'ワ', 'ン', '゛', '゜',
];

fn halfwidth_kana(c: char) -> Option<char> {
    let i = (c as u32).checked_sub(0xFF61)? as usize;
    HALFWIDTH_KANA.get(i).copied()
}

fn voiced(c: char) -> Option<char> {
    let v = match c {
        'カ' | 'キ' | 'ク' | 'ケ' | 'コ' | 'サ' | 'シ' | 'ス' | 'セ' | 'ソ' | 'タ' | 'チ'
        | 'ツ' | 'テ' | 'ト' | 'ハ' | 'ヒ' | 'フ' | 'ヘ' | 'ホ' => c as u32 + 1,
        'ウ' => 'ヴ' as u32,
        'ワ' => 'ヷ' as u32,
        'ヲ' => 'ヺ' as u32,
        _ => return None,
    };
    char::from_u32(v)
}

fn semi_voiced(c: char) -> Option<char> {
    match c {
        'ハ' | 'ヒ' | 'フ' | 'ヘ' | 'ホ' => char::from_u32(c as u32 + 2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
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
}
