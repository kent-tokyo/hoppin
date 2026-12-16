//! Reads every CJK fixture end to end: encoding, layout, row count, values
//! and inferred types must match the UTF-8 source, with no isolated rows and
//! no mojibake.

use std::path::PathBuf;

use hoppin_csv::{ColumnType, CsvOptions, CsvReader, Row, inspect};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cjk")
}

fn rows(path: PathBuf) -> (Vec<String>, Vec<Vec<String>>) {
    let mut r = CsvReader::open(path, CsvOptions::default()).unwrap();
    let rows = r
        .by_ref()
        .map(|row| match row.unwrap() {
            Row::Good(rec) => rec.fields,
            Row::Bad(b) => panic!("bad row: {b:?}"),
        })
        .collect();
    (r.headers().to_vec(), rows)
}

const FILES: &[(&str, &str, &str, u64)] = &[
    ("ja.cp932.csv", "ja.csv", "cp932", 5),
    ("ja.utf-8-bom.csv", "ja.csv", "utf-8-bom", 5),
    ("ja.utf-16le.csv", "ja.csv", "utf-16le", 5),
    ("ja-eucjp.euc-jp.csv", "ja-eucjp.csv", "euc-jp", 2),
    ("zh-hans.gb18030.csv", "zh-hans.csv", "gb18030", 4),
    ("zh-hans.utf-8-bom.csv", "zh-hans.csv", "utf-8-bom", 4),
    ("zh-hant.big5.csv", "zh-hant.csv", "big5", 3),
    ("ko.cp949.csv", "ko.csv", "cp949", 3),
    ("ko.utf-16be.csv", "ko.csv", "utf-16be", 3),
];

#[test]
fn values_match_the_utf8_source() {
    for (file, source, _, _) in FILES {
        let got = rows(dir().join("encoded").join(file));
        let want = rows(dir().join(source));
        assert_eq!(got, want, "{file}");
    }
}

#[test]
fn inspect_reports() {
    for (file, _, encoding, n) in FILES {
        let i = inspect(&dir().join("encoded").join(file), CsvOptions::default()).unwrap();
        assert_eq!(i.encoding, *encoding, "{file}");
        assert_eq!(i.rows, *n, "{file}");
        assert_eq!(i.invalid_rows, 0, "{file}: {:?}", i.invalid_examples);
        assert_eq!(i.mojibake_rows, 0, "{file}: {:?}", i.mojibake_examples);
        assert!(i.header, "{file}");
        assert_eq!(i.columns.len(), 8, "{file}");
        // 数量 / 数量 / 數量 / 수량 is always the fifth column.
        assert_eq!(i.columns[4].ty, ColumnType::Integer, "{file}");
    }
}

#[test]
fn japanese_types() {
    let i = inspect(&dir().join("encoded/ja.cp932.csv"), CsvOptions::default()).unwrap();
    let types: Vec<_> = i.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        types,
        [
            ("伝票番号", ColumnType::String),
            ("売上日", ColumnType::Date), // includes 令和8年11月4日
            ("店舗", ColumnType::String),
            ("商品名", ColumnType::String),
            ("数量", ColumnType::Integer),
            ("単価", ColumnType::Integer),
            ("金額", ColumnType::Integer),
            ("備考", ColumnType::String),
        ]
    );
}

#[test]
fn simplified_chinese_decimal() {
    let i = inspect(&dir().join("zh-hans.csv"), CsvOptions::default()).unwrap();
    assert_eq!(i.columns[5].ty, ColumnType::Decimal);
    assert_eq!(i.columns[5].max_scale, 1);
}
