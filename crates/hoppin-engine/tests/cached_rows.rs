//! Typed, bounded snapshots used by partial pipeline reruns.
use std::sync::Arc;

use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::definition::parse;
use hoppin_engine::runner::{
    BoundedCapture, CachedRows, Capture, RunOptions, plan_cached, run_cached,
};

fn pipeline() -> hoppin_engine::definition::PipelineDef {
    parse(
        r#"
format = 1
[[steps]]
name = "cached"
type = "data-grid"
columns = ["placeholder"]
rows = []
[[steps]]
name = "pick"
type = "select"
columns = ["number", "empty", "missing", "date", "decimal"]
[[steps]]
name = "out"
type = "csv-output"
file = "unused.csv"
"#,
    )
    .unwrap()
}

fn input() -> Arc<CachedRows> {
    let schema = Schema::new(vec![
        Field::new("empty", DataType::String),
        Field::new("missing", DataType::String),
        Field::new("number", DataType::Integer),
        Field::new("date", DataType::Date),
        Field::new(
            "decimal",
            DataType::Decimal {
                precision: 18,
                scale: 2,
            },
        ),
    ]);
    let date = hoppin_core::date::parse_date("2026-12-19").unwrap();
    Arc::new(
        CachedRows::new(
            schema,
            vec![
                Row {
                    row: 12,
                    values: vec![
                        Value::Text(String::new()),
                        Value::Null,
                        Value::Int(7),
                        Value::Date(date),
                        Value::Decimal("123.40".into()),
                    ],
                },
                Row {
                    row: 27,
                    values: vec![
                        Value::Text("東京".into()),
                        Value::Text("x".into()),
                        Value::Int(9),
                        Value::Date(date),
                        Value::Decimal("0.10".into()),
                    ],
                },
            ],
        )
        .unwrap(),
    )
}

#[test]
fn typed_snapshot_round_trips_and_can_be_replayed() {
    let def = pipeline();
    let cached = vec![("cached".to_string(), input())];
    let capture = Arc::new(BoundedCapture::new("out", 10, 10000));
    assert!(capture.snapshot().is_err());
    let opts = RunOptions::default();
    let plan = plan_cached(&def, &opts, &cached).unwrap();
    let out = plan.steps.iter().position(|s| s.name == "out").unwrap();
    assert_eq!(plan.schemas[out].fields[0].ty, DataType::Integer);
    run_cached(&def, &opts, &cached, Some(capture.clone())).unwrap();
    let snapshot = capture.snapshot().unwrap();
    assert_eq!(snapshot.schema().fields[0].name, "number");
    assert_eq!(snapshot.rows()[0].row, 12);
    assert_eq!(snapshot.rows()[1].row, 27);
    assert_eq!(snapshot.rows()[0].values[1], Value::Text(String::new()));
    assert_eq!(snapshot.rows()[0].values[2], Value::Null);
    assert_eq!(
        snapshot.rows()[0].values[3],
        Value::Date(hoppin_core::date::parse_date("2026-12-19").unwrap())
    );
    assert_eq!(
        snapshot.rows()[0].values[4],
        Value::Decimal("123.40".into())
    );
    assert!(
        run_cached(&def, &opts, &cached, Some(capture.clone()))
            .unwrap_err()
            .contains("one run")
    );

    // The typed output of the first run is used without converting through CSV.
    let replay = parse(
        r#"format = 1
[[steps]]
name = "resume"
type = "data-grid"
columns = ["placeholder"]
rows = []
[[steps]]
name = "filtered"
type = "filter"
condition = "number > 7"
[[steps]]
name = "out"
type = "csv-output"
file = "unused.csv"
"#,
    )
    .unwrap();
    let captured = Arc::new(BoundedCapture::new("out", 10, 10000));
    let opts = RunOptions::default();
    run_cached(
        &replay,
        &opts,
        &[("resume".into(), Arc::new(snapshot))],
        Some(captured.clone()),
    )
    .unwrap();
    let output = captured.snapshot().unwrap();
    assert_eq!(output.rows().len(), 1);
    assert_eq!(output.rows()[0].row, 27);
    assert_eq!(output.rows()[0].values[0], Value::Int(9));
}

#[test]
fn limits_and_invalid_inputs_fail_without_a_partial_snapshot() {
    let def = pipeline();
    let cached = vec![("cached".to_string(), input())];
    for (rows, bytes) in [(1, 10000), (10, 1)] {
        let capture = Arc::new(BoundedCapture::new("out", rows, bytes));
        let opts = RunOptions::default();
        assert!(
            run_cached(&def, &opts, &cached, Some(capture.clone()))
                .unwrap_err()
                .contains("capture limit")
        );
        assert!(capture.snapshot().is_err());
    }
    let opts = RunOptions::default();
    let wrong_target = Arc::new(BoundedCapture::new("pick", 10, 10000));
    let error = run_cached(&def, &opts, &cached, Some(wrong_target.clone())).unwrap_err();
    assert!(error.contains("output step"));
    assert!(wrong_target.snapshot().is_err());
    let regular = Arc::new(Capture::new("out"));
    let opts_with_regular = RunOptions {
        capture: Some(regular),
        ..RunOptions::default()
    };
    let bounded = Arc::new(BoundedCapture::new("out", 10, 10000));
    assert!(
        run_cached(&def, &opts_with_regular, &cached, Some(bounded))
            .unwrap_err()
            .contains("two captures")
    );
    assert!(
        plan_cached(&def, &opts, &[("pick".into(), input())])
            .unwrap_err()
            .contains("data-grid")
    );
    assert!(
        plan_cached(
            &def,
            &opts,
            &[("cached".into(), input()), ("cached".into(), input())]
        )
        .unwrap_err()
        .contains("duplicate")
    );
    let nonempty = parse(
        r#"format = 1
[[steps]]
name = "cached"
type = "data-grid"
columns = ["n"]
rows = [["do not discard"]]
[[steps]]
name = "out"
type = "csv-output"
file = "unused.csv"
"#,
    )
    .unwrap();
    assert!(
        plan_cached(&nonempty, &opts, &cached)
            .unwrap_err()
            .contains("empty data-grid")
    );
    let wrong = Schema::new(vec![Field::new("n", DataType::Integer)]);
    assert!(
        CachedRows::new(
            wrong,
            vec![Row {
                row: 1,
                values: vec![Value::Text("7".into())]
            }]
        )
        .is_err()
    );
}

#[test]
fn failed_pipeline_never_exposes_its_partially_captured_rows() {
    let def = parse(
        r#"format = 1
[[steps]]
name = "cached"
type = "data-grid"
columns = ["placeholder"]
rows = []
[[steps]]
name = "capture"
type = "csv-output"
file = "unused.csv"
[[steps]]
name = "stop"
type = "abort"
threshold = 0
[[steps]]
name = "discard"
type = "csv-output"
file = "unused-other.csv"
[[hops]]
from = "cached"
to = "capture"
[[hops]]
from = "cached"
to = "stop"
[[hops]]
from = "stop"
to = "discard"
"#,
    )
    .unwrap();
    let capture = Arc::new(BoundedCapture::new("capture", 10, 10000));
    let opts = RunOptions::default();
    assert!(
        run_cached(
            &def,
            &opts,
            &[("cached".into(), input())],
            Some(capture.clone())
        )
        .is_err()
    );
    assert!(capture.snapshot().unwrap_err().contains("not completed"));
}
