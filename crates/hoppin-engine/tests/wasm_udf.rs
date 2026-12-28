//! Import-free WASM ABI, typed ordered batches and bounded execution.
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::{StepKind, parse},
    reliability,
    transform::{Outcome, Transform},
};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const ECHO: &str = r#"(module
 (memory (export "memory") 1)
 (func (export "hoppin_udf_abi") (result i32) i32.const 1)
 (func (export "alloc") (param i32) (result i32) i32.const 1024)
 (func (export "run") (param i32 i32) (result i64)
  local.get 0 i64.extend_i32_u i64.const 32 i64.shl
  local.get 1 i64.extend_i32_u i64.or)
 (func (export "dealloc") (param i32 i32)))"#;
fn settings(module: &str, digest: &str, extra: &str) -> String {
    format!(
        "type='external-udf'\ntransport='wasm'\nmodule={}\nmodule-sha256='{digest}'\ncolumns=['x']\noutputs={{copy='string'}}\nbatch-size=1\n{extra}",
        toml::Value::String(module.into())
    )
}
fn module(wat: &str, extra: &str) -> (tempfile::TempDir, Box<dyn Transform + Send>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("udf.wasm");
    let bytes = wat::parse_str(wat).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let sha = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let d = parse(&format!(
        "[[steps]]\nname='udf'\n{}",
        settings(path.to_str().unwrap(), &sha, extra)
    ))
    .unwrap();
    let StepKind::Reliability(c) = &d.steps[0].kind else {
        panic!()
    };
    let t = reliability::build(c).unwrap();
    (dir, t)
}
fn schema() -> Schema {
    Schema::new(vec![Field::new("x", DataType::String)])
}
fn row(s: &str) -> Row {
    Row {
        row: 9,
        values: vec![Value::Text(s.into())],
    }
}
#[test]
fn typed_batches_preserve_decimal_digits_nulls_and_original_row_positions() {
    let (d, mut t) = module(ECHO, "");
    t.output_schema(&schema()).unwrap();
    let Outcome::Many(rows) = t.apply(row("001")).unwrap() else {
        panic!()
    };
    assert_eq!(rows[0].row, 9);
    assert_eq!(
        rows[0].values,
        vec![Value::Text("001".into()), Value::Text("001".into())]
    );
    assert_eq!(t.finish().unwrap().count(), 0);
    let bytes = std::fs::read(d.path().join("udf.wasm")).unwrap();
    let hash = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let d=parse(&format!("[[steps]]\nname='udf'\ntype='external-udf'\ntransport='wasm'\nmodule={}\nmodule-sha256='{hash}'\ncolumns=['amount','id','flag']\noutputs={{a='decimal(38,2)',b='integer',c='boolean'}}\nbatch-size=2",toml::Value::String(d.path().join("udf.wasm").display().to_string()))).unwrap();
    let StepKind::Reliability(c) = &d.steps[0].kind else {
        panic!()
    };
    let mut t = reliability::build(c).unwrap();
    t.output_schema(&Schema::new(vec![
        Field::new(
            "amount",
            DataType::Decimal {
                precision: 38,
                scale: 2,
            },
        ),
        Field::new("id", DataType::Integer),
        Field::new("flag", DataType::Boolean),
    ]))
    .unwrap();
    t.apply(Row {
        row: 17,
        values: vec![
            Value::Decimal("9007199254740993.10".into()),
            Value::Int(i64::MAX),
            Value::Bool(true),
        ],
    })
    .unwrap();
    let Outcome::Many(rows) = t
        .apply(Row {
            row: 21,
            values: vec![Value::Null; 3],
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(&rows[0].values[..3], &rows[0].values[3..]);
    assert_eq!(rows[0].row, 17);
    assert_eq!(rows[1].row, 21);
    assert!(rows[1].values.iter().all(Value::is_null));
}
#[test]
fn checksum_import_start_and_missing_export_rejections_precede_execution() {
    let (dir, mut t) = module(ECHO, "");
    std::fs::write(dir.path().join("udf.wasm"), b"changed").unwrap();
    assert!(
        t.output_schema(&schema())
            .unwrap_err()
            .to_string()
            .contains("checksum")
    );
    for (wat, message) in [
        (
            ECHO.replace(
                "(memory (export",
                "(import \"wasi_snapshot_preview1\" \"fd_write\" (func)) (memory (export",
            ),
            "imports",
        ),
        (
            ECHO.replace(
                " (memory (export",
                " (func $start) (start $start) (memory (export",
            ),
            "start sections",
        ),
        (ECHO.replace("\"dealloc\"", "\"other\""), "dealloc"),
    ] {
        let (_d, mut t) = module(&wat, "");
        assert!(
            t.output_schema(&schema())
                .unwrap_err()
                .to_string()
                .contains(message)
        );
    }
}
#[test]
fn invalid_abi_pointers_and_output_lengths_fail_without_retrying_on_finish() {
    let bad_run = "(func (export \"run\") (param i32 i32) (result i64) i64.const -4294967292)";
    let at = ECHO.find(" (func (export \"run\")").unwrap();
    let end = ECHO.find(" (func (export \"dealloc\")").unwrap();
    let outside = format!("{}{}{}", &ECHO[..at], bad_run, &ECHO[end..]);
    let huge = format!(
        "{}(func (export \"run\") (param i32 i32) (result i64) i64.const 2048){}",
        &ECHO[..at],
        &ECHO[end..]
    );
    for (wat, extra, message) in [
        (
            ECHO.replace("i32.const 1)", "i32.const 2)"),
            "",
            "ABI version",
        ),
        (
            ECHO.replace("i32.const 1024)", "i32.const -1)"),
            "",
            "allocation",
        ),
        (outside, "", "outside memory"),
        (huge, "max-bytes=1024", "max-bytes"),
    ] {
        let (_d, mut t) = module(&wat, extra);
        t.output_schema(&schema()).unwrap();
        let e = t.apply(row("x")).err().unwrap().to_string();
        assert!(e.contains(message), "{e}");
        assert!(t.finish().is_err());
    }
}
fn forever() -> String {
    let at = ECHO.find(" (func (export \"run\")").unwrap();
    let end = ECHO.find(" (func (export \"dealloc\")").unwrap();
    format!(
        "{}(func (export \"run\") (param i32 i32) (result i64) (loop $l br $l) i64.const 0){}",
        &ECHO[..at],
        &ECHO[end..]
    )
}
#[test]
fn fuel_and_wall_deadlines_stop_infinite_guest_code() {
    for (extra, message) in [
        ("fuel=1000", "exhausted fuel"),
        ("fuel=100000000\ntimeout-ms=1", "timed out"),
    ] {
        let (_d, mut t) = module(&forever(), extra);
        t.output_schema(&schema()).unwrap();
        let started = Instant::now();
        let e = t.apply(row("x")).err().unwrap().to_string();
        assert!(e.contains(message), "{e}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(t.finish().is_err());
    }
}
#[test]
fn cancellation_is_checked_during_guest_execution() {
    let (_d, mut t) = module(&forever(), "fuel=100000000");
    t.output_schema(&schema()).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    t.set_control(Arc::new(AtomicBool::new(false)), Some(cancel.clone()));
    let started = Instant::now();
    let handle = std::thread::spawn(move || t.apply(row("x")).err().unwrap().to_string());
    std::thread::sleep(Duration::from_millis(10));
    cancel.store(true, Ordering::Relaxed);
    let error = handle.join().unwrap();
    assert!(error.contains("cancelled"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(2));
}
#[test]
fn linear_memory_initialization_and_growth_are_bounded() {
    let (_d, mut t) = module(
        &ECHO.replace("memory\") 1)", "memory\") 2)"),
        "memory='64 KiB'",
    );
    t.output_schema(&schema()).unwrap();
    assert!(t.apply(row("x")).is_err());
    let grown = ECHO.replace(
        "i32.const 1024)",
        "i32.const 1 memory.grow drop i32.const 1024)",
    );
    let (_d, mut t) = module(&grown, "memory='64 KiB'");
    t.output_schema(&schema()).unwrap();
    assert!(t.apply(row("x")).is_err());
    let (_d, mut t) = module(&grown, "memory='256 KiB'\nfuel=1000000");
    t.output_schema(&schema()).unwrap();
    let value = "x".repeat(90000);
    let Outcome::Many(rows) = t.apply(row(&value)).unwrap() else {
        panic!()
    };
    assert_eq!(rows[0].values[1], Value::Text(value));
}
#[test]
fn a_verified_module_is_frozen_for_the_run() {
    let (d, mut t) = module(ECHO, "");
    t.output_schema(&schema()).unwrap();
    std::fs::write(d.path().join("udf.wasm"), b"changed").unwrap();
    assert!(t.apply(row("old code remains pinned")).is_ok());
}
#[test]
fn bundled_binary_is_reproducible_from_its_reviewable_source() {
    let source = include_str!("../../../fixtures/reliability/echo-udf.wat");
    assert_eq!(
        wat::parse_str(source).unwrap(),
        include_bytes!("../../../fixtures/reliability/echo-udf.wasm")
    );
}
#[test]
fn structural_local_limits_apply_before_compilation() {
    let large = ECHO.replacen(
        "(module",
        &format!("(module (func (local {}))", "i64 ".repeat(10001)),
        1,
    );
    let (_d, mut t) = module(&large, "");
    assert!(
        t.output_schema(&schema())
            .unwrap_err()
            .to_string()
            .contains("local limit")
    );
    let wrong = ECHO.replace(
        "(export \"run\") (param i32 i32) (result i64)",
        "(export \"run\") (param i32 i32 i32) (result i64)",
    );
    let (_d, mut t) = module(&wrong, "");
    assert!(
        t.output_schema(&schema())
            .unwrap_err()
            .to_string()
            .contains("run with its ABI signature")
    );
}
#[test]
fn module_resources_are_part_of_usage_and_do_not_report_immediate_side_effects() {
    use hoppin_engine::{design, runner::RunOptions};
    let src = format!(
        "[[steps]]\nname='udf'\n{}",
        settings("echo.wasm", &"0".repeat(64), "")
    );
    let definition = design::Definition::parse(&src).unwrap();
    let opts = RunOptions {
        base_dir: std::env::temp_dir(),
        ..Default::default()
    };
    let usage = definition.usage(&opts);
    assert!(usage.unknown.is_empty());
    assert!(
        usage
            .effects
            .iter()
            .any(|e| e.act == design::Act::Read && e.shown == "echo.wasm")
    );
}
#[test]
fn data_segments_work_and_guest_state_resets_between_batches() {
    let wat = r#"(module (memory (export "memory") 1)
 (global $count (mut i32) (i32.const 0))
 (data (i32.const 0) "{\22rows\22:[[\220\22]]}")
 (func (export "hoppin_udf_abi") (result i32) i32.const 1)
 (func (export "alloc") (param i32) (result i32) i32.const 1024)
 (func (export "run") (param i32 i32) (result i64)
  global.get $count i32.const 1 i32.add global.set $count
  i32.const 11 global.get $count i32.const 48 i32.add i32.store8 i64.const 16)
 (func (export "dealloc") (param i32 i32)))"#;
    let (_d, mut t) = module(wat, "");
    t.output_schema(&schema()).unwrap();
    for _ in 0..3 {
        let Outcome::Many(rows) = t.apply(row("ignored")).unwrap() else {
            panic!()
        };
        assert_eq!(rows[0].values[1], Value::Text("1".into()));
    }
}
#[test]
fn pure_wasm_can_pause_at_a_quality_gate_without_publishing_a_parallel_branch() {
    use hoppin_engine::{
        reliability::QualityReview,
        runner::{RunOptions, run},
    };
    let (d, _) = module(ECHO, "");
    let module = d.path().join("udf.wasm");
    let bytes = std::fs::read(&module).unwrap();
    let hash = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let udf = settings("udf.wasm", &hash, "");
    let src = format!(
        "fail-on-rejected=true\n[[steps]]\nname='input'\ntype='data-grid'\ncolumns=['x']\nrows=[['001'],['002']]\n[[steps]]\nname='udf'\n{udf}\n[[steps]]\nname='gate'\ntype='quality-gate'\nrules=[{{name='volume',metric='row-count',max='1',action='hold'}}]\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n[[steps]]\nname='raw'\ntype='csv-output'\nfile='raw.csv'\n[[hops]]\nfrom='input'\nto='udf'\n[[hops]]\nfrom='udf'\nto='gate'\n[[hops]]\nfrom='gate'\nto='out'\n[[hops]]\nfrom='input'\nto='raw'"
    );
    for file in ["out.csv", "raw.csv"] {
        std::fs::write(d.path().join(file), "existing").unwrap();
    }
    let review = Arc::new(QualityReview::fresh());
    let error = run(
        &parse(&src).unwrap(),
        &RunOptions {
            base_dir: d.path().into(),
            quality_review: Some(review.clone()),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("approval required"), "{error}");
    assert_eq!(review.pending().len(), 1);
    for file in ["out.csv", "raw.csv"] {
        assert_eq!(
            std::fs::read_to_string(d.path().join(file)).unwrap(),
            "existing"
        );
    }
}
#[test]
fn wasm_previews_are_confined_to_allowed_module_roots() {
    use hoppin_engine::runner::{LocalPreview, RunOptions};
    let (d, _) = module(ECHO, "");
    let bytes = std::fs::read(d.path().join("udf.wasm")).unwrap();
    let hash = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let scratch = tempfile::tempdir().unwrap();
    let out = scratch.path().join("preview.csv");
    let src = format!(
        "fail-on-rejected=true\n[[steps]]\nname='input'\ntype='data-grid'\ncolumns=['x']\nrows=[['001']]\n[[steps]]\nname='udf'\n{}\n[[steps]]\nname='out'\ntype='csv-output'\nfile={}",
        settings("udf.wasm", &hash, ""),
        toml::Value::String(out.display().to_string())
    );
    let def = parse(&src).unwrap();
    let opts = RunOptions {
        base_dir: d.path().into(),
        ..Default::default()
    };
    let roots = vec![hoppin_core::paths::canonicalize(d.path()).unwrap()];
    let preview = LocalPreview {
        roots: &roots,
        scratch: scratch.path(),
    };
    assert_eq!(preview.run(&def, &opts).unwrap().report.written, 1);
    assert!(std::fs::read_to_string(out).unwrap().contains("001"));
    let roots = vec![hoppin_core::paths::canonicalize(scratch.path()).unwrap()];
    let blocked = LocalPreview {
        roots: &roots,
        scratch: scratch.path(),
    };
    assert!(
        blocked
            .plan(&def, &opts)
            .unwrap_err()
            .contains("outside the allowed folders")
    );
}
#[test]
fn json_escaping_is_bounded_before_calling_the_guest() {
    let (_d, mut t) = module(ECHO, "max-bytes=1024");
    t.output_schema(&schema()).unwrap();
    let error = t.apply(row(&"\0".repeat(300))).err().unwrap().to_string();
    assert!(error.contains("serialization exceeds max-bytes"), "{error}");
    assert!(t.finish().is_err());
}
