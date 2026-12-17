//! Heuristics for text that has already been decoded with the wrong
//! encoding ("文字化け"). Used to warn about values such as `縺ゅ≠` (UTF-8
//! read as CP932) before they reach the warehouse.

use std::fmt;

/// A kind of mojibake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mojibake {
    /// U+FFFD: bytes that could not be decoded.
    ReplacementChar,
    /// UTF-8 Japanese text decoded as CP932 / Shift_JIS (`縺`, `繧`, `繝` ...).
    Utf8AsShiftJis,
    /// UTF-8 text decoded as Latin-1 / Windows-1252 (`ã‚`, `Ã©` ...).
    Utf8AsLatin1,
}

impl fmt::Display for Mojibake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Mojibake::ReplacementChar => "contains U+FFFD (undecodable bytes)",
            Mojibake::Utf8AsShiftJis => "looks like UTF-8 text read as Shift_JIS",
            Mojibake::Utf8AsLatin1 => "looks like UTF-8 text read as Latin-1",
        })
    }
}

/// Returns the most likely kind of mojibake in `s`, if any.
pub fn check(s: &str) -> Option<Mojibake> {
    // Every kind needs one of these bytes: 縺 繧 繝 start with E7, U+FFFD
    // with EF, and a Latin-1 lead (U+00C2..U+00EF) with C3. E7 and EF only
    // ever start a character in UTF-8, so the first two kinds are matched as
    // bytes, and characters are decoded only when a C3 byte is present.
    //
    // UTF-8 hiragana / katakana start with E3 81..E3 83, which CP932 reads as
    // 縺 / 繧 / 繝. Real text almost never contains two of these.
    let b = s.as_bytes();
    let mut sjis = 0;
    let mut replacement = false;
    let mut maybe_latin = false;
    for i in memchr::memchr3_iter(0xE7, 0xEF, 0xC3, b) {
        let next = b.get(i + 1..i + 3);
        match b[i] {
            // 縺 U+7E3A, 繧 U+7E67, 繝 U+7E5D
            0xE7 => {
                if matches!(next, Some([0xB8, 0xBA] | [0xB9, 0xA7] | [0xB9, 0x9D])) {
                    sjis += 1;
                }
            }
            0xEF => replacement |= next == Some(&[0xBF, 0xBD]),
            _ => maybe_latin = true,
        }
    }
    let mut latin = 0;
    if maybe_latin {
        let mut prev = '\0';
        for c in s.chars() {
            if is_utf8_lead_as_latin1(prev) && is_continuation_as_latin1(c) {
                latin += 1;
            }
            prev = c;
        }
    }
    if sjis >= 2 {
        return Some(Mojibake::Utf8AsShiftJis);
    }
    if replacement {
        return Some(Mojibake::ReplacementChar);
    }
    if latin >= 1 {
        return Some(Mojibake::Utf8AsLatin1);
    }
    None
}

fn is_utf8_lead_as_latin1(c: char) -> bool {
    // Bytes C2..EF as Latin-1.
    matches!(c, '\u{C2}'..='\u{EF}')
}

fn is_continuation_as_latin1(c: char) -> bool {
    // Bytes 80..BF as Latin-1 (C1 controls and U+00A0..U+00BF) or as the
    // characters Windows-1252 puts in 80..9F.
    matches!(c, '\u{80}'..='\u{BF}')
        || matches!(
            c,
            '€' | '‚'
                | 'ƒ'
                | '„'
                | '…'
                | '†'
                | '‡'
                | 'ˆ'
                | '‰'
                | 'Š'
                | '‹'
                | 'Œ'
                | 'Ž'
                | '‘'
                | '’'
                | '“'
                | '”'
                | '•'
                | '–'
                | '—'
                | '˜'
                | '™'
                | 'š'
                | '›'
                | 'œ'
                | 'ž'
                | 'Ÿ'
        )
}

#[cfg(test)]
mod tests {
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
}
