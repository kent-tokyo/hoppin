use super::*;

#[test]
fn parts_sort_like_one() {
    // Many ties on the first value; the second is the position.
    let mut x = 1u64;
    let items: Vec<(u64, u32)> = (0..10_007)
        .map(|i| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> 56, i)
        })
        .collect();
    let mut want = items.clone();
    want.sort_unstable();
    for threads in [1, 2, 3, 8] {
        let mut got = items.clone();
        sort_in_parts(&mut got, threads, Ord::cmp);
        assert_eq!(got, want, "{threads} threads");
    }
}

#[test]
fn rows_round_trip() {
    let r = Row {
        row: 7,
        values: vec![
            Value::Null,
            Value::Bool(true),
            Value::Int(-3),
            Value::Decimal("12.50".into()),
            Value::Text("東京".into()),
            Value::Float(1.5),
            Value::Date(Date::new(2026, 11, 4).unwrap()),
            Value::Timestamp(Timestamp {
                date: Date::new(2026, 11, 4).unwrap(),
                hour: 9,
                minute: 30,
                second: 1,
                nanos: 5,
            }),
        ],
    };
    let mut b = Vec::new();
    encode(&r, &mut b);
    assert_eq!(decode(&b), Some(r));
}

#[test]
fn row_decoder_rejects_corruption() {
    let mut bytes = Vec::new();
    encode(
        &Row {
            row: 1,
            values: vec![Value::Bool(true)],
        },
        &mut bytes,
    );
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_none());
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(decode(&trailing).is_none());
    *bytes.last_mut().unwrap() = 2;
    assert!(decode(&bytes).is_none());
    let mut oversized = vec![0; 12];
    oversized[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&oversized).is_none());
}

#[test]
fn durable_rows_detect_truncation_and_corruption() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-durable-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rows");
    let expected = Row {
        row: 8,
        values: vec![
            Value::Null,
            Value::Decimal("12.30".into()),
            Value::Text("東京".into()),
        ],
    };
    let schema = Schema::new(
        (0..3)
            .map(|i| {
                hoppin_core::data::Field::new(format!("c{i}"), hoppin_core::data::DataType::String)
            })
            .collect(),
    );
    let mut writer = DurableRowsWriter::create(&path, &schema).unwrap();
    writer.write_row(&expected).unwrap();
    writer.finish().unwrap();
    let mut actual = Vec::new();
    let decoded_schema = read_durable_rows(&path, |row| {
        actual.push(row);
        Ok(())
    })
    .unwrap();
    assert_eq!(decoded_schema.schema, schema);
    assert_eq!(actual, vec![expected]);
    let original = std::fs::read(&path).unwrap();
    std::fs::write(&path, &original[..original.len() - 1]).unwrap();
    assert!(read_durable_rows(&path, |_| panic!("invalid stream was delivered")).is_err());
    let mut corrupt = original;
    corrupt[15] ^= 1;
    std::fs::write(&path, corrupt).unwrap();
    assert!(read_durable_rows(&path, |_| panic!("corrupt stream was delivered")).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn durable_reader_detects_modification_during_delivery() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-durable-race-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rows");
    let schema = Schema::new(vec![hoppin_core::data::Field::new(
        "id",
        hoppin_core::data::DataType::Integer,
    )]);
    let mut writer = DurableRowsWriter::create(&path, &schema).unwrap();
    writer
        .write_row(&Row {
            row: 1,
            values: vec![Value::Int(1)],
        })
        .unwrap();
    writer.finish().unwrap();
    let result = read_durable_rows(&path, |_| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .set_len(0)?;
        Ok(())
    });
    assert!(result.is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn durable_identity_changes_when_values_change() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-identity-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let schema = Schema::new(vec![hoppin_core::data::Field::new(
        "id",
        hoppin_core::data::DataType::Integer,
    )]);
    let capture = |name: &str, value| {
        let path = dir.join(name);
        let mut writer = DurableRowsWriter::create(&path, &schema).unwrap();
        writer
            .write_row(&Row {
                row: 1,
                values: vec![Value::Int(value)],
            })
            .unwrap();
        writer.finish().unwrap();
        read_durable_rows(&path, |_| Ok(())).unwrap()
    };
    let first = capture("one", 1);
    let second = capture("two", 2);
    assert_eq!(first.schema, second.schema);
    assert_ne!(first.digest, second.digest);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn value_order() {
    let mut v = [
        Value::Text("b".into()),
        Value::Decimal("10.5".into()),
        Value::Null,
        Value::Int(9),
        Value::Float(-1.0),
        Value::Text("A".into()),
        Value::Date(Date::new(2026, 1, 1).unwrap()),
    ];
    v.sort_by(cmp_values);
    assert_eq!(
        v.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["", "-1", "9", "10.5", "2026-01-01", "A", "b"]
    );
}

#[test]
fn memory_sizes() {
    assert_eq!(parse_memory("512MB"), Ok(512 << 20));
    assert_eq!(parse_memory("2 gb"), Ok(2 << 30));
    assert_eq!(parse_memory("100"), Ok(100));
    assert!(parse_memory("lots").unwrap_err().contains("512MB"));
}
