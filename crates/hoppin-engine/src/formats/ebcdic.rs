//! IBM host (EBCDIC) code pages and the number formats of COBOL records,
//! for fixed-width input. The tables come from ICU (see `ebcdic/LICENSE`).

use std::sync::OnceLock;

const CP037: &[u8] = include_bytes!("ebcdic/cp037.bin");
const CP1047: &[u8] = include_bytes!("ebcdic/cp1047.bin");
const CP930: &[u8] = include_bytes!("ebcdic/cp930.bin");
const CP939: &[u8] = include_bytes!("ebcdic/cp939.bin");
const JAPANESE: &[u8] = include_bytes!("ebcdic/japanese_dbcs.bin");

/// Switches to and from double-byte characters.
const SHIFT_OUT: u8 = 0x0E;
const SHIFT_IN: u8 = 0x0F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Page {
    pub name: &'static str,
    single: &'static [u8],
    japanese: bool,
}

/// The page of an `encoding` name, or `None` for any other encoding.
pub(crate) fn page(name: &str) -> Option<Page> {
    let key: String = name
        .chars()
        .filter(|c| !matches!(c, '-' | '_'))
        .collect::<String>()
        .to_ascii_lowercase();
    let number = key.strip_prefix("cp").or_else(|| key.strip_prefix("ibm"))?;
    let (name, single, japanese) = match number {
        "37" | "037" => ("ibm037", CP037, false),
        "1047" => ("ibm1047", CP1047, false),
        "930" => ("ibm930", CP930, true),
        "939" => ("ibm939", CP939, true),
        _ => return None,
    };
    Some(Page {
        name,
        single,
        japanese,
    })
}

/// (double-byte code, character), sorted by code.
fn japanese() -> &'static [(u16, u16)] {
    static TABLE: OnceLock<Vec<(u16, u16)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        JAPANESE
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                (
                    u16::from_be_bytes([c[0], c[1]]),
                    u16::from_be_bytes([c[2], c[3]]),
                )
            })
            .collect()
    })
}

impl Page {
    fn single(&self, byte: u8) -> Option<char> {
        let at = usize::from(byte) * 2;
        match u16::from_be_bytes([self.single[at], self.single[at + 1]]) {
            0xFFFF => None,
            c => char::from_u32(c.into()),
        }
    }

    fn double(bytes: &[u8]) -> Option<char> {
        let [a, b] = bytes else { return None };
        let code = u16::from_be_bytes([*a, *b]);
        let table = japanese();
        let at = table.binary_search_by_key(&code, |p| p.0).ok()?;
        char::from_u32(table[at].1.into())
    }

    /// Text that starts in single-byte mode; Japanese pages switch to
    /// double-byte characters between shift-out and shift-in, which must
    /// both be inside the field.
    pub fn decode(&self, bytes: &[u8]) -> Option<String> {
        let mut text = String::with_capacity(bytes.len());
        let mut wide = false;
        let mut at = 0;
        while at < bytes.len() {
            match bytes[at] {
                SHIFT_OUT if self.japanese && !wide => wide = true,
                SHIFT_IN if self.japanese && wide => wide = false,
                _ if wide => {
                    text.push(Self::double(bytes.get(at..at + 2)?)?);
                    at += 1;
                }
                SHIFT_OUT | SHIFT_IN if self.japanese => return None,
                b => text.push(self.single(b)?),
            }
            at += 1;
        }
        (!wide).then_some(text)
    }

    /// Double-byte characters without shift codes (COBOL `PIC G` / `N`).
    pub fn decode_dbcs(&self, bytes: &[u8]) -> Option<String> {
        if !self.japanese || !bytes.len().is_multiple_of(2) {
            return None;
        }
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| Self::double(c))
            .collect()
    }

    pub fn is_japanese(&self) -> bool {
        self.japanese
    }

    /// Single-byte text as bytes, for `starts-with`.
    pub fn encode(&self, text: &str) -> Option<Vec<u8>> {
        text.chars()
            .map(|c| (0..=255u8).find(|b| self.single(*b) == Some(c)))
            .collect()
    }
}

/// `digits` with `scale` implied decimal places, without leading zeros.
fn decimal(negative: bool, digits: &str, scale: usize) -> String {
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let zero = padded.bytes().all(|b| b == b'0');
    let sign = if negative && !zero { "-" } else { "" };
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// Zoned decimal (`PIC S9(n) DISPLAY`): one digit a byte, the sign in the
/// last one. `Some(None)` is a field of spaces; `None` is not a number.
pub(crate) fn zoned(bytes: &[u8], ebcdic: bool, scale: usize) -> Option<Option<String>> {
    let space = if ebcdic { 0x40 } else { b' ' };
    if bytes.iter().all(|b| *b == space) {
        return Some(None);
    }
    let (&last, rest) = bytes.split_last()?;
    let zero = if ebcdic { 0xF0 } else { b'0' };
    let digit = |b: u8| {
        b.checked_sub(zero)
            .filter(|d| *d <= 9)
            .map(|d| char::from(b'0' + d))
    };
    let mut digits = rest.iter().map(|b| digit(*b)).collect::<Option<String>>()?;
    let (negative, d) = if ebcdic {
        let negative = match last >> 4 {
            0xA | 0xC | 0xE | 0xF => false,
            0xB | 0xD => true,
            _ => return None,
        };
        (negative, last & 0x0F)
    } else {
        // Files converted to ASCII keep the sign as a letter.
        match last {
            b'0'..=b'9' => (false, last - b'0'),
            b'{' => (false, 0),
            b'A'..=b'I' => (false, last - b'A' + 1),
            b'}' => (true, 0),
            b'J'..=b'R' => (true, last - b'J' + 1),
            b'p'..=b'y' => (true, last - b'p'),
            _ => return None,
        }
    };
    if d > 9 {
        return None;
    }
    digits.push(char::from(b'0' + d));
    Some(Some(decimal(negative, &digits, scale)))
}

/// Packed decimal (`COMP-3`): two digits a byte, the sign in the last
/// half byte.
pub(crate) fn packed(bytes: &[u8], scale: usize) -> Option<String> {
    let mut halves = bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0x0F])
        .collect::<Vec<_>>();
    let negative = match halves.pop()? {
        0xA | 0xC | 0xE | 0xF => false,
        0xB | 0xD => true,
        _ => return None,
    };
    let digits = halves
        .iter()
        .map(|d| (*d <= 9).then(|| char::from(b'0' + d)))
        .collect::<Option<String>>()?;
    Some(decimal(negative, &digits, scale))
}

/// A big-endian integer (`COMP` / `BINARY`) of up to 16 bytes.
pub(crate) fn binary(bytes: &[u8], signed: bool, scale: usize) -> Option<String> {
    if bytes.is_empty() || bytes.len() > 16 {
        return None;
    }
    let negative = signed && bytes[0] & 0x80 != 0;
    let mut all = [if negative { 0xFF } else { 0 }; 16];
    all[16 - bytes.len()..].copy_from_slice(bytes);
    let magnitude = if negative {
        i128::from_be_bytes(all).unsigned_abs()
    } else {
        u128::from_be_bytes(all)
    };
    Some(decimal(negative, &magnitude.to_string(), scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_every_digit_and_their_sign() {
        assert_eq!(packed(&[0x12, 0x34, 0x5D], 2).unwrap(), "-123.45");
        assert_eq!(packed(&[0x00, 0x00, 0x0D], 2).unwrap(), "0.00");
        assert_eq!(packed(&[0x00, 0x5C], 4).unwrap(), "0.0005");
        assert_eq!(packed(&[0x1A, 0x5C], 0), None);
        assert_eq!(packed(&[0x12, 0x34], 0), None);
        assert_eq!(
            zoned(&[0xF1, 0xF2, 0xD3], true, 1),
            Some(Some("-12.3".into()))
        );
        assert_eq!(zoned(b"12L", false, 0), Some(Some("-123".into())));
        assert_eq!(zoned(&[0x40, 0x40], true, 0), Some(None));
        assert_eq!(zoned(&[0x40, 0xF1], true, 0), None);
        assert_eq!(binary(&[0xFF, 0xFE], true, 0).unwrap(), "-2");
        assert_eq!(binary(&[0xFF, 0xFE], false, 2).unwrap(), "655.34");
        assert_eq!(
            binary(&[0x80, 0, 0, 0, 0, 0, 0, 0], true, 0).unwrap(),
            i64::MIN.to_string()
        );
    }

    #[test]
    fn japanese_text_needs_both_shift_codes() {
        let page = page("IBM-939").unwrap();
        // ｱ, then 日本 between shift codes.
        let bytes = [0x81, 0x0E, 0x45, 0x62, 0x45, 0x66, 0x0F, 0xF1];
        assert_eq!(page.decode(&bytes).unwrap(), "a日本1");
        assert_eq!(page.decode(&bytes[..6]), None);
        assert_eq!(page.decode_dbcs(&bytes[2..6]).unwrap(), "日本");
    }
}
