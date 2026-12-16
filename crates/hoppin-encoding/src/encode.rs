//! Encoding from UTF-8, with unmappable characters reported.

use std::fmt;

use encoding_rs::EncoderResult;

use crate::TextEncoding;

/// A character that does not exist in the target encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError {
    pub encoding: TextEncoding,
    pub ch: char,
    /// 1-based line of the character in the input text.
    pub line: u64,
    /// 1-based column (in characters) of the character in its line.
    pub column: u64,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: `{}` (U+{:04X}) cannot be written in {}",
            self.line, self.column, self.ch, self.ch as u32, self.encoding
        )?;
        if self.encoding == TextEncoding::Gbk {
            f.write_str(" (gb18030 can write every Unicode character)")?;
        } else if !self.encoding.is_unicode() {
            f.write_str(" (utf-8 can write every character)")?;
        }
        Ok(())
    }
}

impl std::error::Error for EncodeError {}

/// Encodes `text`, failing on the first character the target encoding
/// cannot represent. Nothing is replaced with `?` or HTML entities.
/// UTF-8 with BOM and UTF-16 output starts with a byte order mark.
pub fn encode_strict(text: &str, encoding: TextEncoding) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(text.len() + 3);
    out.extend_from_slice(encoding.bom());
    match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => out.extend_from_slice(text.as_bytes()),
        TextEncoding::Utf16Le => text
            .encode_utf16()
            .for_each(|u| out.extend_from_slice(&u.to_le_bytes())),
        TextEncoding::Utf16Be => text
            .encode_utf16()
            .for_each(|u| out.extend_from_slice(&u.to_be_bytes())),
        _ => {
            let mut encoder = encoding.codec().new_encoder();
            let mut src = text;
            let mut done = 0usize;
            loop {
                let need = encoder
                    .max_buffer_length_from_utf8_without_replacement(src.len())
                    .unwrap_or(src.len() * 4 + 16);
                out.reserve(need);
                let start = out.len();
                out.resize(start + need, 0);
                let (result, read, written) =
                    encoder.encode_from_utf8_without_replacement(src, &mut out[start..], true);
                out.truncate(start + written);
                match result {
                    EncoderResult::InputEmpty => break,
                    EncoderResult::OutputFull => {}
                    EncoderResult::Unmappable(ch) => {
                        let at = done + read - ch.len_utf8();
                        return Err(locate(text, at, ch, encoding));
                    }
                }
                src = &src[read..];
                done += read;
            }
        }
    }
    Ok(out)
}

fn locate(text: &str, byte_at: usize, ch: char, encoding: TextEncoding) -> EncodeError {
    let before = &text[..byte_at];
    let line = before.matches('\n').count() as u64 + 1;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = text[line_start..byte_at].chars().count() as u64 + 1;
    EncodeError {
        encoding,
        ch,
        line,
        column,
    }
}

#[cfg(test)]
mod tests {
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
}
