use super::*;

fn read(bytes: &[u8], options: CsvOptions) -> (CsvReader, Vec<Row>) {
    let mut r = CsvReader::from_reader(Cursor::new(bytes.to_vec()), options).unwrap();
    let rows: Vec<Row> = r.by_ref().map(Result::unwrap).collect();
    (r, rows)
}

#[test]
fn sjis_with_backslash_trail_bytes() {
    // ソ and 表 end in 0x5C in CP932.
    let text = "商品,数量\nソース表示,2\n";
    let bytes = hoppin_encoding::encode_strict(text, TextEncoding::ShiftJis).unwrap();
    let (r, rows) = read(&bytes, CsvOptions::default());
    assert_eq!(r.encoding(), TextEncoding::ShiftJis);
    assert_eq!(r.headers(), ["商品", "数量"]);
    assert_eq!(
        rows,
        vec![Row::Good(Record {
            line: 2,
            fields: vec!["ソース表示".into(), "2".into()]
        })]
    );
}

#[test]
fn bad_rows_are_isolated() {
    let mut bytes = b"a,b\n1,2\n3\n".to_vec();
    bytes.extend_from_slice(b"4,\xFF\n5,6\n");
    let (_, rows) = read(
        &bytes,
        CsvOptions {
            encoding: Some(TextEncoding::Utf8),
            ..Default::default()
        },
    );
    assert!(matches!(rows[0], Row::Good(_)));
    assert!(matches!(
        &rows[1],
        Row::Bad(BadRow {
            line: 3,
            reason: BadReason::FieldCount {
                expected: 2,
                found: 1
            },
            ..
        })
    ));
    assert!(matches!(
        &rows[2],
        Row::Bad(BadRow {
            line: 4,
            reason: BadReason::InvalidBytes { .. },
            ..
        })
    ));
    assert!(matches!(&rows[3], Row::Good(Record { line: 5, .. })));
}

#[test]
fn headerless_detection() {
    let (r, rows) = read(b"2026-11-01,100\n2026-11-02,200\n", CsvOptions::default());
    assert!(!r.has_header());
    assert_eq!(r.headers(), ["column_1", "column_2"]);
    assert_eq!(rows.len(), 2);
}

#[test]
fn duplicate_and_empty_header_names() {
    let (r, _) = read(
        b"amount,,amount\nx,y,z\n",
        CsvOptions {
            header: HeaderMode::Yes,
            ..Default::default()
        },
    );
    assert_eq!(r.headers(), ["amount", "column_2", "amount_2"]);
    assert_eq!(
        r.renamed_headers(),
        [
            (String::new(), "column_2".to_string()),
            ("amount".to_string(), "amount_2".to_string())
        ]
    );
}

#[test]
fn tsv_and_width_normalization() {
    let text = "コード\t名前\nＡ００１\tｶﾞｲﾄﾞ\n";
    let options = CsvOptions {
        normalize_width: true,
        ..Default::default()
    };
    let (r, rows) = read(text.as_bytes(), options);
    assert_eq!(r.delimiter(), b'\t');
    assert_eq!(
        rows,
        vec![Row::Good(Record {
            line: 2,
            fields: vec!["A001".into(), "ガイド".into()]
        })]
    );
}

#[test]
fn large_streaming_input() {
    let mut text = String::from("店舗,金額\n");
    for i in 0..50_000 {
        text.push_str(&format!("東京店{i},{i}\n"));
    }
    let bytes = hoppin_encoding::encode_strict(&text, TextEncoding::ShiftJis).unwrap();
    let (r, rows) = read(&bytes, CsvOptions::default());
    assert_eq!(rows.len(), 50_000);
    assert!(rows.iter().all(|r| matches!(r, Row::Good(_))));
    assert_eq!(r.bytes_read(), bytes.len() as u64);
    let Row::Good(last) = rows.last().unwrap() else {
        unreachable!()
    };
    assert_eq!(last.fields, ["東京店49999", "49999"]);
}

/// Rows with every kind of problem, long enough for many batches.
fn mixed_input() -> Vec<u8> {
    let mut bytes = "店舗,金額,備考\n".as_bytes().to_vec();
    for i in 0..5_000 {
        match i % 7 {
            0 => bytes.extend_from_slice(format!("東京店{i},{i}\n").as_bytes()),
            1 => bytes.extend_from_slice(b"\xFF\xFE,1,x\n"),
            2 => bytes.extend_from_slice("\"改行\nあり\",\"1,234\",ｶﾞｲﾄﾞ\n".as_bytes()),
            3 => bytes.extend_from_slice("a,b,c,d\n".as_bytes()),
            4 => bytes.extend_from_slice("\u{FFFD},2,\n".as_bytes()),
            _ => bytes.extend_from_slice(format!("大阪店,{},\"\"\"q\"\"\"\n", i * 3).as_bytes()),
        }
    }
    bytes
}

#[test]
fn threaded_and_inline_read_the_same_rows() {
    for normalize_width in [false, true] {
        let options = CsvOptions {
            encoding: Some(TextEncoding::Utf8),
            normalize_width,
            ..Default::default()
        };
        let bytes = mixed_input();
        let (inline, rows) = read(&bytes, options.clone());
        let mut threaded =
            CsvReader::from_reader_threaded(Cursor::new(bytes.clone()), options).unwrap();
        let threaded_rows: Vec<Row> = threaded.by_ref().map(Result::unwrap).collect();
        assert_eq!(rows, threaded_rows);
        assert_eq!(inline.headers(), threaded.headers());
        assert_eq!(threaded.bytes_read(), bytes.len() as u64);
        assert!(rows.iter().any(|r| matches!(r, Row::Bad(_))));
    }
}

#[test]
fn borrowed_rows_match_the_iterator() {
    let bytes = mixed_input();
    let options = CsvOptions::default();
    let (_, rows) = read(&bytes, options.clone());
    // Start with the iterator, then switch to borrowed rows mid-batch.
    let mut r = CsvReader::from_reader_threaded(Cursor::new(bytes), options).unwrap();
    let mut got: Vec<Row> = r.by_ref().take(10).map(Result::unwrap).collect();
    r.for_each_borrowed(|row| {
        got.push(row.to_row());
        Ok(())
    })
    .unwrap();
    assert_eq!(rows, got);
    assert!(r.next().is_none());
}

#[test]
fn threaded_headerless_names_and_short_rows() {
    let options = CsvOptions {
        header: HeaderMode::No,
        ..Default::default()
    };
    let mut r =
        CsvReader::from_reader_threaded(Cursor::new(b"1,2,3\n4,5\n".to_vec()), options).unwrap();
    let rows: Vec<Row> = r.by_ref().map(Result::unwrap).collect();
    assert_eq!(r.headers(), ["column_1", "column_2", "column_3"]);
    assert!(matches!(rows[1], Row::Bad(_)));
}

#[test]
fn dropping_a_threaded_reader_early_stops_it() {
    let bytes = mixed_input().repeat(20);
    let mut r = CsvReader::from_reader_threaded(Cursor::new(bytes), CsvOptions::default()).unwrap();
    assert!(r.next().is_some());
    drop(r);
}

#[test]
fn skipped_records_preserve_physical_header_position() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "\"report\ncontinued\"\nid,name\n1,a\n").unwrap();
    let r = CsvReader::open_window(
        file.path(),
        CsvOptions {
            header: HeaderMode::Yes,
            ..Default::default()
        },
        RecordWindow {
            skip_leading: 1,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(r.header_line(), Some(3));
}

#[test]
fn extra_fields_are_left_when_asked() {
    let options = CsvOptions {
        ignore_extra_fields: true,
        ..Default::default()
    };
    let (_, rows) = read(b"a,b\n1,2,3\n4\n", options);
    assert_eq!(
        rows[0],
        Row::Good(Record {
            line: 2,
            fields: vec!["1".into(), "2".into()]
        })
    );
    // A missing field is still an error.
    assert!(matches!(rows[1], Row::Bad(_)));
}
