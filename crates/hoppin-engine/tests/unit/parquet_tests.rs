use super::*;

#[test]
fn decimals_keep_their_digits() {
    assert_eq!(decimal_text(12345, 2), "123.45");
    assert_eq!(decimal_text(-5, 2), "-0.05");
    assert_eq!(decimal_text(0, 2), "0.00");
    assert_eq!(decimal_text(7, 0), "7");
    assert_eq!(scaled("123.4", 2).unwrap(), 12340);
    assert_eq!(scaled("-0.05", 2).unwrap(), -5);
    assert_eq!(scaled("1.500", 2).unwrap(), 150);
    assert!(scaled("1.005", 2).unwrap_err().contains("round it first"));
    assert_eq!(scaled("12", 0).unwrap(), 12);
    assert_eq!(scaled(".5", 1).unwrap(), 5);
    assert!(scaled("1a", 0).is_err());
    assert!(scaled("", 0).is_err());
    assert!(scaled("-", 0).is_err());
}

#[test]
fn days_match_chrono() {
    for (y, m, d) in [
        (1970, 1, 1),
        (2000, 2, 29),
        (1969, 12, 31),
        (1, 1, 1),
        (9999, 12, 31),
        (2026, 3, 1),
    ] {
        let n = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let want = (n - epoch()).num_days() as i32;
        let got = days(Date::new(y as u16, m as u8, d as u8).unwrap());
        assert_eq!(got, want, "{y}-{m}-{d}");
    }
}

#[test]
fn round_trip_with_cjk_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-pq-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("売上.parquet");
    let schema = Schema::new(vec![
        Field::new("店舗", DataType::String),
        Field::new("件数", DataType::Integer),
        Field::new(
            "金額",
            DataType::Decimal {
                precision: 14,
                scale: 2,
            },
        ),
        Field::new("日付", DataType::Date),
        Field::new("時刻", DataType::Timestamp),
        Field::new("有効", DataType::Boolean),
        Field::new("率", DataType::Float),
    ]);
    let d = Date::new(2026, 11, 3).unwrap();
    let rows = [
        vec![
            Value::Text("𠮷野家 本店".into()),
            Value::Int(3),
            Value::Decimal("99999999999.99".into()),
            Value::Date(d),
            Value::Timestamp(Timestamp {
                date: d,
                hour: 9,
                minute: 30,
                second: 5,
                nanos: 123_000,
            }),
            Value::Bool(true),
            Value::Float(0.25),
        ],
        vec![Value::Null; 7],
    ];
    let mut w = ParquetWriter::new(OutputFile::create(&path).unwrap(), ParquetCompression::Zstd);
    w.begin(&schema).unwrap();
    for (i, v) in rows.iter().enumerate() {
        w.write(&Row {
            row: i as u64 + 1,
            values: v.clone(),
        })
        .unwrap();
    }
    w.finish().unwrap();
    w.into_file().unwrap().commit().unwrap();

    let mut src = ParquetSource::open(&path, &[]).unwrap();
    assert_eq!(src.schema(), &schema);
    let Some(Item::Row(r)) = src.next_item().unwrap() else {
        panic!()
    };
    assert_eq!(r.values, rows[0]);
    let Some(Item::Row(r)) = src.next_item().unwrap() else {
        panic!()
    };
    assert_eq!(r.values, rows[1]);
    assert!(src.next_item().unwrap().is_none());

    let src = ParquetSource::open(&path, &["金額".into(), "店舗".into()]).unwrap();
    let names: Vec<&str> = src
        .schema()
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["金額", "店舗"]);
    let e = ParquetSource::open(&path, &["金頭".into()]).err().unwrap();
    assert!(e.contains("did you mean `金額`"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unknown_scale_is_taken_from_the_values() {
    let unknown = DataType::Decimal {
        precision: 38,
        scale: 0,
    };
    let mut fields = vec![Field::new("a", unknown), Field::new("b", unknown)];
    let rows = vec![
        vec![Value::Decimal("1.50".into()), Value::Int(-2)],
        vec![Value::Decimal("-12.345".into()), Value::Null],
    ];
    find_scales(&mut fields, &rows);
    assert_eq!(
        fields[0].ty,
        DataType::Decimal {
            precision: 38,
            scale: 3
        }
    );
    assert_eq!(fields[1].ty, unknown);
}
