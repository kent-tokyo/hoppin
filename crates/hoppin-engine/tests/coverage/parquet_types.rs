//! A Parquet file with every column type reads as text in a CSV output.

use std::fs::File;
use std::sync::Arc;

use arrow_array::*;
use arrow_schema::{Field, Schema};
use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};
use parquet::arrow::ArrowWriter;

fn run_on(dir: &std::path::Path, columns: &str) -> Result<String, String> {
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\ntype = \"parquet-input\"\nfile = \"a.parquet\"\n{columns}\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
    ))?;
    let opts = RunOptions {
        base_dir: dir.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &opts)?;
    Ok(std::fs::read_to_string(dir.join("out.csv")).unwrap_or_default())
}

#[test]
fn every_type_reads() {
    let dir = std::env::temp_dir().join(format!("hoppin-pq-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cols: Vec<(&str, ArrayRef)> = vec![
        ("b", Arc::new(BooleanArray::from(vec![true]))),
        ("i8", Arc::new(Int8Array::from(vec![-8]))),
        ("i16", Arc::new(Int16Array::from(vec![16]))),
        ("i32", Arc::new(Int32Array::from(vec![32]))),
        ("i64", Arc::new(Int64Array::from(vec![64]))),
        ("u8", Arc::new(UInt8Array::from(vec![8]))),
        ("u16", Arc::new(UInt16Array::from(vec![16]))),
        ("u32", Arc::new(UInt32Array::from(vec![32]))),
        ("u64", Arc::new(UInt64Array::from(vec![u64::MAX]))),
        ("f32", Arc::new(Float32Array::from(vec![1.5]))),
        ("f64", Arc::new(Float64Array::from(vec![2.5]))),
        ("s", Arc::new(StringArray::from(vec!["a"]))),
        ("ls", Arc::new(LargeStringArray::from(vec!["b"]))),
        ("sv", Arc::new(StringViewArray::from(vec!["c"]))),
        ("d32", Arc::new(Date32Array::from(vec![0]))),
        ("d64", Arc::new(Date64Array::from(vec![86_400_000]))),
        ("ts", Arc::new(TimestampSecondArray::from(vec![1]))),
        ("tms", Arc::new(TimestampMillisecondArray::from(vec![1000]))),
        (
            "tus",
            Arc::new(TimestampMicrosecondArray::from(vec![1_000_000])),
        ),
        (
            "tns",
            Arc::new(TimestampNanosecondArray::from(vec![1_000_000_000])),
        ),
        (
            "dec",
            Arc::new(
                Decimal128Array::from(vec![12345])
                    .with_precision_and_scale(10, 2)
                    .unwrap(),
            ),
        ),
        ("bin", Arc::new(BinaryArray::from(vec![&b"hi"[..]]))),
    ];
    let fields: Vec<Field> = cols
        .iter()
        .map(|(n, a)| Field::new(*n, a.data_type().clone(), true))
        .collect();
    let schema = Arc::new(Schema::new(fields));
    let batch = RecordBatch::try_new(
        schema.clone(),
        cols.iter().map(|(_, a)| a.clone()).collect(),
    )
    .unwrap();
    let mut w =
        ArrowWriter::try_new(File::create(dir.join("a.parquet")).unwrap(), schema, None).unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();

    let text = run_on(&dir, "").unwrap();
    for want in [
        "true",
        "-8",
        "18446744073709551615",
        "123.45",
        "1970-01-02",
        "1970-01-01",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    let picked = run_on(&dir, "columns = [\"s\", \"i8\"]").unwrap();
    assert!(picked.starts_with("s,i8"), "{picked}");
    let e = run_on(&dir, "columns = [\"i9\"]").unwrap_err();
    assert!(e.contains("did you mean"), "{e}");
    std::fs::write(dir.join("a.parquet"), "nope").unwrap();
    assert!(run_on(&dir, "").unwrap_err().contains("not a Parquet file"));
}

#[test]
fn nested_and_binary_types_read_as_text() {
    use arrow_array::builder::{Int32Builder, ListBuilder, MapBuilder, StringBuilder};
    use arrow_array::types::Int32Type;

    let dir = std::env::temp_dir().join(format!("hoppin-pq-nested-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let list = ListArray::from_iter_primitive::<Int32Type, _, _>(vec![Some(vec![Some(1), None])]);
    let large = LargeListArray::from_iter_primitive::<Int32Type, _, _>(vec![Some(vec![Some(2)])]);
    let fixed =
        FixedSizeListArray::from_iter_primitive::<Int32Type, _, _>(vec![Some(vec![Some(3)])], 1);
    let structure = StructArray::from(vec![
        (
            Arc::new(Field::new("n", arrow_schema::DataType::Int64, true)),
            Arc::new(Int64Array::from(vec![4])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("s", arrow_schema::DataType::Utf8, true)),
            Arc::new(StringArray::from(vec![None::<&str>])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("f", arrow_schema::DataType::Float64, true)),
            Arc::new(Float64Array::from(vec![0.5])) as ArrayRef,
        ),
        (
            Arc::new(Field::new("b", arrow_schema::DataType::Boolean, true)),
            Arc::new(BooleanArray::from(vec![false])) as ArrayRef,
        ),
    ]);
    let mut map = MapBuilder::new(None, StringBuilder::new(), Int32Builder::new());
    map.keys().append_value("k");
    map.values().append_value(5);
    map.append(true).unwrap();
    let mut texts = ListBuilder::new(StringBuilder::new());
    texts.values().append_value("x");
    texts.append(true);
    let cols: Vec<(&str, ArrayRef)> = vec![
        ("list", Arc::new(list)),
        ("large", Arc::new(large)),
        ("fixed", Arc::new(fixed)),
        ("struct", Arc::new(structure)),
        ("map", Arc::new(map.finish())),
        ("texts", Arc::new(texts.finish())),
        ("lbin", Arc::new(LargeBinaryArray::from(vec![&b"A"[..]]))),
        (
            "fbin",
            Arc::new(FixedSizeBinaryArray::try_from_iter(vec![vec![0xffu8]].into_iter()).unwrap()),
        ),
        ("t", Arc::new(Time32SecondArray::from(vec![3600]))),
    ];
    let fields: Vec<Field> = cols
        .iter()
        .map(|(n, a)| Field::new(*n, a.data_type().clone(), true))
        .collect();
    let schema = Arc::new(Schema::new(fields));
    let batch = RecordBatch::try_new(
        schema.clone(),
        cols.iter().map(|(_, a)| a.clone()).collect(),
    )
    .unwrap();
    let mut w =
        ArrowWriter::try_new(File::create(dir.join("a.parquet")).unwrap(), schema, None).unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();

    let text = run_on(&dir, "").unwrap();
    for want in [
        "[1,null]",
        "[2]",
        "[3]",
        "\"\"n\"\":4",
        "\"\"s\"\":null",
        "\"\"f\"\":0.5",
        "\"\"b\"\":false",
        "\"\"k\"\":5",
        "01:00:00",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
}
