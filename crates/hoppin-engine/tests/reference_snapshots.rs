//! Typed snapshot integrity, atomic publishing and execution provenance.
use hoppin_core::data::{DataType, Field, Item, RecordSource, Row, Schema, Value};
use hoppin_engine::{
    definition::parse,
    reference::{self, Input, ReferenceTrace, SnapshotWriter, Source},
    runner::{self, RunOptions},
};
use std::{path::Path, sync::Arc};
fn snapshot(path: &Path, values: Vec<Value>, types: Vec<DataType>) -> Input {
    let schema = Schema::new(
        types
            .into_iter()
            .enumerate()
            .map(|(i, t)| Field::new(format!("c{i}"), t))
            .collect(),
    );
    let mut writer = SnapshotWriter::new(
        std::fs::File::create(path).unwrap(),
        "Products".into(),
        "2026-12".into(),
    )
    .unwrap();
    writer.begin(&schema).unwrap();
    writer.write(&Row { row: 42, values }).unwrap();
    writer.finish().unwrap();
    writer.into_inner().unwrap();
    Input {
        file: path.file_name().unwrap().to_string_lossy().into(),
        reference: "Products".into(),
        version: "2026-12".into(),
        sha256: reference::sha256_file(path).unwrap().0,
        columns: vec![],
    }
}
fn text_snapshot(path: &Path) -> Input {
    snapshot(
        path,
        vec![
            Value::Text("001".into()),
            Value::Null,
            Value::Text("".into()),
        ],
        vec![DataType::String; 3],
    )
}
fn pipeline(pin: &Input) -> String {
    let json = toml::Table::try_from(pin).unwrap();
    format!(
        "name='reference consumer'\n[[steps]]\nname='master'\ntype='reference-input'\n{json}\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n"
    )
}
#[test]
fn every_type_and_null_empty_and_row_position_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("master.hoppin-ref");
    let types = vec![
        DataType::String,
        DataType::String,
        DataType::String,
        DataType::Integer,
        DataType::Decimal {
            precision: 38,
            scale: 4,
        },
        DataType::Float,
        DataType::Boolean,
        DataType::Date,
        DataType::Timestamp,
    ];
    let mut values = vec![
        Value::Text("001\n\"日本語".into()),
        Value::Null,
        Value::Text("".into()),
        Value::Int(i64::MIN),
        Value::Decimal("123456789012345678901234567890.1234".into()),
        Value::Float(-0.125),
        Value::Bool(true),
    ];
    values.push(
        hoppin_engine::transform::cast(&Value::Text("2024-02-29".into()), DataType::Date).unwrap(),
    );
    values.push(
        hoppin_engine::transform::cast(
            &Value::Text("2026-12-27T01:02:03.123456".into()),
            DataType::Timestamp,
        )
        .unwrap(),
    );
    let pin = snapshot(&path, values.clone(), types);
    let mut source = Source::open(&path, &pin).unwrap();
    assert!(!source.reference_version().unwrap().complete);
    let Some(Item::Row(row)) = source.next_item().unwrap() else {
        panic!()
    };
    assert_eq!(row.row, 42);
    assert_eq!(row.values, values);
    assert!(source.next_item().unwrap().is_none());
    let v = source.reference_version().unwrap();
    assert!(v.verified && v.complete);
    assert_eq!(v.rows, 1);
    assert!(source.next_item().unwrap().is_none());
}
#[test]
fn pins_reject_content_identity_and_schema_changes() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("master.hoppin-ref");
    let pin = text_snapshot(&p);
    let mut bad = pin.clone();
    bad.version = "new".into();
    assert!(
        Source::open(&p, &bad)
            .err()
            .unwrap()
            .contains("identity/version")
    );
    bad = pin.clone();
    bad.columns = vec![reference::Column {
        name: "wrong".into(),
        data_type: "string".into(),
    }];
    assert!(Source::open(&p, &bad).err().unwrap().contains("schema"));
    std::fs::write(&p, b"changed").unwrap();
    assert!(Source::open(&p, &pin).err().unwrap().contains("checksum"));
}
#[test]
fn truncated_footer_trailing_bytes_and_bad_typed_rows_are_incomplete() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("master.hoppin-ref");
    let original = text_snapshot(&p);
    let bytes = std::fs::read_to_string(&p).unwrap();
    for changed in [
        bytes.lines().take(2).collect::<Vec<_>>().join("\n") + "\n",
        bytes.replace("\"rows\":1", "\"rows\":2"),
        bytes.clone() + "x\n",
        bytes.replace("\"row\":42", "\"row\":42,\"unknown\":true"),
    ] {
        std::fs::write(&p, changed).unwrap();
        let mut pin = original.clone();
        pin.sha256 = reference::sha256_file(&p).unwrap().0;
        let mut source = Source::open(&p, &pin).unwrap();
        let mut failed = false;
        for _ in 0..4 {
            if source.next_item().is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed);
        let data = source.reference_version().unwrap();
        assert!(!data.complete && !data.verified);
    }
}
#[test]
fn failed_writers_cannot_be_finished_or_published() {
    let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
    let mut w = SnapshotWriter::new(Vec::new(), "a".into(), "v1".into()).unwrap();
    w.begin(&schema).unwrap();
    assert!(
        w.write(&Row {
            row: 1,
            values: vec![Value::Text("oops".into())]
        })
        .is_err()
    );
    assert!(w.finish().is_err());
    assert!(w.into_inner().is_err());
    let mut w = SnapshotWriter::new(Vec::new(), "a".into(), "v1".into()).unwrap();
    assert!(w.begin(&Schema::new(vec![])).is_err());
    assert!(w.begin(&schema).is_err());
    let mut w = SnapshotWriter::new(Vec::new(), "a".into(), "v1".into()).unwrap();
    w.begin(&Schema::new(vec![Field::new("s", DataType::String)]))
        .unwrap();
    assert!(
        w.write(&Row {
            row: 1,
            values: vec![Value::Text("x".repeat(16 * 1024 * 1024))]
        })
        .is_err()
    );
    assert!(w.into_inner().is_err());
}
#[test]
fn pipeline_provenance_is_complete_and_definitions_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let pin = text_snapshot(&d.path().join("master.hoppin-ref"));
    let def = parse(&pipeline(&pin)).unwrap();
    assert_eq!(def, parse(&def.to_toml()).unwrap());
    let opts = RunOptions {
        base_dir: d.path().into(),
        ..Default::default()
    };
    let r = runner::run(&def, &opts).unwrap();
    assert_eq!(r.references.len(), 1);
    let v = &r.references[0];
    assert_eq!(v.step, "master");
    assert_eq!(v.pipeline, "reference consumer");
    assert!(v.data.complete && v.data.verified);
    assert_eq!(v.data.rows, 1);
    assert_eq!(v.data.sha256, pin.sha256);
    let out = std::fs::read_to_string(d.path().join("out.csv")).unwrap();
    assert!(out.contains("001"));
}
#[test]
fn invalid_terminal_with_a_valid_hash_rolls_back_outputs_and_keeps_failed_provenance() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("master.hoppin-ref");
    let mut pin = text_snapshot(&p);
    let bytes = std::fs::read_to_string(&p)
        .unwrap()
        .replace("\"rows\":1", "\"rows\":2");
    std::fs::write(&p, bytes).unwrap();
    pin.sha256 = reference::sha256_file(&p).unwrap().0;
    std::fs::write(d.path().join("out.csv"), "existing output").unwrap();
    let trace = Arc::new(ReferenceTrace::default());
    let opts = RunOptions {
        base_dir: d.path().into(),
        reference_trace: Some(trace.clone()),
        ..Default::default()
    };
    assert!(runner::run(&parse(&pipeline(&pin)).unwrap(), &opts).is_err());
    assert_eq!(
        std::fs::read_to_string(d.path().join("out.csv")).unwrap(),
        "existing output"
    );
    let references = trace.snapshot();
    assert_eq!(references.len(), 1);
    assert!(!references[0].data.complete && !references[0].data.verified);
}
#[test]
fn snapshot_output_is_typed_and_atomic() {
    let d = tempfile::tempdir().unwrap();
    let src = "[[steps]]\nname='grid'\ntype='data-grid'\ncolumns=['id','price']\nrows=[['001','12.30']]\n[[steps]]\nname='cast'\ntype='cast'\ncolumns={price='decimal(8,2)'}\n[[steps]]\nname='snapshot'\ntype='reference-output'\nfile='out.hoppin-ref'\nreference='Prices'\nversion='v1'";
    let def = parse(src).unwrap();
    assert_eq!(def, parse(&def.to_toml()).unwrap());
    runner::run(
        &def,
        &RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    )
    .unwrap();
    let p = d.path().join("out.hoppin-ref");
    let pin = Input {
        file: "out.hoppin-ref".into(),
        reference: "Prices".into(),
        version: "v1".into(),
        sha256: reference::sha256_file(&p).unwrap().0,
        columns: vec![],
    };
    let mut source = Source::open(&p, &pin).unwrap();
    assert_eq!(
        source.schema().fields[1].ty,
        DataType::Decimal {
            precision: 8,
            scale: 2
        }
    );
    let Some(Item::Row(row)) = source.next_item().unwrap() else {
        panic!()
    };
    assert_eq!(
        row.values,
        vec![Value::Text("001".into()), Value::Decimal("12.30".into())]
    );
    assert!(source.next_item().unwrap().is_none());
    let failing = src
        .replace("version='v1'", "version='v2'")
        .replace("rows=[['001','12.30']]", "rows=[['001','bad']]");
    assert!(
        runner::run(
            &parse(&("fail-on-rejected=true\n".to_string() + &failing)).unwrap(),
            &RunOptions {
                base_dir: d.path().into(),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(reference::sha256_file(&p).unwrap().0, pin.sha256);
}
#[test]
fn workflow_and_run_each_record_scoped_reference_reads() {
    let d = tempfile::tempdir().unwrap();
    let pin = text_snapshot(&d.path().join("master.hoppin-ref"));
    std::fs::write(d.path().join("child.hoppin.toml"), pipeline(&pin)).unwrap();
    let flow = "[[actions]]\nname='load'\ntype='pipeline'\nfile='child.hoppin.toml'\n";
    let wf = hoppin_engine::workflow::parse(flow).unwrap();
    let opts = RunOptions {
        base_dir: d.path().into(),
        ..Default::default()
    };
    let r = hoppin_engine::workflow::run(&wf, &opts).unwrap();
    assert!(r.ok);
    assert_eq!(r.references.len(), 1);
    assert!(r.references[0].scope[0].ends_with("child.hoppin.toml"));
    let parent = "[[steps]]\nname='grid'\ntype='data-grid'\ncolumns=['x']\nrows=[['a'],['b']]\n[[steps]]\nname='each'\ntype='run-each'\nfile='child.hoppin.toml'";
    let r = runner::run(&parse(parent).unwrap(), &opts).unwrap();
    assert_eq!(r.references.len(), 2);
    assert_eq!(r.references[0].scope[0], "each");
    assert!(r.references.iter().all(|v| v.data.complete));
}
#[test]
fn modifying_an_unread_frame_is_detected_by_the_second_hash() {
    use std::io::{Seek, SeekFrom, Write};
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("large.hoppin-ref");
    let pin = snapshot(
        &path,
        vec![Value::Text("x".repeat(200000))],
        vec![DataType::String],
    );
    let mut source = Source::open(&path, &pin).unwrap();
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(65536)).unwrap();
    file.write_all(b"y").unwrap();
    assert!(source.next_item().unwrap().is_some());
    assert!(
        source
            .next_item()
            .unwrap_err()
            .to_string()
            .contains("changed while reading")
    );
    assert!(!source.reference_version().unwrap().verified);
    assert!(source.next_item().is_err());
}
#[test]
fn reused_trace_groups_report_only_their_own_run() {
    let d = tempfile::tempdir().unwrap();
    let pin = text_snapshot(&d.path().join("master.hoppin-ref"));
    let trace = Arc::new(ReferenceTrace::default());
    let opts = RunOptions {
        base_dir: d.path().into(),
        reference_trace: Some(trace.clone()),
        ..Default::default()
    };
    let def = parse(&pipeline(&pin)).unwrap();
    for _ in 0..2 {
        assert_eq!(runner::run(&def, &opts).unwrap().references.len(), 1);
    }
    assert_eq!(trace.snapshot().len(), 2);
}
#[test]
fn cached_rows_cannot_impersonate_a_pinned_reference() {
    let d = tempfile::tempdir().unwrap();
    let pin = text_snapshot(&d.path().join("master.hoppin-ref"));
    let source = Source::open(&d.path().join("master.hoppin-ref"), &pin).unwrap();
    let cached = Arc::new(runner::CachedRows::new(source.schema().clone(), vec![]).unwrap());
    let result = runner::run_cached(
        &parse(&pipeline(&pin)).unwrap(),
        &RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
        &[("master".into(), cached)],
        None,
    );
    assert!(result.unwrap_err().contains("empty data-grid placeholder"));
    assert!(!d.path().join("out.csv").exists());
}
