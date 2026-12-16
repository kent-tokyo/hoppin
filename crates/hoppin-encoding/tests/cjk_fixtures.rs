//! CJK correctness suite: fixtures in `fixtures/cjk/encoded/` were written by
//! Python's codecs (`fixtures/cjk/generate.py`), an implementation independent
//! of Hoppin's. Every file must decode to exactly the UTF-8 source (100 %
//! value match, no mojibake), be detected correctly, and re-encode to the
//! same text.

use std::path::PathBuf;

use hoppin_encoding::{
    DetectionReason, LangHint, TextEncoding, decode_strict, detect, encode_strict, mojibake,
};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cjk")
}

struct Case {
    file: &'static str,
    source: &'static str,
    encoding: TextEncoding,
    hint: LangHint,
}

const CASES: &[Case] = &[
    Case {
        file: "ja.cp932.csv",
        source: "ja.csv",
        encoding: TextEncoding::ShiftJis,
        hint: LangHint::Ja,
    },
    Case {
        file: "ja.utf-8-bom.csv",
        source: "ja.csv",
        encoding: TextEncoding::Utf8Bom,
        hint: LangHint::Ja,
    },
    Case {
        file: "ja.utf-16le.csv",
        source: "ja.csv",
        encoding: TextEncoding::Utf16Le,
        hint: LangHint::Ja,
    },
    Case {
        file: "ja-eucjp.euc-jp.csv",
        source: "ja-eucjp.csv",
        encoding: TextEncoding::EucJp,
        hint: LangHint::Ja,
    },
    Case {
        file: "zh-hans.gb18030.csv",
        source: "zh-hans.csv",
        encoding: TextEncoding::Gb18030,
        hint: LangHint::ZhHans,
    },
    Case {
        file: "zh-hans.utf-8-bom.csv",
        source: "zh-hans.csv",
        encoding: TextEncoding::Utf8Bom,
        hint: LangHint::ZhHans,
    },
    Case {
        file: "zh-hant.big5.csv",
        source: "zh-hant.csv",
        encoding: TextEncoding::Big5,
        hint: LangHint::ZhHant,
    },
    Case {
        file: "ko.cp949.csv",
        source: "ko.csv",
        encoding: TextEncoding::EucKr,
        hint: LangHint::Ko,
    },
    Case {
        file: "ko.utf-16be.csv",
        source: "ko.csv",
        encoding: TextEncoding::Utf16Be,
        hint: LangHint::Ko,
    },
];

fn load(case: &Case) -> (Vec<u8>, String) {
    let dir = fixtures();
    let bytes = std::fs::read(dir.join("encoded").join(case.file)).unwrap();
    let source = std::fs::read_to_string(dir.join(case.source)).unwrap();
    (bytes, source)
}

#[test]
fn every_fixture_decodes_to_its_source() {
    for case in CASES {
        let (bytes, source) = load(case);
        let text =
            decode_strict(&bytes, case.encoding).unwrap_or_else(|e| panic!("{}: {e}", case.file));
        assert_eq!(text, source, "{}", case.file);
        for (n, line) in text.lines().enumerate() {
            assert_eq!(mojibake::check(line), None, "{} line {}", case.file, n + 1);
        }
    }
}

#[test]
fn every_fixture_is_detected_with_a_hint() {
    for case in CASES {
        let (bytes, _) = load(case);
        let d = detect(&bytes, true, Some(case.hint));
        assert_eq!(d.encoding, case.encoding, "{}: {d:?}", case.file);
        assert_ne!(d.reason, DetectionReason::BestEffort, "{}", case.file);
    }
}

#[test]
fn every_fixture_is_detected_without_a_hint() {
    for case in CASES {
        let (bytes, _) = load(case);
        let d = detect(&bytes, true, None);
        assert_eq!(d.encoding, case.encoding, "{}: {d:?}", case.file);
    }
}

#[test]
fn every_fixture_round_trips_byte_for_byte() {
    for case in CASES {
        let (bytes, source) = load(case);
        let out =
            encode_strict(&source, case.encoding).unwrap_or_else(|e| panic!("{}: {e}", case.file));
        assert_eq!(
            decode_strict(&out, case.encoding).unwrap(),
            source,
            "{}",
            case.file
        );
        // CP932 has two codes for some IBM extension Kanji (髙, 﨑, ...).
        // Python writes the NEC-selected code (ED/EE xx); Hoppin writes the
        // IBM code (FA/FB xx) like Windows does. Both decode the same.
        if case.encoding != TextEncoding::ShiftJis {
            assert_eq!(out, bytes, "{}", case.file);
        }
    }
}

#[test]
fn wrong_encoding_is_never_silent() {
    // Reading a legacy CJK file as UTF-8 must fail, not produce mojibake.
    for case in CASES.iter().filter(|c| !c.encoding.is_unicode()) {
        let (bytes, _) = load(case);
        assert!(
            decode_strict(&bytes, TextEncoding::Utf8).is_err(),
            "{}",
            case.file
        );
    }
}
