//! Encoding detection tuned for CJK business files.
//!
//! Order of checks:
//! 1. byte order mark (UTF-8 / UTF-16)
//! 2. UTF-16 without BOM (zero bytes in alternate positions)
//! 3. plain ASCII, then valid UTF-8
//! 4. legacy encodings: every CJK candidate is decoded and must be free of
//!    invalid sequences; ties are broken by the language hint and by
//!    `chardetng`'s statistical guess. European single-byte code pages
//!    decode any bytes, so they are chosen by the statistical guess (or by a
//!    European language hint) instead.

use std::fmt;
use std::io::Read;
use std::str::FromStr;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};

use crate::TextEncoding;
use crate::decode::{DecodeReader, ErrorMode};

/// The language a file is expected to be in. Narrows the candidates for
/// legacy encodings (e.g. CP932 vs. GBK for a short Kanji-only sample, or
/// Windows-1250 vs. Windows-1252 for Hungarian).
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
    /// Central European (Hungarian, Polish, Czech, Slovak, Slovenian,
    /// Croatian, Romanian): Windows-1250, ISO-8859-2.
    CentralEu,
    /// Western European (German, French, Spanish, Italian, Dutch, Portuguese,
    /// Nordic, English): Windows-1252, ISO-8859-15.
    WesternEu,
    /// Cyrillic (Russian, Ukrainian, Bulgarian, Serbian): Windows-1251.
    Cyrillic,
    /// Greek: Windows-1253.
    Greek,
    /// Turkish: Windows-1254.
    Turkish,
    /// Baltic (Estonian, Latvian, Lithuanian): Windows-1257.
    Baltic,
}

impl LangHint {
    fn candidates(self) -> &'static [TextEncoding] {
        match self {
            LangHint::Ja => &[TextEncoding::ShiftJis, TextEncoding::EucJp],
            LangHint::ZhHans => &[TextEncoding::Gb18030],
            LangHint::ZhHant => &[TextEncoding::Big5],
            LangHint::Ko => &[TextEncoding::EucKr],
            LangHint::CentralEu => &[TextEncoding::Windows1250, TextEncoding::Iso8859_2],
            LangHint::WesternEu => &[TextEncoding::Windows1252, TextEncoding::Iso8859_15],
            LangHint::Cyrillic => &[TextEncoding::Windows1251],
            LangHint::Greek => &[TextEncoding::Windows1253],
            LangHint::Turkish => &[TextEncoding::Windows1254],
            LangHint::Baltic => &[TextEncoding::Windows1257],
        }
    }

    /// A country domain of the region, which biases `chardetng`.
    fn tld(self) -> &'static [u8] {
        match self {
            LangHint::Ja => b"jp",
            LangHint::ZhHans => b"cn",
            LangHint::ZhHant => b"tw",
            LangHint::Ko => b"kr",
            LangHint::CentralEu => b"hu",
            LangHint::WesternEu => b"de",
            LangHint::Cyrillic => b"ru",
            LangHint::Greek => b"gr",
            LangHint::Turkish => b"tr",
            LangHint::Baltic => b"lt",
        }
    }

    /// Whether the region writes Chinese, Japanese or Korean.
    pub fn is_cjk(self) -> bool {
        matches!(
            self,
            LangHint::Ja | LangHint::ZhHans | LangHint::ZhHant | LangHint::Ko
        )
    }
}

impl FromStr for LangHint {
    type Err = String;

    /// Accepts a language (`ja`, `hu`, `de`, `pl`, `ru`, ...) or a region
    /// name (`central-eu`, `western-eu`, `cyrillic`, ...).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.to_ascii_lowercase().replace('_', "-");
        // A language tag with a region (`hu-HU`, `de-AT`) counts as its language,
        // except for the Chinese tags, whose region picks the script.
        let lang = key.split('-').next().unwrap_or("");
        Ok(match key.as_str() {
            "ja" | "jp" | "ja-jp" => LangHint::Ja,
            "zh" | "zh-hans" | "zh-cn" | "cn" | "zh-sg" => LangHint::ZhHans,
            "zh-hant" | "zh-tw" | "zh-hk" | "tw" | "hk" => LangHint::ZhHant,
            "ko" | "kr" | "ko-kr" => LangHint::Ko,
            "central-eu" | "central-europe" => LangHint::CentralEu,
            "western-eu" | "western-europe" => LangHint::WesternEu,
            "cyrillic" => LangHint::Cyrillic,
            "baltic" => LangHint::Baltic,
            _ => match lang {
                "hu" | "pl" | "cs" | "sk" | "sl" | "hr" | "ro" | "bs" | "sq" => LangHint::CentralEu,
                "en" | "de" | "fr" | "es" | "it" | "nl" | "pt" | "ca" | "eu" | "gl" | "da"
                | "sv" | "no" | "nb" | "nn" | "fi" | "is" | "ga" | "lb" => LangHint::WesternEu,
                "ru" | "uk" | "bg" | "be" | "mk" | "sr" => LangHint::Cyrillic,
                "el" => LangHint::Greek,
                "tr" => LangHint::Turkish,
                "et" | "lv" | "lt" => LangHint::Baltic,
                _ => {
                    return Err(format!(
                        "unknown language `{s}` (use ja, zh-Hans, zh-Hant, ko, or a European \
                         language such as hu, pl, cs, de, fr, ru, el, tr, lt)"
                    ));
                }
            },
        })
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
    let guess_for = |tld: Option<&[u8]>| {
        TextEncoding::from_codec(detector.guess(tld, Utf8Detection::Deny)).map(gbk_as_gb18030)
    };
    // The statistics without any hint: what the bytes look like on their own.
    let plain = guess_for(None);

    // European code pages decode every byte, so error counts cannot tell
    // them apart: the statistics (with the hint's region bias) choose.
    if let Some(h) = hint.filter(|h| !h.is_cjk()) {
        let candidates = h.candidates();
        let encoding = guess_for(Some(h.tld()))
            .filter(|g| candidates.contains(g))
            .map_or(candidates[0], |g| prefer_windows(sample, g));
        let alternatives = if plain == Some(encoding) || plain.is_none_or(|p| !p.is_single_byte()) {
            Vec::new()
        } else {
            candidates
                .iter()
                .copied()
                .filter(|&e| e != encoding)
                .collect()
        };
        return Detection {
            encoding,
            reason: DetectionReason::Statistics,
            alternatives,
            errors_in_sample: 0,
        };
    }

    let guess = hint.map_or(plain, |h| guess_for(Some(h.tld())));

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

    // Without a CJK hint, a file the statistics read as a European code page
    // is one, even when some CJK encoding (GB18030 in particular, which
    // accepts most byte pairs) also decodes it. When no CJK encoding decodes
    // it and the statistics do not point to one either (a damaged CJK file
    // stays a best-effort CJK guess), it is read as European text.
    if hint.is_none() {
        let plain = plain.map(|p| hungarian(sample, prefer_windows(sample, p)));
        let fewest_errors = scores.iter().map(|&(_, n)| n).min().unwrap_or(0);
        let european = plain
            .filter(|p| {
                p.is_single_byte() && looks_single_byte(sample, *p, clean.is_empty(), fewest_errors)
            })
            .or_else(|| {
                (clean.is_empty()
                    && plain.is_none()
                    && looks_single_byte(sample, TextEncoding::Windows1252, true, fewest_errors))
                .then(|| {
                    [LangHint::CentralEu, LangHint::WesternEu, LangHint::Cyrillic]
                        .into_iter()
                        .find_map(|h| guess_for(Some(h.tld())).filter(|g| g.is_single_byte()))
                        .unwrap_or(TextEncoding::Windows1252)
                })
            });
        if let Some(encoding) = european {
            return Detection {
                encoding,
                reason: DetectionReason::Statistics,
                alternatives: if plain == Some(encoding) {
                    Vec::new()
                } else {
                    clean
                },
                errors_in_sample: 0,
            };
        }
    }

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
    if let Some(h) = hint
        && let Some(&e) = h.candidates().iter().find(|e| clean.contains(e))
    {
        return Some(e);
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

/// Whether the non-ASCII bytes look like letters of the single-byte code
/// page `e` rather than double-byte CJK characters.
///
/// European text puts its accented letters inside words, next to ASCII
/// letters (`Győr`, `Müller`, `Ügynökség`). CJK bytes read as a code page
/// mostly come out as symbols (`“•` for Shift_JIS `伝票`) or stand between
/// commas and quotes. When some CJK encoding decodes the sample
/// (`cjk_failed` false), most non-ASCII bytes must be such letters, or
/// there must be enough of them for the statistics to be reliable on their
/// own: a two-character CJK word (`売上`) is too short for that.
///
/// When every CJK encoding fails, the letters decide too (in a sample that
/// is not tiny), or many invalid
/// bytes do: a damaged CJK file has a few, Cyrillic or Greek text has one
/// wherever a word ends before a space, comma or line break.
fn looks_single_byte(sample: &[u8], e: TextEncoding, cjk_failed: bool, cjk_errors: usize) -> bool {
    let codec = e.codec();
    let ascii_letter = |i: usize| sample.get(i).is_some_and(u8::is_ascii_alphabetic);
    let mut high = 0usize;
    let mut letters = 0usize;
    for (i, &b) in sample.iter().enumerate() {
        if b < 0x80 {
            continue;
        }
        high += 1;
        let is_letter = codec
            .decode_without_bom_handling(&[b])
            .0
            .chars()
            .all(char::is_alphabetic);
        let in_word = (i > 0 && ascii_letter(i - 1)) || ascii_letter(i + 1);
        letters += usize::from(is_letter && in_word);
    }
    if cjk_failed {
        // Shift_JIS trail bytes are often ASCII letters, so a few CJK
        // characters can pass for letters: a damaged sample needs more.
        (high >= 6 && letters * 2 > high) || (cjk_errors >= 3 && cjk_errors * 20 >= high)
    } else {
        high >= 24 || letters * 2 > high
    }
}

/// Windows-1250 instead of a Western code page for Hungarian text.
///
/// Hungarian letters are the same bytes in Windows-1250 and Windows-1252,
/// except `ő ű Ő Ű`, which Windows-1252 reads as `õ û Õ Û`. The
/// statistics cannot tell a short Hungarian sample (`Győr`) from Western
/// text, so: when the only bytes the two code pages read differently are
/// those four, the text is Hungarian. Portuguese `õ`, Estonian `õ` and
/// French `û` come with `ã`, `ä`, `è`, `ê`... which differ too.
fn hungarian(sample: &[u8], e: TextEncoding) -> TextEncoding {
    if !matches!(e, TextEncoding::Windows1252 | TextEncoding::Iso8859_15) {
        return e;
    }
    let mut seen = false;
    for &b in sample.iter().filter(|&&b| b >= 0x80) {
        let one = [b];
        let central = TextEncoding::Windows1250
            .codec()
            .decode_without_bom_handling(&one)
            .0;
        if central == e.codec().decode_without_bom_handling(&one).0 {
            continue;
        }
        if !matches!(b, 0xF5 | 0xFB | 0xD5 | 0xDB) {
            return e;
        }
        seen = true;
    }
    if seen { TextEncoding::Windows1250 } else { e }
}

/// The Windows code page instead of its ISO counterpart when both read the
/// sample the same (Hungarian text, for one, is identical in Windows-1250
/// and ISO-8859-2): Windows is what Excel and most exports write.
fn prefer_windows(sample: &[u8], e: TextEncoding) -> TextEncoding {
    let windows = match e {
        TextEncoding::Iso8859_2 => TextEncoding::Windows1250,
        TextEncoding::Iso8859_15 => TextEncoding::Windows1252,
        _ => return e,
    };
    let read = |e: TextEncoding| e.codec().decode_without_bom_handling(sample).0;
    if read(windows) == read(e) { windows } else { e }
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
        if let Some(last) = r.errors().last()
            && last.offset + 4 > sample.len() as u64
        {
            n -= 1;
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
    for pair in sample[..n].as_chunks::<2>().0 {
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
        assert_eq!("hu".parse::<LangHint>().unwrap(), LangHint::CentralEu);
        assert_eq!("hu-HU".parse::<LangHint>().unwrap(), LangHint::CentralEu);
        assert_eq!("pl".parse::<LangHint>().unwrap(), LangHint::CentralEu);
        assert_eq!("de_AT".parse::<LangHint>().unwrap(), LangHint::WesternEu);
        assert_eq!("fr".parse::<LangHint>().unwrap(), LangHint::WesternEu);
        assert_eq!("uk".parse::<LangHint>().unwrap(), LangHint::Cyrillic);
        assert_eq!("el".parse::<LangHint>().unwrap(), LangHint::Greek);
        assert_eq!("tr".parse::<LangHint>().unwrap(), LangHint::Turkish);
        assert_eq!("lt".parse::<LangHint>().unwrap(), LangHint::Baltic);
        assert_eq!(
            "central-eu".parse::<LangHint>().unwrap(),
            LangHint::CentralEu
        );
        assert!("xx".parse::<LangHint>().is_err());
        assert!("zh-xx".parse::<LangHint>().is_err());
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

    /// Business-file-like samples in European code pages.
    const HU: &str = "Vevő,Település,Összeg,Dátum\nKovács Árpád Kft.,Győr,\"1 234,56\",2026.12.16.\nSzőke Ügynökség Zrt.,Székesfehérvár,\"98 765,00\",2026.12.01.\nTűzoltó Bt.,Hódmezővásárhely,\"12,50\",2026.11.30.\n";
    const PL: &str = "Klient,Miasto,Kwota\nŁukasz Żółć,Łódź,\"1 234,56\"\nŚwiętokrzyska spółka,Gdańsk,\"2,50\"\nZakład Źródło,Kraków,10\n";
    const DE: &str = "Kunde;Straße;Betrag\nMüller GmbH;Königstraße 5;1.234,56 €\nBäckerei Schäfer;Hauptstraße 12;99,00 €\nGrüße aus Köln;Ölmühle;12,50 €\n";
    const RU: &str = "Клиент,Город,Сумма\nООО Ромашка,Москва,\"1 234,56\"\nИванов Пётр,Санкт-Петербург,\"99,00\"\n";
    const EL: &str =
        "Πελάτης,Πόλη,Ποσό\nΠαπαδόπουλος Α.Ε.,Αθήνα,\"1.234,56\"\nΓεωργίου,Θεσσαλονίκη,\"99,00\"\n";
    const TR: &str = "Müşteri,Şehir,Tutar\nYılmaz Ticaret,İstanbul,\"1.234,56\"\nÇağlar Gıda,İzmir,\"99,00\"\nĞüneş Şirketi,Muğla,5\n";
    const LT: &str = "Klientas,Miestas,Suma\nUAB Žalgiris,Kaunas,\"1 234,56\"\nŠiaulių prekyba,Šiauliai,\"99,00\"\nĮmonė Ąžuolas,Klaipėda,5\n";

    #[test]
    fn european_code_pages_without_hint() {
        for (text, e) in [
            (HU, TextEncoding::Windows1250),
            (PL, TextEncoding::Windows1250),
            (DE, TextEncoding::Windows1252),
            (RU, TextEncoding::Windows1251),
            (EL, TextEncoding::Windows1253),
            (TR, TextEncoding::Windows1254),
            (LT, TextEncoding::Windows1257),
        ] {
            let bytes = enc(text, e);
            let d = detect(&bytes, true, None);
            assert_eq!(d.encoding, e, "{text}");
            assert_eq!(crate::decode_strict(&bytes, d.encoding).unwrap(), text);
        }
        // Short Hungarian samples: ő / ű decide.
        for text in [
            "Győr",
            "Név,Város\nSzőlő Kft.,Pécs\nTűzoltó Bt.,Győr\n",
            "Árvíztűrő tükörfúrógép",
        ] {
            let bytes = enc(text, TextEncoding::Windows1250);
            assert_eq!(
                detect(&bytes, true, None).encoding,
                TextEncoding::Windows1250,
                "{text}"
            );
        }
        // Portuguese õ comes with ã / ç and stays Western.
        let pt = "Informações,São Paulo,Situação,Observações\n".repeat(4);
        let bytes = enc(&pt, TextEncoding::Windows1252);
        assert_eq!(
            detect(&bytes, true, None).encoding,
            TextEncoding::Windows1252
        );
        // A tiny sample that no CJK encoding decodes stays a best-effort CJK
        // guess (it could be a damaged CJK file): --lang hu settles it.
        let bytes = enc("Szőlő Kft.,Pécs,\"1 000,00\"\n", TextEncoding::Windows1250);
        assert!(detect(&bytes, true, None).is_ambiguous());
        assert_eq!(
            detect(&bytes, true, Some(LangHint::CentralEu)).encoding,
            TextEncoding::Windows1250
        );
        // Polish in Latin-2 differs from Windows-1250 in ą ś ź.
        let bytes = enc(PL, TextEncoding::Iso8859_2);
        assert_eq!(detect(&bytes, true, None).encoding, TextEncoding::Iso8859_2);
    }

    #[test]
    fn european_hint() {
        let bytes = enc(HU, TextEncoding::Windows1250);
        let d = detect(&bytes, true, Some(LangHint::CentralEu));
        assert_eq!(d.encoding, TextEncoding::Windows1250);
        assert_eq!(d.confidence(), Confidence::Medium);
        // Hungarian ő / ű do not exist in Windows-1252: the hint keeps a
        // short sample in the right code page.
        let bytes = enc("Győr,Tűz", TextEncoding::Windows1250);
        let d = detect(&bytes, true, Some(LangHint::CentralEu));
        assert_eq!(d.encoding, TextEncoding::Windows1250);
        // A European hint never picks a CJK encoding.
        let bytes = enc(DE, TextEncoding::Windows1252);
        let d = detect(&bytes, true, Some(LangHint::WesternEu));
        assert_eq!(d.encoding, TextEncoding::Windows1252);
        // UTF-8 stays UTF-8 whatever the hint.
        let d = detect(HU.as_bytes(), true, Some(LangHint::CentralEu));
        assert_eq!(d.encoding, TextEncoding::Utf8);
    }

    #[test]
    fn european_round_trip() {
        for (text, e) in [
            ("Győr ő ű Ő Ű", TextEncoding::Windows1250),
            ("Győr ő ű Ő Ű", TextEncoding::Iso8859_2),
            ("€ Š Ž Œ é", TextEncoding::Iso8859_15),
            ("€ „Straße“ é", TextEncoding::Windows1252),
        ] {
            let b = enc(text, e);
            assert_eq!(crate::decode_strict(&b, e).unwrap(), text, "{e}");
        }
        // ő is not in Windows-1252: reported, not replaced.
        let err = encode_strict("Győr", TextEncoding::Windows1252).unwrap_err();
        assert_eq!(err.ch, 'ő');
        // Byte values: ő is F5 and ű is FB in both Central European pages.
        assert_eq!(enc("őű", TextEncoding::Windows1250), b"\xF5\xFB");
        assert_eq!(enc("őű", TextEncoding::Iso8859_2), b"\xF5\xFB");
    }
}
