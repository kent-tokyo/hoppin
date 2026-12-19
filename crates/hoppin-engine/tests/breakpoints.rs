//! Conditional row breakpoints during a cached run.
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::debug::Breakpoint;
use hoppin_engine::definition::{PipelineDef, parse};
use hoppin_engine::runner::{BoundedCapture, CachedRows, RunOptions, run_cached_debug};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

fn pipeline() -> PipelineDef {
    parse(
        r#"format = 1
[[steps]]
name = "cached"
type = "data-grid"
columns = ["placeholder"]
rows = []
[[steps]]
name = "filter"
type = "filter"
condition = "number > 0"
[[steps]]
name = "out"
type = "csv-output"
file = "unused.csv"
"#,
    )
    .unwrap()
}
fn rows() -> Arc<CachedRows> {
    Arc::new(
        CachedRows::new(
            Schema::new(vec![Field::new("number", DataType::Integer)]),
            (1..=3)
                .map(|n| Row {
                    row: (n * 10) as u64,
                    values: vec![Value::Int(n)],
                })
                .collect(),
        )
        .unwrap(),
    )
}
fn await_hit(bp: &Breakpoint, hits: u64) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let state = bp.snapshot();
        if state.paused && state.hits == hits {
            return;
        }
        assert!(
            !state.finished && Instant::now() < until,
            "breakpoint was not reached: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn pauses_before_each_matching_row_and_resumes_without_losing_rows() {
    let bp = Arc::new(Breakpoint::new("filter", "number >= 2").unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let capture = Arc::new(BoundedCapture::new("out", 10, 10000));
    let p = pipeline();
    let input = rows();
    let opts = RunOptions {
        cancel: Some(cancel.clone()),
        ..RunOptions::default()
    };
    let (done, received) = mpsc::channel();
    let (bp2, cap2, p2, input2, opts2) = (
        bp.clone(),
        capture.clone(),
        p.clone(),
        input.clone(),
        opts.clone(),
    );
    std::thread::spawn(move || {
        let r = run_cached_debug(&p2, &opts2, &[("cached".into(), input2)], Some(cap2), bp2);
        done.send(r).unwrap();
    });
    await_hit(&bp, 1);
    let hit = bp.snapshot();
    assert_eq!(
        hit.row.unwrap(),
        Row {
            row: 20,
            values: vec![Value::Int(2)]
        }
    );
    assert_eq!(hit.schema.unwrap().fields[0].ty, DataType::Integer);
    assert!(!hit.finished);
    assert!(received.try_recv().is_err());
    // A competing run cannot take over or resume the paused breakpoint.
    assert!(
        run_cached_debug(&p, &opts, &[("cached".into(), input)], None, bp.clone())
            .unwrap_err()
            .contains("one run")
    );
    assert!(bp.snapshot().paused);
    assert!(bp.resume());
    await_hit(&bp, 2);
    assert_eq!(bp.snapshot().row.unwrap().values, [Value::Int(3)]);
    assert!(bp.resume());
    received
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(bp.snapshot().finished);
    assert!(!bp.resume());
    assert_eq!(capture.snapshot().unwrap().rows().len(), 3);
}

#[test]
fn cancellation_wakes_a_paused_breakpoint_and_invalid_conditions_fail() {
    let bp = Arc::new(Breakpoint::new("filter", "number = 2").unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let capture = Arc::new(BoundedCapture::new("out", 10, 10000));
    let opts = RunOptions {
        cancel: Some(cancel.clone()),
        ..RunOptions::default()
    };
    let (done, received) = mpsc::channel();
    let (bp2, cap2, opts2) = (bp.clone(), capture.clone(), opts.clone());
    std::thread::spawn(move || {
        done.send(run_cached_debug(
            &pipeline(),
            &opts2,
            &[("cached".into(), rows())],
            Some(cap2),
            bp2,
        ))
        .unwrap();
    });
    await_hit(&bp, 1);
    cancel.store(true, Ordering::Relaxed);
    let error = received
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap_err();
    assert!(error.contains("cancelled"), "{error}");
    assert!(capture.snapshot().is_err());
    assert!(bp.snapshot().finished);

    let invalid = Arc::new(Breakpoint::new("filter", "missing = 1").unwrap());
    let opts = RunOptions {
        cancel: Some(Arc::new(AtomicBool::new(false))),
        ..RunOptions::default()
    };
    let error = run_cached_debug(
        &pipeline(),
        &opts,
        &[("cached".into(), rows())],
        None,
        invalid.clone(),
    )
    .unwrap_err();
    assert!(error.contains("missing"), "{error}");
    assert!(invalid.snapshot().finished);
}
