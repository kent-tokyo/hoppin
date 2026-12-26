use super::*;
use crate::memory::{MemorySink, MemorySource};
use crate::transform::{AddConstant, Cast, Filter, Select};
use hoppin_core::data::{DataType, Field, Value};

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn source() -> MemorySource {
    let schema = Schema::new(vec![
        Field::new("店舗", DataType::String),
        Field::new("売上日", DataType::String),
        Field::new("金額", DataType::String),
    ]);
    MemorySource::new(
        "売上_202611.csv",
        schema,
        vec![
            Item::Row(Row {
                row: 2,
                values: vec![text("東京"), text("令和8年11月1日"), text("1200")],
            }),
            Item::Row(Row {
                row: 3,
                values: vec![text("大阪"), text("2026/11/02"), text("abc")],
            }),
            Item::Rejected(Rejected {
                location: Location::file("売上_202611.csv").with_row(4),
                reason: "expected 3 fields, found 1".into(),
                raw: vec!["名古屋".into()],
            }),
            Item::Row(Row {
                row: 5,
                values: vec![text("福岡"), text("2026-11-03"), text("-350.50")],
            }),
            Item::Row(Row {
                row: 6,
                values: vec![text("札幌"), text("2026-11-04"), Value::Null],
            }),
        ],
    )
}

#[test]
fn end_to_end() {
    let mut sink = MemorySink::default();
    let report = Pipeline::new(source())
        .transform(Cast::new([
            ("売上日", DataType::Date),
            (
                "金額",
                DataType::Decimal {
                    precision: 12,
                    scale: 2,
                },
            ),
        ]))
        .transform(AddConstant::new("年月", text("202611")))
        .transform(Filter::new(|row: &Row| row.values[0] != text("札幌")))
        .transform(Select::new(["年月", "店舗", "売上日", "金額"]))
        .run(&mut sink)
        .unwrap();

    assert_eq!(
        (report.read, report.written, report.skipped, report.rejected),
        (5, 2, 1, 2)
    );
    assert!(report.is_balanced());
    assert_eq!(
        report.schema.names().collect::<Vec<_>>(),
        ["年月", "店舗", "売上日", "金額"]
    );
    let out: Vec<Vec<String>> = sink
        .rows
        .iter()
        .map(|r| r.values.iter().map(ToString::to_string).collect())
        .collect();
    assert_eq!(
        out,
        [
            ["202611", "東京", "2026-11-01", "1200"],
            ["202611", "福岡", "2026-11-03", "-350.50"],
        ]
    );
    assert_eq!(
        report.rejects[0].location.to_string(),
        "売上_202611.csv, row 3, column 金額"
    );
    assert!(
        report.rejects[0].reason.contains("abc"),
        "{}",
        report.rejects[0].reason
    );
    assert_eq!(report.rejects[1].location.row, Some(4));
}

#[test]
fn reject_handler_sees_every_reject() {
    let mut seen = Vec::new();
    let mut sink = MemorySink::default();
    let report = Pipeline::new(source())
        .transform(Cast::new([("金額", DataType::Integer)]))
        .on_reject(|r| {
            seen.push(r.location.row);
            Ok(())
        })
        .keep_rejects(1)
        .run(&mut sink)
        .unwrap();
    // "abc" and "-350.50" are not integers; row 4 was rejected by the reader.
    assert_eq!(seen, [Some(3), Some(4), Some(5)]);
    assert_eq!(report.rejects.len(), 1);
    assert_eq!(report.rejected, 3);
}

#[test]
fn unknown_column_fails_before_reading() {
    let mut sink = MemorySink::default();
    let err = Pipeline::new(source())
        .transform(Select::new(["年月"]))
        .run(&mut sink)
        .unwrap_err();
    assert!(err.to_string().contains("年月"), "{err}");
    assert!(!sink.begun);
}
