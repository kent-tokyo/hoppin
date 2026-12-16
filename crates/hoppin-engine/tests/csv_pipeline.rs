//! CP932 CSV → typed values + period column → UTF-8 CSV, through the engine.

use std::path::PathBuf;

use hoppin_core::Period;
use hoppin_core::data::{DataType, Value};
use hoppin_csv::write::ConvertOptions;
use hoppin_csv::{CsvOptions, CsvSink, CsvSource};
use hoppin_engine::Pipeline;
use hoppin_engine::transform::{AddConstant, Cast, Select};

#[test]
fn cp932_to_utf8_with_types_and_period() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cjk/encoded/ja.cp932.csv");
    let source = CsvSource::open(&path, CsvOptions::default()).unwrap();
    // The fixture name has no month; use the one the replace job would give.
    let period = Period::from_file_name("売上明細表_202611.csv")
        .unwrap()
        .key();
    let mut sink = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out.csv");
    let report = Pipeline::new(source)
        .transform(Cast::new([
            ("売上日", DataType::Date),
            ("数量", DataType::Integer),
            (
                "金額",
                DataType::Decimal {
                    precision: 12,
                    scale: 0,
                },
            ),
        ]))
        .transform(AddConstant::new("年月", Value::Text(period)))
        .transform(Select::new(["年月", "伝票番号", "売上日", "店舗", "金額"]))
        .run(&mut sink)
        .unwrap();
    assert_eq!((report.read, report.written, report.rejected), (5, 5, 0));
    let out = String::from_utf8(sink.into_inner()).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "年月,伝票番号,売上日,店舗,金額");
    assert_eq!(lines[1], "202611,A-0001,2026-11-01,東京本店,3000");
    // 令和8年11月4日 normalized to ISO 8601.
    assert_eq!(lines[4], "202611,A-0004,2026-11-04,札幌店,980");
    assert_eq!(report.schema.fields[2].ty, DataType::Date);
}
