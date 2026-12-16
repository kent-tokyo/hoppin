//! Encoding detection tuned for CJK business files.
//!
//! Order of checks:
//! 1. byte order mark (UTF-8 / UTF-16)
//! 2. UTF-16 without BOM (zero bytes in alternate positions)
//! 3. plain ASCII, then valid UTF-8
//! 4. legacy CJK encodings: every candidate is decoded and must be free of
//!    invalid sequences; ties are broken by the language hint and by
//!    `chardetng`'s statistical guess.

use std::fmt;
use std::io::Read;
use std::str::FromStr;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};

use crate::TextEncoding;
use crate::decode::{DecodeReader, ErrorMode};

/// The language a file is expected to be in. Narrows the candidates for
/// legacy encodings (e.g. CP932 vs. GBK for a short Kanji-only sample).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangHint {
    /// Japanese: CP932, EUC-JP.
    Ja,
    /// Simplified Chinese: GB18030 (GBK).
    ZhHans,
    /// Traditional Chinese: Big5.
    ZhHant,
    /// Korean: CP949 (EUC-KR).
    Ko,
}

impl LangHint {
    fn candidates(self) -> &'static [TextEncoding] {
        match self {
            LangHint::Ja => &[TextEncoding::ShiftJis, TextEncoding::EucJp],
            LangHint::ZhHans => &[TextEncoding::Gb18030],
            LangHint::ZhHant => &[TextEncoding::Big5],
            LangHint::Ko => &[TextEncoding::EucKr],
        }
    }

    fn tld(self) -> &'static [u8] {
        match self {
            LangHint::Ja => b"jp",
            LangHint::ZhHans => b"cn",
            LangHint::ZhHant => b"tw",
            LangHint::Ko => b"kr",
        }
    }
}

impl FromStr for LangHint {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().replace('_', "-").as_str() {
            "ja" | "jp" | "ja-jp" => Ok(LangHint::Ja),
            "zh" | "zh-hans" | "zh-cn" | "cn" | "zh-sg" => Ok(LangHint::ZhHans),
            "zh-hant" | "zh-tw" | "zh-hk" | "tw" | "hk" => Ok(LangHint::ZhHant),
            "ko" | "kr" | "ko-kr" => Ok(LangHint::Ko),
            _ => Err(format!(
                "unknown language `{s}` (use ja, zh-Hans, zh-Hant or ko)"
            )),
        }
    }
}

/// Order in which legacy encodings are tried without a hint.
const LEGACY: [TextEncoding; 5] = [
    TextEncoding::ShiftJis,
    TextEncoding::EucJp,
    TextEncoding::Gb18030,
    TextEncoding::Big5,
    TextEncoding::EucKr,
];

/// Why an encoding was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionReason {
    /// Given by the user (`--encoding`), not detected.
    Specified,
    /// A byte order mark.
    Bom,
    /// Only ASCII bytes (any ASCII-compatible encoding reads it the same).
    Ascii,
    /// Valid UTF-8 with non-ASCII characters.
    Utf8,
    /// UTF-16 recognized from its zero bytes.
    Utf16Pattern,
    /// The only legacy encoding that decodes the sample without errors.
    OnlyValid,
    /// Several legacy encodings decode the sample; chosen by the language
    /// hint or by character statistics.
    Statistics,
    /// No candidate decodes the sample cleanly; this one had the fewest errors.
    BestEffort,
}

impl fmt::Display for DetectionReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DetectionReason::Specified => "specified",
            DetectionReason::Bom => "byte order mark",
            DetectionReason::Ascii => "ASCII only",
            DetectionReason::Utf8 => "valid UTF-8",
            DetectionReason::Utf16Pattern => "UTF-16 byte pattern",
            DetectionReason::OnlyValid => "only encoding without invalid bytes",
            DetectionReason::Statistics => "character statistics",
            DetectionReason::BestEffort => "fewest invalid bytes (file may be damaged)",
        })
    }
}

/// Result of [`detect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub encoding: TextEncoding,
    pub reason: DetectionReason,
    /// Other encodings that also decode the sample without errors. When this
    /// is not empty, a wrong guess is possible: pass `--encoding` to be sure.
    pub alternatives: Vec<TextEncoding>,
    /// Invalid sequences in the sample for the chosen encoding.
    pub errors_in_sample: usize,
}

/// How sure the detection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// BOM, valid UTF-8, given by the user, or the only encoding that
    /// decodes the file.
    High,
    /// Chosen by character statistics among several valid encodings.
    Medium,
    /// Statistics disagree with the choice, or the file has invalid bytes
    /// in every candidate encoding.
    Low,
}

impl fmt::Display for Confidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Confidence::High => "high",
            Confidence::Medium => "medium",
            Confidence::Low => "low",
        })
    }
}

impl Detection {
    pub fn confidence(&self) -> Confidence {
        match self.reason {
            DetectionReason::BestEffort => Confidence::Low,
            _ if !self.alternatives.is_empty() => Confidence::Low,
            DetectionReason::Statistics => Confidence::Medium,
            _ => Confidence::High,
        }
    }

    /// Whether the guess could reasonably be wrong.
    pub fn is_ambiguous(&self) -> bool {
        !self.alternatives.is_empty() || self.reason == DetectionReason::BestEffort
    }
}

/// Default number of bytes to look at.
pub const SAMPLE_SIZE: usize = 64 * 1024;

/// Detects the encoding of `sample`, the first bytes of a file.
/// `complete` says whether the sample is the whole file; if not, a
/// multi-byte character cut at the end of the sample is not an error.
pub fn detect(sample: &[u8], complete: bool, hint: Option<LangHint>) -> Detection {
    let simple = |encoding, reason| Detection {
        encoding,
        reason,
        alternatives: Vec::new(),
        errors_in_sample: 0,
    };
    if sample.starts_with(b"\xEF\xBB\xBF") {
        return simple(TextEncoding::Utf8Bom, DetectionReason::Bom);
    }
    if sample.starts_with(b"\xFF\xFE") {
        return simple(TextEncoding::Utf16Le, DetectionReason::Bom);
    }
    if sample.starts_with(b"\xFE\xFF") {
        return simple(TextEncoding::Utf16Be, DetectionReason::Bom);
    }
    if let Some(e) = utf16_pattern(sample) {
        return simple(e, DetectionReason::Utf16Pattern);
    }
    if sample.is_ascii() {
        return simple(TextEncoding::Utf8, DetectionReason::Ascii);
    }
    match std::str::from_utf8(sample) {
        Ok(_) => return simple(TextEncoding::Utf8, DetectionReason::Utf8),
        Err(e) if !complete && e.error_len().is_none() && e.valid_up_to() > 0 => {
            return simple(TextEncoding::Utf8, DetectionReason::Utf8);
        }
        Err(_) => {}
    }

    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(sample, complete);
    let guess =
        TextEncoding::from_codec(detector.guess(hint.map(LangHint::tld), Utf8Detection::Deny))
            .map(gbk_as_gb18030);

    let scored = |list: &[TextEncoding]| -> Vec<(TextEncoding, usize)> {
        list.iter()
            .map(|&e| (e, count_errors(sample, e, complete)))
            .collect()
    };
    let mut scores = hint.map_or_else(Vec::new, |h| scored(h.candidates()));
    if scores.iter().all(|&(_, n)| n > 0) {
        // Keep the hint's candidates first so they win ties.
        let mut all: Vec<TextEncoding> = hint.map_or_else(Vec::new, |h| h.candidates().to_vec());
        all.extend(
            LEGACY
                .iter()
                .filter(|e| !all.contains(e))
                .collect::<Vec<_>>(),
        );
        scores = scored(&all);
    }

    let clean: Vec<TextEncoding> = scores
        .iter()
        .filter(|&&(_, n)| n == 0)
        .map(|&(e, _)| e)
        .collect();
    let (encoding, reason, errors) = match clean.len() {
        0 => {
            let &(e, n) = scores
                .iter()
                .min_by_key(|&&(e, n)| (n, Some(e) != guess))
                .expect("candidates");
            (e, DetectionReason::BestEffort, n)
        }
        1 => (clean[0], DetectionReason::OnlyValid, 0),
        _ => {
            // The hint's own candidates come first in `scores`, so without a
            // statistical agreement the hint wins.
            let pick = guess
                .filter(|g| clean.contains(g))
                .or_else(|| best_by_score(&detector, &clean, hint))
                .unwrap_or(clean[0]);
            (pick, DetectionReason::Statistics, 0)
        }
    };
    // Legacy encodings accept most byte pairs (GB18030 in particular), so
    // several of them nearly always decode cleanly. Only call the result
    // ambiguous when the statistics, without any hint, disagree with it.
    let plain =
        TextEncoding::from_codec(detector.guess(None, Utf8Detection::Deny)).map(gbk_as_gb18030);
    let alternatives = if plain == Some(encoding) {
        Vec::new()
    } else {
        clean.into_iter().filter(|&e| e != encoding).collect()
    };
    Detection {
        encoding,
        reason,
        alternatives,
        errors_in_sample: errors,
    }
}

/// Reads up to [`SAMPLE_SIZE`] bytes from `reader` and detects their encoding.
/// Returns the detection and the bytes read, which the caller should
/// process before the rest of the stream.
pub fn detect_reader<R: Read>(
    reader: &mut R,
    hint: Option<LangHint>,
) -> std::io::Result<(Detection, Vec<u8>)> {
    let mut sample = Vec::with_capacity(SAMPLE_SIZE);
    reader.take(SAMPLE_SIZE as u64).read_to_end(&mut sample)?;
    let complete = sample.len() < SAMPLE_SIZE;
    Ok((detect(&sample, complete, hint), sample))
}

fn best_by_score(
    detector: &EncodingDetector,
    clean: &[TextEncoding],
    hint: Option<LangHint>,
) -> Option<TextEncoding> {
    if let Some(h) = hint {
        if let Some(&e) = h.candidates().iter().find(|e| clean.contains(e)) {
            return Some(e);
        }
    }
    // Ask the statistical detector again with each region's bias.
    [
        LangHint::Ja,
        LangHint::ZhHans,
        LangHint::ZhHant,
        LangHint::Ko,
    ]
    .into_iter()
    .filter_map(|h| TextEncoding::from_codec(detector.guess(Some(h.tld()), Utf8Detection::Deny)))
    .map(gbk_as_gb18030)
    .find(|e| clean.contains(e))
}

fn gbk_as_gb18030(e: TextEncoding) -> TextEncoding {
    if e == TextEncoding::Gbk {
        TextEncoding::Gb18030
    } else {
        e
    }
}

fn count_errors(sample: &[u8], encoding: TextEncoding, complete: bool) -> usize {
    let mut r = DecodeReader::new(sample, encoding, ErrorMode::Replace);
    let _ = std::io::copy(&mut r, &mut std::io::sink());
    let mut n = r.error_count() as usize;
    if !complete {
        // A character cut by the end of the sample is not an error.
        if let Some(last) = r.errors().last() {
            if last.offset + 4 > sample.len() as u64 {
                n -= 1;
            }
        }
    }
    n
}

fn utf16_pattern(sample: &[u8]) -> Option<TextEncoding> {
    let n = sample.len().min(4096) & !1;
    if n < 8 {
        return None;
    }
    let (mut even_zero, mut odd_zero) = (0usize, 0usize);
    for pair in sample[..n].chunks_exact(2) {
        even_zero += usize::from(pair[0] == 0);
        odd_zero += usize::from(pair[1] == 0);
    }
    let units = n / 2;
    // Mostly-ASCII UTF-16 text has a zero in every other byte.
    if odd_zero * 10 >= units * 4 && even_zero * 20 < units {
        Some(TextEncoding::Utf16Le)
    } else if even_zero * 10 >= units * 4 && odd_zero * 20 < units {
        Some(TextEncoding::Utf16Be)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_strict;

    fn enc(text: &str, e: TextEncoding) -> Vec<u8> {
        encode_strict(text, e).unwrap()
    }

    #[test]
    fn bom_and_ascii_and_utf8() {
        assert_eq!(
            detect(b"\xEF\xBB\xBFa,b", true, None).encoding,
            TextEncoding::Utf8Bom
        );
        assert_eq!(
            detect(b"a,b\n1,2\n", true, None).reason,
            DetectionReason::Ascii
        );
        let d = detect("売上,金額\n".as_bytes(), true, None);
        assert_eq!(
            (d.encoding, d.reason),
            (TextEncoding::Utf8, DetectionReason::Utf8)
        );
    }

    #[test]
    fn utf8_cut_at_sample_end() {
        let mut s = "売上,金額\n".repeat(3).into_bytes();
        s.extend_from_slice(&"売".as_bytes()[..2]);
        assert_eq!(detect(&s, false, None).encoding, TextEncoding::Utf8);
        assert_ne!(detect(&s, true, None).encoding, TextEncoding::Utf8);
    }

    #[test]
    fn utf16_without_bom() {
        let le: Vec<u8> = "date,amount\n2026-11-01,100\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(detect(&le, true, None).encoding, TextEncoding::Utf16Le);
        let be: Vec<u8> = "date,amount\n"
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect();
        assert_eq!(detect(&be, true, None).encoding, TextEncoding::Utf16Be);
    }

    #[test]
    fn hint_parsing() {
        assert_eq!("ja".parse::<LangHint>().unwrap(), LangHint::Ja);
        assert_eq!("zh-TW".parse::<LangHint>().unwrap(), LangHint::ZhHant);
        assert_eq!("zh_Hans".parse::<LangHint>().unwrap(), LangHint::ZhHans);
        assert_eq!("ko".parse::<LangHint>().unwrap(), LangHint::Ko);
        assert!("fr".parse::<LangHint>().is_err());
    }

    #[test]
    fn hint_resolves_short_kanji() {
        // A few Kanji can be valid in several legacy encodings.
        let bytes = enc("日本", TextEncoding::ShiftJis);
        let d = detect(&bytes, true, Some(LangHint::Ja));
        assert_eq!(d.encoding, TextEncoding::ShiftJis);
    }

    #[test]
    fn damaged_file_is_best_effort() {
        let mut bytes = enc("売上明細表,金額\n東京店,1200\n", TextEncoding::ShiftJis);
        bytes.extend_from_slice(b"\x82\n");
        let d = detect(&bytes, true, Some(LangHint::Ja));
        assert_eq!(d.encoding, TextEncoding::ShiftJis);
        assert!(d.is_ambiguous());
        assert_eq!(d.confidence(), Confidence::Low);
    }
}
