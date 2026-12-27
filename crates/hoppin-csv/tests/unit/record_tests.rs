use super::*;
use hoppin_encoding::TextEncoding;

#[test]
fn hop_numbers_as_hop_writes_them() {
    // Written by Apache Hop 2.20 for these values.
    for (x, want) in [
        (7.0, "7.0"),
        (0.1 + 0.2, "0.3"),
        (1.0 / 3.0, "0.3333333333"),
        (100.0 / 3.0, "33.3333333333"),
        (1234567.891, "1234567.891"),
        (12345678901234.56, "12345678901234.56"),
        (0.000001 / 1000.0, "0.000000001"),
        (0.000001 * 0.000001, "0.0"),
        (-0.995000000000001, "-0.995"),
        (999999.99999999999, "1000000.0"),
        (1e15, "1000000000000000.0"),
    ] {
        let mut out = String::new();
        push_hop_number(&mut out, x);
        assert_eq!(out, want, "{x}");
    }
}
use std::io::Cursor;

#[test]
fn hop_format_preserves_field_types_empty_values_and_markers() {
    let options = ConvertOptions {
        quote_all: true,
        ..Default::default()
    };
    let schema = Schema::new(vec![
        Field::new("s", DataType::String),
        Field::new("n", DataType::Integer),
        Field::new("empty", DataType::String),
        Field::new("null", DataType::String),
        Field::new("mark", DataType::String),
    ]);
    let mut sink = CsvSink::new(Vec::new(), &options, "out")
        .with_hop_format(true, true, false)
        .with_null_tokens(vec![("mark".into(), "NULL".into())]);
    sink.begin(&schema).unwrap();
    sink.write(&DataRow {
        row: 1,
        values: vec![
            Value::Text("a,b".into()),
            Value::Int(42),
            Value::Text("".into()),
            Value::Null,
            Value::Null,
        ],
    })
    .unwrap()
    .unwrap_or_default();
    sink.finish().unwrap();
    assert_eq!(
        sink.into_inner(),
        b"\"s\",n,\"empty\",\"null\",\"mark\"\n\"a,b\",42,,,\"NULL\"\n"
    );
}

#[test]
fn hop_format_preserves_fix_flag_newlines_and_escaping() {
    let schema = Schema::new(vec![Field::new("name", DataType::String)]);
    let values = [
        ("a,b", "\"a,b\"\n"),
        ("a\"b", "\"a\"\"b\"\n"),
        ("a\nb", "a\nb\n"),
        ("", "\n"),
    ];
    for (input, expected) in values {
        let mut sink = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
            .without_header()
            .with_hop_format(true, false, false);
        sink.begin(&schema).unwrap();
        assert!(
            sink.write(&DataRow {
                row: 1,
                values: vec![Value::Text(input.into())]
            })
            .unwrap()
            .is_none()
        );
        sink.finish().unwrap();
        assert_eq!(sink.into_inner(), expected.as_bytes(), "{input:?}");
    }
    let mut disabled = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
        .without_header()
        .with_hop_format(true, true, false);
    disabled.begin(&schema).unwrap();
    disabled
        .write(&DataRow {
            row: 1,
            values: vec![Value::Text("a,b".into())],
        })
        .unwrap();
    disabled.finish().unwrap();
    assert_eq!(disabled.into_inner(), b"a,b\n");
}

#[test]
fn hop_format_delays_header_and_supports_empty_trim_and_no_terminator() {
    let options = ConvertOptions {
        line_ending: Some("none".into()),
        ..Default::default()
    };
    let schema = Schema::new(vec![Field::new("code", DataType::String)]);
    let mut empty = CsvSink::new(Vec::new(), &options, "out")
        .with_hop_format(true, true, false)
        .with_footer(true)
        .with_trailer(Some("END".into()));
    empty.begin(&schema).unwrap();
    empty.finish().unwrap();
    assert_eq!(empty.into_inner(), b"END");
    let mut data = CsvSink::new(Vec::new(), &options, "out")
        .without_header()
        .with_hop_format(true, true, false)
        .with_trim_columns(vec![("code".into(), "both".into())]);
    data.begin(&schema).unwrap();
    assert!(
        data.write(&DataRow {
            row: 1,
            values: vec![Value::Text("   ".into())]
        })
        .unwrap()
        .is_none()
    );
    data.finish().unwrap();
    assert_eq!(data.into_inner(), b"");
    let mut nul = CsvSink::new(Vec::new(), &options, "out")
        .without_header()
        .with_hop_format(true, true, false);
    nul.begin(&schema).unwrap();
    nul.write(&DataRow {
        row: 1,
        values: vec![Value::Text("a\0b".into())],
    })
    .unwrap();
    nul.finish().unwrap();
    assert_eq!(nul.into_inner(), b"a\0b");
}

#[test]
fn hop_safe_csv_rejects_ambiguous_rows_without_writing_them() {
    let schema = Schema::new(vec![Field::new("code", DataType::String)]);
    for input in ["a,b", "a\nb", "a\"b", ""] {
        let mut sink = CsvSink::new(Vec::new(), &ConvertOptions::default(), "out")
            .with_hop_format(true, true, true);
        sink.begin(&schema).unwrap();
        assert!(
            sink.write(&DataRow {
                row: 1,
                values: vec![Value::Text(input.into())]
            })
            .unwrap()
            .is_some(),
            "{input:?}"
        );
        sink.finish().unwrap();
        assert!(sink.into_inner().is_empty(), "{input:?}");
    }
}

#[test]
fn hop_supports_distinct_null_tokens_and_refuses_literal_collisions() {
    let schema = Schema::new(vec![
        Field::new("first", DataType::String),
        Field::new("second", DataType::String),
    ]);
    let opts = ConvertOptions {
        quote_all: true,
        ..Default::default()
    };
    let markers = vec![
        ("first".into(), "NULL-A".into()),
        ("second".into(), " B ".into()),
    ];
    let mut sink = CsvSink::new(Vec::new(), &opts, "out")
        .with_hop_format(true, false, false)
        .with_null_tokens(markers.clone());
    sink.begin(&schema).unwrap();
    assert!(
        sink.write(&DataRow {
            row: 1,
            values: vec![Value::Null, Value::Null]
        })
        .unwrap()
        .is_none()
    );
    sink.finish().unwrap();
    assert_eq!(
        sink.into_inner(),
        b"\"first\",\"second\"\n\"NULL-A\",\" B \"\n"
    );
    let mut collision = CsvSink::new(Vec::new(), &opts, "out")
        .with_hop_format(true, false, false)
        .with_null_tokens(markers);
    collision.begin(&schema).unwrap();
    assert!(
        collision
            .write(&DataRow {
                row: 1,
                values: vec![Value::Text("ok".into()), Value::Text(" B ".into())]
            })
            .unwrap()
            .is_some()
    );
    collision.finish().unwrap();
    assert!(collision.into_inner().is_empty());
}

#[test]
fn hop_no_separator_concatenates_fields_but_safe_mode_refuses_it() {
    let schema = Schema::new(vec![
        Field::new("a", DataType::String),
        Field::new("b", DataType::String),
    ]);
    let opts = ConvertOptions {
        delimiter: 0,
        quote: 0,
        ..Default::default()
    };
    let row = DataRow {
        row: 1,
        values: vec![Value::Text("x".into()), Value::Text("y".into())],
    };
    let mut sink = CsvSink::new(Vec::new(), &opts, "out").with_hop_format(true, true, false);
    sink.begin(&schema).unwrap();
    sink.write(&row).unwrap();
    sink.finish().unwrap();
    assert_eq!(sink.into_inner(), b"ab\nxy\n");
    let mut safe = CsvSink::new(Vec::new(), &opts, "out").with_hop_format(true, true, true);
    safe.begin(&schema).unwrap();
    assert!(safe.write(&row).unwrap().is_some());
    safe.finish().unwrap();
    assert!(safe.into_inner().is_empty());
}

#[test]
fn hop_safe_csv_accepts_quoted_newlines_and_rejects_unsafe_headers() {
    let options = ConvertOptions {
        quote_all: true,
        ..Default::default()
    };
    let schema = Schema::new(vec![Field::new("code", DataType::String)]);
    let mut sink = CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, true, true);
    sink.begin(&schema).unwrap();
    assert!(
        sink.write(&DataRow {
            row: 1,
            values: vec![Value::Text("a\nb".into())]
        })
        .unwrap()
        .is_none()
    );
    sink.finish().unwrap();
    assert_eq!(sink.into_inner(), b"\"code\"\n\"a\nb\"\n");
    let schema = Schema::new(vec![Field::new("a\"b", DataType::String)]);
    let mut bad = CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, true, true);
    bad.begin(&schema).unwrap();
    assert!(
        bad.write(&DataRow {
            row: 1,
            values: vec![Value::Text("x".into())]
        })
        .is_err()
    );
    assert!(bad.into_inner().is_empty());
}

#[test]
fn hop_safe_csv_rejects_utf16_byte_level_quoting() {
    for encoding in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
        let options = ConvertOptions {
            encoding,
            ..Default::default()
        };
        let schema = Schema::new(vec![Field::new("code", DataType::String)]);
        let mut sink = CsvSink::new(Vec::new(), &options, "out").with_hop_format(true, false, true);
        sink.begin(&schema).unwrap();
        assert!(
            sink.write(&DataRow {
                row: 1,
                values: vec![Value::Text("A".into())]
            })
            .unwrap()
            .is_some()
        );
    }
}

#[test]
fn hop_multibyte_enclosure_uses_encoded_bytes_and_safe_mode_refuses_ambiguity() {
    let options = ConvertOptions {
        encoding: TextEncoding::ShiftJis,
        quote: b'@',
        ..Default::default()
    };
    let schema = Schema::new(vec![Field::new("code", DataType::String)]);
    let mut sink = CsvSink::new(Vec::new(), &options, "out")
        .without_header()
        .with_hop_format(true, false, false);
    sink.begin(&schema).unwrap();
    sink.write(&DataRow {
        row: 1,
        values: vec![Value::Text("僉".into())],
    })
    .unwrap();
    sink.finish().unwrap();
    assert_eq!(sink.into_inner(), [0x40, 0x99, 0x40, 0x40, 0x40, 0x0a]);
    let mut safe = CsvSink::new(Vec::new(), &options, "out")
        .without_header()
        .with_hop_format(true, false, true);
    safe.begin(&schema).unwrap();
    assert!(
        safe.write(&DataRow {
            row: 1,
            values: vec![Value::Text("僉".into())]
        })
        .unwrap()
        .is_some()
    );
    safe.finish().unwrap();
    assert!(safe.into_inner().is_empty());
}

#[test]
fn footer_requires_a_data_row_and_trailer_is_literal() {
    let schema = Schema::new(vec![Field::new("code", DataType::String)]);
    let options = ConvertOptions::default();
    let mut empty = CsvSink::new(Vec::new(), &options, "empty")
        .with_footer(true)
        .with_trailer(Some("END".into()));
    empty.begin(&schema).unwrap();
    empty.finish().unwrap();
    assert_eq!(empty.into_inner(), b"code\nEND");
    let mut data = CsvSink::new(Vec::new(), &options, "data")
        .with_footer(true)
        .with_trailer(Some("END".into()));
    data.begin(&schema).unwrap();
    data.write(&DataRow {
        row: 1,
        values: vec![Value::Text("1".into())],
    })
    .unwrap();
    data.finish().unwrap();
    assert_eq!(data.into_inner(), b"code\n1\ncode\nEND");
}

#[test]
fn source_maps_rows_nulls_and_rejects() {
    let mut input = "店舗,金額\n東京,100\n大阪,NULL\n名古屋\n"
        .as_bytes()
        .to_vec();
    input.extend_from_slice(b"x,\xFF\n");
    let options = CsvOptions {
        encoding: Some(TextEncoding::Utf8),
        ..Default::default()
    };
    let reader = CsvReader::from_reader(Cursor::new(input), options).unwrap();
    let mut src = CsvSource::from_reader(reader, "売上.csv");
    assert_eq!(src.schema().names().collect::<Vec<_>>(), ["店舗", "金額"]);
    let mut items = Vec::new();
    while let Some(i) = src.next_item().unwrap() {
        items.push(i);
    }
    assert_eq!(
        items[1],
        Item::Row(DataRow {
            row: 3,
            values: vec![Value::Text("大阪".into()), Value::Null]
        })
    );
    let Item::Rejected(r) = &items[2] else {
        panic!("{items:?}")
    };
    assert_eq!(r.location.to_string(), "売上.csv, row 4");
    assert_eq!(items.len(), 4, "{items:?}");
    let Item::Rejected(r) = &items[3] else {
        panic!("{items:?}")
    };
    assert_eq!(r.location.to_string(), "売上.csv, row 5, column 金額");
}

#[test]
fn sink_writes_cp932_and_rejects_unmappable() {
    let options = ConvertOptions {
        encoding: TextEncoding::ShiftJis,
        ..Default::default()
    };
    let mut sink = CsvSink::new(Vec::new(), &options, "out.csv");
    let schema = Schema::new(vec![Field::new("商品", DataType::String)]);
    sink.begin(&schema).unwrap();
    let ok = DataRow {
        row: 2,
        values: vec![Value::Text("寿司".into())],
    };
    let bad = DataRow {
        row: 3,
        values: vec![Value::Text("🍣".into())],
    };
    assert_eq!(sink.write(&ok).unwrap(), None);
    assert!(sink.write(&bad).unwrap().unwrap().contains("U+1F363"));
    sink.finish().unwrap();
    let out = sink.into_inner();
    assert_eq!(
        hoppin_encoding::decode_strict(&out, TextEncoding::ShiftJis).unwrap(),
        "商品\n寿司\n"
    );
}
