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

/// What the Lean model of `formal/csv/` is compared with: rows are written,
/// read back and both recorded.
#[test]
fn roundtrip_cases() {
    use std::fmt::Write as _;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let letters = ['a', ',', ';', '"', '\r', '\n', ' ', '\t', '名', '😀'];
    let codes = |s: &str| {
        s.chars()
            .map(|c| (c as u32).to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    let table = |rows: &[Vec<String>]| {
        rows.iter()
            .map(|r| r.iter().map(|f| codes(f)).collect::<Vec<_>>().join(";"))
            .collect::<Vec<_>>()
            .join("|")
    };
    let mut cases = String::new();
    for _ in 0..10000 {
        let delimiter = b",;\t"[below(3) as usize];
        let width = 1 + below(3) as usize;
        let rows: Vec<Vec<String>> = (0..1 + below(4))
            .map(|_| {
                (0..width)
                    .map(|_| {
                        (0..below(5))
                            .map(|_| letters[below(letters.len() as u64) as usize])
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let options = ConvertOptions {
            delimiter,
            ..Default::default()
        };
        let mut encoder = LineEncoder::new(&options);
        let mut out = Vec::new();
        for row in &rows {
            encoder.write_line(row, &mut out).unwrap().unwrap();
        }
        let mut reader = CsvReader::from_reader(
            Cursor::new(out.clone()),
            CsvOptions {
                encoding: Some(TextEncoding::Utf8),
                delimiter: Some(delimiter),
                header: crate::HeaderMode::No,
                ..Default::default()
            },
        )
        .unwrap();
        let mut read: Vec<Vec<String>> = Vec::new();
        reader
            .for_each_borrowed(|row| {
                assert!(row.bad.is_none(), "a written row is read as bad: {rows:?}");
                read.push(row.fields.iter().map(|f| f.to_string()).collect());
                Ok(())
            })
            .unwrap();
        assert_eq!(read, rows, "delimiter {delimiter}: {out:?}");
        writeln!(
            cases,
            "{delimiter}\t{}\t{}",
            table(&rows),
            codes(std::str::from_utf8(&out).unwrap())
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_CSV_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
