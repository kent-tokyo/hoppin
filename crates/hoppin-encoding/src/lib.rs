//! Multilingual text handling and character encodings for Hoppin.
//!
//! Hoppin is CJK-first: Japanese, Chinese (Simplified / Traditional) and
//! Korean files in legacy encodings are read without mojibake, and anything
//! that cannot be decoded or encoded is reported instead of being silently
//! dropped or replaced.
//!
//! - [`TextEncoding`]: the supported encodings and their common names
//!   (`cp932`, `sjis`, `gbk`, `cp949`, ...)
//! - [`detect()`]: BOM / UTF-8 / legacy CJK encoding detection, with an
//!   optional language hint
//! - [`decode_strict`] / [`DecodeReader`]: decoding that reports the byte
//!   offset of invalid input
//! - [`encode_strict`]: encoding that reports unmappable characters
//! - [`mojibake`]: heuristics for text that was already decoded wrongly
//! - [`normalize`]: optional full-width / half-width normalization

pub mod decode;
pub mod detect;
pub mod encode;
pub mod mojibake;
pub mod normalize;

use std::fmt;
use std::str::FromStr;

pub use decode::{DecodeError, DecodeReader, ErrorMode, decode_strict};
pub use detect::{Confidence, Detection, DetectionReason, LangHint, detect};
pub use encode::{EncodeError, encode_strict};

/// A character encoding Hoppin can read (and write).
///
/// Legacy CJK encodings follow the WHATWG Encoding Standard, which matches
/// what Windows and Excel actually produce:
/// `ShiftJis` is CP932 (Windows-31J, with NEC / IBM extensions such as ①, ㈱, 髙),
/// `Gbk` / `Gb18030` decode the full GB18030 range,
/// `Big5` is Big5 with HKSCS extensions (a superset of CP950),
/// `EucKr` is CP949 (Unified Hangul Code).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextEncoding {
    Utf8,
    /// UTF-8 with a byte order mark (what Excel writes for "CSV UTF-8").
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    ShiftJis,
    EucJp,
    Gbk,
    Gb18030,
    Big5,
    EucKr,
}

impl TextEncoding {
    /// Every supported encoding.
    pub const ALL: [TextEncoding; 10] = [
        TextEncoding::Utf8,
        TextEncoding::Utf8Bom,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
        TextEncoding::ShiftJis,
        TextEncoding::EucJp,
        TextEncoding::Gbk,
        TextEncoding::Gb18030,
        TextEncoding::Big5,
        TextEncoding::EucKr,
    ];

    /// Canonical name, as accepted by [`FromStr`] and shown to users.
    pub fn name(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "utf-8",
            TextEncoding::Utf8Bom => "utf-8-bom",
            TextEncoding::Utf16Le => "utf-16le",
            TextEncoding::Utf16Be => "utf-16be",
            TextEncoding::ShiftJis => "cp932",
            TextEncoding::EucJp => "euc-jp",
            TextEncoding::Gbk => "gbk",
            TextEncoding::Gb18030 => "gb18030",
            TextEncoding::Big5 => "big5",
            TextEncoding::EucKr => "cp949",
        }
    }

    /// The `encoding_rs` codec behind this encoding.
    pub fn codec(self) -> &'static encoding_rs::Encoding {
        match self {
            TextEncoding::Utf8 | TextEncoding::Utf8Bom => encoding_rs::UTF_8,
            TextEncoding::Utf16Le => encoding_rs::UTF_16LE,
            TextEncoding::Utf16Be => encoding_rs::UTF_16BE,
            TextEncoding::ShiftJis => encoding_rs::SHIFT_JIS,
            TextEncoding::EucJp => encoding_rs::EUC_JP,
            TextEncoding::Gbk => encoding_rs::GBK,
            TextEncoding::Gb18030 => encoding_rs::GB18030,
            TextEncoding::Big5 => encoding_rs::BIG5,
            TextEncoding::EucKr => encoding_rs::EUC_KR,
        }
    }

    /// Maps an `encoding_rs` codec back to a supported encoding.
    pub fn from_codec(codec: &'static encoding_rs::Encoding) -> Option<Self> {
        Self::ALL
            .into_iter()
            .filter(|e| *e != TextEncoding::Utf8Bom)
            .find(|e| e.codec() == codec)
    }

    /// The byte order mark written before the text, if any.
    pub fn bom(self) -> &'static [u8] {
        match self {
            TextEncoding::Utf8Bom => b"\xEF\xBB\xBF",
            TextEncoding::Utf16Le => b"\xFF\xFE",
            TextEncoding::Utf16Be => b"\xFE\xFF",
            _ => b"",
        }
    }

    /// Whether ASCII bytes always mean ASCII characters, so `,`, `"`, `\t`
    /// and newlines can be found without decoding.
    pub fn is_ascii_compatible(self) -> bool {
        !matches!(self, TextEncoding::Utf16Le | TextEncoding::Utf16Be)
    }

    /// Whether this is one of the UTF encodings.
    pub fn is_unicode(self) -> bool {
        matches!(
            self,
            TextEncoding::Utf8
                | TextEncoding::Utf8Bom
                | TextEncoding::Utf16Le
                | TextEncoding::Utf16Be
        )
    }
}

impl fmt::Display for TextEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Error for an encoding name Hoppin does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownEncoding(pub String);

impl fmt::Display for UnknownEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown encoding `{}` (supported: utf-8, utf-8-bom, utf-16le, utf-16be, cp932/shift_jis, euc-jp, gbk, gb18030, big5, cp949/euc-kr)",
            self.0
        )
    }
}

impl std::error::Error for UnknownEncoding {}

impl FromStr for TextEncoding {
    type Err = UnknownEncoding;

    /// Accepts canonical names and common aliases, case-insensitively, with
    /// `-` / `_` / spaces ignored: `UTF8`, `utf-8-sig`, `Shift_JIS`, `SJIS`,
    /// `MS932`, `Windows-31J`, `EUC-JP`, `CP936`, `GB2312`, `GB18030`,
    /// `CP950`, `Big5-HKSCS`, `EUC-KR`, `UHC`, `KS_C_5601-1987`, ...
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key: String = s
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .flat_map(char::to_lowercase)
            .collect();
        let enc = match key.as_str() {
            "utf8" => TextEncoding::Utf8,
            "utf8bom" | "utf8sig" => TextEncoding::Utf8Bom,
            "utf16le" | "utf16" | "unicode" => TextEncoding::Utf16Le,
            "utf16be" => TextEncoding::Utf16Be,
            "cp932" | "ms932" | "windows31j" | "shiftjis" | "sjis" | "mskanji" | "xsjis" => {
                TextEncoding::ShiftJis
            }
            "eucjp" | "ujis" | "cp51932" | "eucjpms" => TextEncoding::EucJp,
            "gbk" | "cp936" | "ms936" | "windows936" | "gb2312" | "euccn" => TextEncoding::Gbk,
            "gb18030" => TextEncoding::Gb18030,
            "big5" | "cp950" | "ms950" | "big5hkscs" | "windows950" => TextEncoding::Big5,
            "euckr" | "cp949" | "ms949" | "uhc" | "windows949" | "ksc56011987" => {
                TextEncoding::EucKr
            }
            _ => return Err(UnknownEncoding(s.to_string())),
        };
        Ok(enc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for e in TextEncoding::ALL {
            assert_eq!(e.name().parse::<TextEncoding>().unwrap(), e);
        }
    }

    #[test]
    fn aliases() {
        for (alias, want) in [
            ("Shift_JIS", TextEncoding::ShiftJis),
            ("SJIS", TextEncoding::ShiftJis),
            ("MS932", TextEncoding::ShiftJis),
            ("Windows-31J", TextEncoding::ShiftJis),
            ("EUC-JP", TextEncoding::EucJp),
            ("CP936", TextEncoding::Gbk),
            ("GB2312", TextEncoding::Gbk),
            ("GB18030", TextEncoding::Gb18030),
            ("CP950", TextEncoding::Big5),
            ("Big5-HKSCS", TextEncoding::Big5),
            ("EUC-KR", TextEncoding::EucKr),
            ("UHC", TextEncoding::EucKr),
            ("utf-8-sig", TextEncoding::Utf8Bom),
            ("UTF8", TextEncoding::Utf8),
        ] {
            assert_eq!(alias.parse::<TextEncoding>().unwrap(), want, "{alias}");
        }
        assert!("latin1".parse::<TextEncoding>().is_err());
    }

    #[test]
    fn codec_mapping() {
        for e in TextEncoding::ALL {
            let back = TextEncoding::from_codec(e.codec()).unwrap();
            if e == TextEncoding::Utf8Bom {
                assert_eq!(back, TextEncoding::Utf8);
            } else {
                assert_eq!(back, e);
            }
        }
    }
}
