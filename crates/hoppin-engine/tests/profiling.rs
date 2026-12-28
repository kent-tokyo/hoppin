use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition,
    reliability::{Profiler, Sampling},
    runner::{RunOptions, run},
};
fn schema() -> Schema {
    Schema::new(vec![Field::new("value", DataType::String)])
}
fn row(n: u64, text: &str) -> Row {
    Row {
        row: n,
        values: vec![Value::Text(text.into())],
    }
}
#[test]
fn first_and_reproducible_reservoir_samples_have_explicit_scope() {
    let mut first = Profiler::new(schema(), 100);
    let mut a = Profiler::with_sampling(schema(), 100, Sampling::Reservoir, 42);
    let mut b = Profiler::with_sampling(schema(), 100, Sampling::Reservoir, 42);
    let mut c = Profiler::with_sampling(schema(), 100, Sampling::Reservoir, 43);
    for n in 0..10000 {
        let r = row(n, &n.to_string());
        for p in [&mut first, &mut a, &mut b, &mut c] {
            p.observe(&r);
        }
    }
    let prefix = first.report();
    let ar = a.report();
    assert_eq!(prefix.columns[0].max, Some(99.0));
    assert!(ar.columns[0].max.unwrap() > 9000.0);
    assert!(ar.columns[0].mean.unwrap() > 4000.0);
    assert!(ar.columns[0].mean.unwrap() < 6000.0);
    assert_eq!(
        serde_json::to_value(&ar).unwrap(),
        serde_json::to_value(b.report()).unwrap()
    );
    assert_ne!(
        serde_json::to_value(&ar).unwrap(),
        serde_json::to_value(c.report()).unwrap()
    );
    assert_eq!(ar.rows_seen, 10000);
    assert_eq!(ar.sampled_rows, 100);
    assert!(!ar.complete);
    assert!(!ar.memory_limited);
    assert_eq!(ar.seed, "42");
}
#[test]
fn statistics_histograms_and_frequencies_account_for_the_sample() {
    let mut p = Profiler::new(schema(), 20);
    for (i, v) in [
        "1", "2", "3", "4", "4", "4", "5", "6", "7", "8", "9", "10", "11",
    ]
    .iter()
    .enumerate()
    {
        p.observe(&row(i as u64, v));
    }
    p.observe(&Row {
        row: 14,
        values: vec![Value::Null],
    });
    let r = p.report();
    assert!(r.complete);
    let c = &r.columns[0];
    assert_eq!(c.null_count, 1);
    assert_eq!(c.distinct_count, 11);
    assert_eq!(c.numeric_count, 13);
    assert_eq!(c.min, Some(1.0));
    assert_eq!(c.max, Some(11.0));
    assert_eq!(c.q1, Some(4.0));
    assert_eq!(c.median, Some(5.0));
    assert_eq!(c.q3, Some(8.0));
    assert!(
        (c.mean.unwrap() - 74.0 / 13.0).abs() < 1e-12,
        "{:?}",
        c.mean
    );
    assert_eq!(c.histogram.iter().map(|b| b.count).sum::<usize>(), 13);
    assert_eq!(c.top_values[0].value, "4");
    assert_eq!(c.top_values[0].count, 3);
    assert_eq!(c.top_values.len(), 10);
    assert_eq!(
        c.top_values.iter().map(|f| f.count).sum::<usize>() + c.other_count + c.null_count,
        14
    );
}
#[test]
fn constant_empty_negative_and_long_categories_are_bounded() {
    for values in [vec!["-3", "-3", "-3"], vec!["0", "0"], vec![]] {
        let mut p = Profiler::new(schema(), 20);
        for v in &values {
            p.observe(&row(1, v));
        }
        let r = p.report();
        let c = &r.columns[0];
        if values.is_empty() {
            assert!(c.mean.is_none());
            assert!(c.histogram.is_empty());
            assert_eq!(c.inferred_type, "unknown");
        } else {
            assert_eq!(c.histogram.len(), 1);
            assert_eq!(c.histogram[0].count, values.len());
            assert_eq!(c.stddev, Some(0.0));
        }
    }
    let mut even = Profiler::new(schema(), 2);
    even.observe(&row(1, "1"));
    even.observe(&row(2, "3"));
    assert_eq!(even.report().columns[0].median, Some(2.0));
    let mut p = Profiler::new(schema(), 20);
    let prefix = "界".repeat(128);
    for tail in ["a", "b", "c"] {
        p.observe(&row(1, &format!("{prefix}{tail}")));
    }
    let report = p.report();
    assert!(
        report.columns[0]
            .top_values
            .iter()
            .all(|v| v.truncated && v.value.chars().count() == 128)
    );
    assert_eq!(report.columns[0].distinct_count, 3);
}
#[test]
fn text_identifiers_and_boolean_timestamp_types_are_not_lost() {
    for (values, ty) in [
        (vec!["001", "002"], "string"),
        (vec!["true", "false"], "boolean"),
        (
            vec!["2026-01-01T12:00:00", "2026-01-02 00:00:00"],
            "timestamp",
        ),
    ] {
        let mut p = Profiler::new(schema(), 10);
        for v in values {
            p.observe(&row(1, v));
        }
        assert_eq!(p.report().columns[0].inferred_type, ty);
    }
}
#[test]
fn profile_sampling_settings_round_trip_and_execute_through_public_pipeline() {
    let d = tempfile::tempdir().unwrap();
    let p=definition::parse("name='sample'\n[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['value']\nrows=[['1'],['2'],['3']]\n[[steps]]\nname='profile'\ntype='profile'\nsampling='reservoir'\nseed=19\nsample-size=2\n[[steps]]\nname='out'\ntype='csv-output'\nfile='profile.csv'\n").unwrap();
    let written = p.to_toml();
    assert!(written.contains("reservoir"));
    let p = definition::parse(&written).unwrap();
    run(
        &p,
        &RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    )
    .unwrap();
    let output = std::fs::read_to_string(d.path().join("profile.csv")).unwrap();
    assert!(output.contains("reservoir"));
    assert!(output.contains("sample_limit"));
    assert!(definition::parse(&written.replace("reservoir", "unknown")).is_err());
}
