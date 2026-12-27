use super::*;
use hoppin_csv::BadReason;
use hoppin_encoding::TextEncoding;
use hoppin_encoding::mojibake::Mojibake;

#[test]
fn bad_rows_from_the_real_messages() {
    let names = vec!["店舗".to_string(), "金額".to_string()];
    let r = BadReason::FieldCount {
        expected: 2,
        found: 1,
    }
    .to_string();
    let i = bad_row(&r, &names);
    assert_eq!(i.code, "field_count");
    assert_eq!(i.params["expected"], "2");
    assert_eq!(i.params["found"], "1");

    let r = BadReason::InvalidBytes {
        encoding: TextEncoding::ShiftJis,
        column: 2,
    }
    .to_string();
    let i = bad_row(&r, &names);
    assert_eq!(i.code, "invalid_bytes", "{r}");
    assert_eq!(i.params["column"], "金額");
    assert_eq!(i.params["encoding"], "cp932");
}

#[test]
fn mojibake_kinds_from_the_real_messages() {
    for (kind, code) in [
        (Mojibake::ReplacementChar, "mojibake_replacement"),
        (Mojibake::Utf8AsShiftJis, "mojibake_utf8_as_sjis"),
        (Mojibake::Utf8AsLatin1, "mojibake_utf8_as_latin1"),
    ] {
        assert_eq!(mojibake(&kind.to_string()).code, code, "{kind}");
    }
}

#[test]
fn warnings() {
    let w = warning("duplicate column name `金額` renamed to `金額_2`");
    assert_eq!(w.code, "duplicate_column_name");
    assert_eq!(w.params["from"], "金額");
    assert_eq!(w.params["to"], "金額_2");

    let w = warning("empty column name renamed to `column_4`");
    assert_eq!(w.code, "empty_column_name");
    assert_eq!(w.params["to"], "column_4");

    let w = warning("column `金額`: 3 values are not decimal (first at line 12)");
    assert_eq!(w.code, "type_errors");
    assert_eq!(w.params["count"], "3");
    assert_eq!(w.params["type"], "decimal");
    assert_eq!(w.params["line"], "12");

    let w = warning("something new");
    assert_eq!(w.code, "other");
    assert_eq!(w.text, "something new");
}

/// The warnings `inspect` writes, produced from real files.
#[test]
fn warnings_from_inspect() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("dup.csv");
    std::fs::write(&p, "金額,金額,,x\n1,2,3,a\n").unwrap();
    let opts = hoppin_csv::CsvOptions::default();
    let report = hoppin_csv::inspect(&p, opts.clone()).unwrap();
    let codes: Vec<_> = issues(&report).iter().map(|i| i.code).collect();
    assert!(codes.contains(&"duplicate_column_name"), "{report:?}");
    assert!(codes.contains(&"empty_column_name"), "{report:?}");

    let report =
        hoppin_csv::inspect_with_types(&p, opts, &[("x".into(), hoppin_csv::ColumnType::Integer)])
            .unwrap();
    let all = issues(&report);
    let t = all
        .iter()
        .find(|i| i.code == "type_errors")
        .expect("type_errors");
    assert_eq!(t.params["column"], "x");
    assert_eq!(t.params["type"], "integer");
    assert!(all.iter().all(|i| i.code != "other"), "{all:?}");
}

/// A damaged CP932 file: uncertain guess, a short row, invalid bytes.
#[test]
fn damaged_file() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/cjk/encoded/broken.cp932.csv");
    let report = hoppin_csv::inspect(&p, hoppin_csv::CsvOptions::default()).unwrap();
    let all = issues(&report);
    let codes: Vec<_> = all.iter().map(|i| i.code).collect();
    assert!(codes.contains(&"encoding_uncertain"), "{all:?}");
    assert!(codes.contains(&"field_count"), "{all:?}");
    assert!(codes.contains(&"invalid_bytes"), "{all:?}");
    assert!(!codes.contains(&"other"), "{all:?}");
}
