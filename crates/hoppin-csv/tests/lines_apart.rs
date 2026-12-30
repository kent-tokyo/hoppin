//! Lines made apart from the sink and appended to it give the file the sink
//! writes by itself.
use hoppin_core::data::{DataType, Field, RecordSink, Row, Schema, Value};
use hoppin_csv::CsvSink;
use hoppin_csv::write::ConvertOptions;

#[test]
fn appended_lines_are_the_sinks_own() {
    let schema = Schema::new(vec![
        Field::new("name", DataType::String),
        Field::new("n", DataType::Integer),
        Field::new("x", DataType::Float),
    ]);
    let rows: Vec<Row> = (0..50)
        .map(|i| Row {
            row: i,
            values: vec![
                match i % 4 {
                    0 => Value::Text("a,b".into()),
                    1 => Value::Text("\"q\"\nnext".into()),
                    2 => Value::Null,
                    _ => Value::Text("株式会社".into()),
                },
                Value::Int(i as i64 - 25),
                Value::Float(i as f64 / 8.0),
            ],
        })
        .collect();
    let options = ConvertOptions {
        null_token: Some("NULL".into()),
        ..ConvertOptions::default()
    };
    for (hop, footer, count) in [
        (false, false, 50),
        (false, true, 50),
        (true, false, 50),
        (true, true, 50),
        (true, false, 0),
    ] {
        let make = |out| {
            CsvSink::new(out, &options, "t")
                .with_footer(footer)
                .with_hop_format(hop, false, false)
        };
        let rows = &rows[..count];
        let mut direct = Vec::new();
        let mut sink = make(&mut direct);
        sink.begin(&schema).unwrap();
        for row in rows {
            assert_eq!(sink.write(row).unwrap(), None);
        }
        sink.finish().unwrap();
        drop(sink);
        let mut appended = Vec::new();
        let mut sink = make(&mut appended);
        sink.begin(&schema).unwrap();
        let mut lines = [sink.lines().sink(), sink.lines().sink()];
        for (i, batch) in rows.chunks(7).enumerate() {
            let lines = &mut lines[i % 2];
            for row in batch {
                assert_eq!(lines.write(row).unwrap(), None);
            }
            sink.append(&lines.take_lines()).unwrap();
        }
        sink.finish().unwrap();
        drop(sink);
        assert_eq!(appended, direct, "{hop} {footer} {count}");
    }
}
