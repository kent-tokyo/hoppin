use super::*;
use crate::CsvOptions;
use std::io::Cursor;

fn run(input: &str, options: &ConvertOptions) -> (Vec<u8>, String, ConvertSummary) {
    let mut reader = CsvReader::from_reader(
        Cursor::new(input.as_bytes().to_vec()),
        CsvOptions::default(),
    )
    .unwrap();
    let mut out = Vec::new();
    let mut rej = Vec::new();
    let summary = convert(&mut reader, &mut out, Some(&mut rej), options).unwrap();
    (out, String::from_utf8(rej).unwrap(), summary)
}

#[test]
fn no_terminator_rejects_ambiguous_fields_without_writing_or_poisoning_next_row() {
    let options = ConvertOptions {
        line_ending: Some("none".into()),
        ..Default::default()
    };
    let mut encoder = LineEncoder::new(&options);
    let mut out = Vec::new();
    assert!(encoder.write_line(&["a\0b"], &mut out).unwrap().is_err());
    assert!(encoder.write_line(&[""], &mut out).unwrap().is_err());
    assert!(out.is_empty());
    encoder.write_line(&["ok"], &mut out).unwrap().unwrap();
    assert_eq!(out, b"ok");
}

#[test]
fn utf8_to_cp932_with_rejects() {
    let input = "店舗,商品\n東京,寿司\n大阪,🍣\n名古屋\n";
    let options = ConvertOptions {
        encoding: TextEncoding::ShiftJis,
        ..Default::default()
    };
    let (out, rej, summary) = run(input, &options);
    assert_eq!(
        summary,
        ConvertSummary {
            written: 1,
            rejected: 2
        }
    );
    let back = hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap();
    assert_eq!(back, "店舗,商品\n東京,寿司\n");
    assert!(
        rej.contains("3,field 2: `🍣` (U+1F363) cannot be written in cp932,大阪,🍣"),
        "{rej}"
    );
    assert!(
        rej.contains("4,\"expected 2 fields, found 1\",名古屋"),
        "{rej}"
    );
}

#[test]
fn wave_dash_compat() {
    let input = "品名\n10〜20個\n";
    let strict = ConvertOptions {
        encoding: TextEncoding::ShiftJis,
        ..Default::default()
    };
    assert_eq!(run(input, &strict).2.rejected, 1);
    let compat = ConvertOptions {
        cp932_compat: true,
        ..strict
    };
    let (out, _, summary) = run(input, &compat);
    assert_eq!(summary.rejected, 0);
    assert_eq!(
        hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap(),
        "品名\n10～20個\n"
    );
}

#[test]
fn bom_written_once_and_crlf() {
    let options = ConvertOptions {
        encoding: TextEncoding::Utf8Bom,
        crlf: true,
        ..Default::default()
    };
    let (out, _, _) = run("a,b\n1,2\n3,4\n", &options);
    assert_eq!(out, b"\xEF\xBB\xBFa,b\r\n1,2\r\n3,4\r\n");
}
