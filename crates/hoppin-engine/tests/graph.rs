//! Pipelines as graphs: several inputs and outputs, branches, merges,
//! filter routes and error routes.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, plan, run};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-graph-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(d: &Path) -> RunOptions {
    RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    }
}

fn read(d: &Path, f: &str) -> String {
    std::fs::read_to_string(d.join(f)).unwrap()
}

const STEPS: &str = r#"
[[steps]]
name = "東京"
type = "csv-input"
file = "tokyo.csv"

[[steps]]
name = "大阪"
type = "csv-input"
file = "osaka.csv"

[[steps]]
name = "金額チェック"
type = "filter"
condition = "金額 >= 0"

[[steps]]
name = "通常"
type = "csv-output"
file = "out/ok.csv"

[[steps]]
name = "マイナス"
type = "csv-output"
file = "out/minus.csv"

[[steps]]
name = "エラー"
type = "csv-output"
file = "out/errors.csv"

[[steps]]
name = "控え"
type = "csv-output"
file = "out/all.csv"
"#;

const HOPS: &str = r#"
[[hops]]
from = "東京"
to = "金額チェック"

[[hops]]
from = "大阪"
to = "金額チェック"

[[hops]]
from = "大阪"
to = "控え"

[[hops]]
from = "金額チェック"
to = "通常"

[[hops]]
from = "金額チェック"
to = "マイナス"
when = "false"

[[hops]]
from = "金額チェック"
to = "エラー"
when = "error"
"#;

#[test]
fn merge_branch_and_routes() {
    let d = dir("routes");
    std::fs::write(d.join("tokyo.csv"), "伝票,金額\nT1,\"12,000\"\nT2,▲300\n").unwrap();
    std::fs::write(d.join("osaka.csv"), "伝票,金額\nO1,500\nO2,abc\n").unwrap();
    let def = parse(&format!("{STEPS}{HOPS}")).unwrap();

    let p = plan(&def, &opts(&d)).unwrap();
    assert_eq!(p.inputs.len(), 2);
    assert_eq!(p.outputs.len(), 4);
    let errors = p.steps.iter().position(|s| s.name == "エラー").unwrap();
    let cols: Vec<&str> = p.schemas[errors]
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(
        cols,
        ["伝票", "金額", "error_step", "error_column", "error_reason"]
    );
    assert!(!d.join("out").exists(), "--check writes nothing");

    let r = run(&def, &opts(&d)).unwrap();
    assert_eq!(r.report.read, 4);
    assert_eq!(r.report.rejected, 0, "the error route took the bad row");
    // Merged rows arrive in any order: compare sorted lines.
    let sorted = |f: &str| {
        let text = read(&d, f);
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines[1..].sort();
        lines.join("\n")
    };
    assert_eq!(sorted("out/ok.csv"), "伝票,金額\nO1,500\nT1,\"12,000\"");
    assert_eq!(read(&d, "out/minus.csv"), "伝票,金額\nT2,▲300\n");
    let e = read(&d, "out/errors.csv");
    assert!(
        e.starts_with("伝票,金額,error_step,error_column,error_reason\nO2,abc,金額チェック,金額,"),
        "{e}"
    );
    assert_eq!(read(&d, "out/all.csv"), "伝票,金額\nO1,500\nO2,abc\n");
    let check = r.steps.iter().find(|s| s.name == "金額チェック").unwrap();
    assert_eq!(
        (
            check.rows_in,
            check.rows_out,
            check.to_false,
            check.to_error
        ),
        (4, 2, 1, 1)
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn copy_distribute_and_backpressure() {
    let d = dir("many");
    let mut csv = String::from("no,amount\n");
    for i in 0..20_000 {
        csv.push_str(&format!("{i},{}\n", i % 7));
    }
    std::fs::write(d.join("in.csv"), csv).unwrap();
    let src = |send: &str| {
        format!(
            "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n\
             [[steps]]\nname='split'\ntype='pass'\nsend='{send}'\n\
             [[steps]]\nname='a'\ntype='csv-output'\nfile='a.csv'\n\
             [[steps]]\nname='b'\ntype='csv-output'\nfile='b.csv'\n\
             [[hops]]\nfrom='in'\nto='split'\n[[hops]]\nfrom='split'\nto='a'\n[[hops]]\nfrom='split'\nto='b'\n"
        )
    };
    let lines = |f: &str| read(&d, f).lines().count() - 1;
    let r = run(&parse(&src("copy")).unwrap(), &opts(&d)).unwrap();
    assert_eq!((lines("a.csv"), lines("b.csv")), (20_000, 20_000));
    assert_eq!(r.report.written, 40_000);
    let r = run(&parse(&src("distribute")).unwrap(), &opts(&d)).unwrap();
    assert_eq!(lines("a.csv") + lines("b.csv"), 20_000);
    assert!(lines("a.csv") > 0 && lines("b.csv") > 0);
    assert_eq!(r.report.written, 20_000);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn friendly_graph_errors() {
    let d = dir("errors");
    std::fs::write(d.join("a.csv"), "x,y\n1,2\n").unwrap();
    std::fs::write(d.join("b.csv"), "x,z\n1,2\n").unwrap();
    let def = parse(
        "[[steps]]\nname='a'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='b'\ntype='csv-input'\nfile='b.csv'\n\
         [[steps]]\nname='out'\ntype='csv-output'\nfile='o.csv'\n\
         [[hops]]\nfrom='a'\nto='out'\n[[hops]]\nfrom='b'\nto='out'\n",
    )
    .unwrap();
    let e = plan(&def, &opts(&d)).unwrap_err();
    assert!(
        e.contains("gets rows from `a` and `b` with different columns"),
        "{e}"
    );
    assert!(e.contains("a: x, y") && e.contains("b: x, z"), "{e}");

    let def = parse(
        "[[steps]]\nname='a'\ntype='csv-input'\nfile='a.csv'\n\
         [[steps]]\nname='o1'\ntype='csv-output'\nfile='o.csv'\n[[steps]]\nname='o2'\ntype='csv-output'\nfile='./o.csv'\n\
         [[hops]]\nfrom='a'\nto='o1'\n[[hops]]\nfrom='a'\nto='o2'\n",
    )
    .unwrap();
    let e = plan(&def, &opts(&d)).unwrap_err();
    assert!(e.contains("both write"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

/// One output fails: no output is written.
#[test]
fn all_or_nothing() {
    let d = dir("atomic");
    std::fs::write(d.join("a.csv"), "x\n1\n2\n").unwrap();
    std::fs::write(d.join("blocker"), "a file, not a folder").unwrap();
    let def = parse(
        "[[steps]]\nname='a'\ntype='csv-input'\nfile='a.csv'\n\
         [[steps]]\nname='good'\ntype='csv-output'\nfile='good.csv'\n\
         [[steps]]\nname='bad'\ntype='csv-output'\nfile='blocker/bad.csv'\n\
         [[hops]]\nfrom='a'\nto='good'\n[[hops]]\nfrom='a'\nto='bad'\n",
    )
    .unwrap();
    let e = run(&def, &opts(&d)).unwrap_err();
    assert!(e.contains("step `bad`"), "{e}");
    assert!(!d.join("good.csv").exists());
    let leftovers: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("hoppin"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// An Excel input with a cell range reads only those cells.
#[test]
fn excel_input_range() {
    let d = dir("excel-range");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/excel/report_layout.xlsx");
    std::fs::copy(fixture, d.join("report.xlsx")).unwrap();
    let def = parse(
        r#"
[[steps]]
name = "明細"
type = "excel-input"
file = "report.xlsx"
range = "B4:C6"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    assert!(def.to_toml().contains("range = \"B4:C6\""));
    run(&def, &opts(&d)).unwrap();
    let out = read(&d, "out.csv");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "日付,得意先名");
    assert_eq!(lines.len(), 3, "{out}");

    let bad = parse(&def.to_toml().replace("B4:C6", "C6:B4")).unwrap();
    let e = run(&bad, &opts(&d)).unwrap_err();
    assert!(e.contains("range"), "{e}");
}

#[test]
fn progress_ends_with_the_final_counts() {
    let d = dir("progress");
    let mut csv = String::from("品名,数量\n");
    for i in 0..3000 {
        csv.push_str(&format!("品{i},{}\n", i % 7));
    }
    std::fs::write(d.join("in.csv"), csv).unwrap();
    let def = parse(
        r#"
format = 1
name = "進捗"

[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "多い"
type = "filter"
condition = "数量 >= 3"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let progress = std::sync::Arc::new(hoppin_engine::runner::Progress::new());
    let o = RunOptions {
        progress: Some(progress.clone()),
        ..opts(&d)
    };
    let result = run(&def, &o).unwrap();
    let mut seen = progress.snapshot();
    seen.sort_by_key(|r| def.steps.iter().position(|s| s.name == r.name));
    assert_eq!(seen, result.steps);
    assert_eq!(seen[0].rows_out, 3000);
}

const BIG: &str = r#"
format = 1
name = "大量"

[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

#[test]
fn cancelled_runs_write_nothing() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let d = dir("cancel");
    let mut csv = String::from("番号,金額\n");
    for i in 0..300_000 {
        csv.push_str(&format!("{i},{}\n", i % 1000));
    }
    std::fs::write(d.join("in.csv"), csv).unwrap();
    let def = parse(BIG).unwrap();

    // Cancelled before it starts.
    let cancel = Arc::new(AtomicBool::new(true));
    let o = RunOptions {
        cancel: Some(cancel.clone()),
        ..opts(&d)
    };
    let e = run(&def, &o).unwrap_err();
    assert_eq!(e, hoppin_engine::runner::CANCELLED);
    assert!(!d.join("out.csv").exists());

    // Cancelled while rows flow.
    cancel.store(false, Ordering::Relaxed);
    let progress = Arc::new(hoppin_engine::runner::Progress::new());
    let o = RunOptions {
        cancel: Some(cancel.clone()),
        progress: Some(progress.clone()),
        ..opts(&d)
    };
    let watcher = {
        let (cancel, progress) = (cancel.clone(), progress.clone());
        std::thread::spawn(move || {
            while progress.snapshot().iter().all(|r| r.rows_out == 0) {
                std::thread::yield_now();
            }
            cancel.store(true, Ordering::Relaxed);
        })
    };
    let e = run(&def, &o).unwrap_err();
    watcher.join().unwrap();
    assert_eq!(e, hoppin_engine::runner::CANCELLED);
    assert!(!d.join("out.csv").exists());
}

#[test]
fn cancellation_interrupts_fixed_and_field_delays() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    for (case, setting) in [
        ("fixed", "type = \"delay\"\nmillis = 5000"),
        (
            "field",
            "type = \"delay-fields\"\namount = 0\nscale = 1\ntimeout-field = \"amount\"",
        ),
    ] {
        let d = dir(&format!("delay-cancel-{case}"));
        std::fs::write(d.join("in.csv"), "amount\n5000\n").unwrap();
        let definition = parse(&format!(
            r#"
format = 1
name = "delay cancel"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "delay"
{setting}
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
"#
        ))
        .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let options = RunOptions {
            cancel: Some(cancel.clone()),
            ..opts(&d)
        };
        let (send, recv) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = send.send(run(&definition, &options));
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        cancel.store(true, Ordering::Relaxed);
        let result = recv
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("delay ignored cancellation");
        assert_eq!(result.unwrap_err(), hoppin_engine::runner::CANCELLED);
        worker.join().unwrap();
        assert!(!d.join("out.csv").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn every_rejected_row_goes_to_the_reject_file() {
    let d = dir("rejects");
    let mut csv = String::from("品名,数量\n");
    for i in 0..40 {
        // Every other row has a quantity that is not a whole number.
        let q = if i % 2 == 0 {
            format!("{i}")
        } else {
            format!("\"{i},5\"")
        };
        csv.push_str(&format!("品{i},{q}\n"));
    }
    std::fs::write(d.join("in.csv"), csv).unwrap();
    let def = parse(
        r#"
format = 1
name = "除外"

[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "型"
type = "cast"
columns = { "数量" = "integer" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let file = d.join("rejected.csv");
    let o = RunOptions {
        reject_file: Some(file.clone()),
        ..opts(&d)
    };
    let r = run(&def, &o).unwrap();
    assert_eq!(r.report.rejected, 20);
    let text = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "\u{feff}step,file,row,column,reason,values");
    assert_eq!(lines.len(), 21, "{text}");
    assert!(lines[1].starts_with("型,型,"), "{}", lines[1]);
    assert!(lines[1].ends_with(",品1,\"1,5\""), "{}", lines[1]);

    // No rejected rows: no file.
    std::fs::remove_file(&file).unwrap();
    std::fs::write(d.join("in.csv"), "品名,数量\n品,1\n").unwrap();
    run(&def, &o).unwrap();
    assert!(!file.exists());
}

#[test]
fn rejected_rows_must_be_saved_before_output_is_committed() {
    let d = dir("reject-write-failure");
    std::fs::write(d.join("in.csv"), "id,quantity\n1,12\n2,bad\n").unwrap();
    std::fs::write(d.join("out.csv"), "previous output\n").unwrap();
    let def = parse(
        r#"
format = 1
name = "rejected rows"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "cast"
type = "cast"
columns = { quantity = "integer" }
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let options = RunOptions {
        reject_file: Some(d.clone()),
        ..opts(&d)
    };
    let error = run(&def, &options).unwrap_err();
    assert!(error.contains("cannot write rejected rows"), "{error}");
    assert_eq!(read(&d, "out.csv"), "previous output\n");
}

#[test]
fn pipeline_output_can_be_captured_to_durable_rows() {
    let d = dir("durable-capture");
    std::fs::write(d.join("in.csv"), "id,name\n1,東京\n2,大阪\n").unwrap();
    let def = parse(
        r#"
name = "durable capture"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let path = d.join("rows.bin");
    let capture = std::sync::Arc::new(hoppin_engine::runner::Capture::durable(
        "output",
        path.clone(),
    ));
    let options = RunOptions {
        capture: Some(capture.clone()),
        ..opts(&d)
    };
    run(&def, &options).unwrap();
    let mut rows = Vec::new();
    hoppin_engine::spill::read_durable_rows(&path, |row| {
        rows.push(row);
        Ok(())
    })
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].values[1].to_string(), "東京");
    assert_eq!(
        capture
            .schema
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .fields
            .len(),
        2
    );
    assert!(!d.join("out.csv").exists());
}

#[test]
fn multiple_outputs_can_be_captured_in_one_run() {
    let d = dir("durable-multiple");
    std::fs::write(d.join("in.csv"), "id,name\n1,東京\n2,大阪\n").unwrap();
    let def = parse(
        r#"
name = "multiple outputs"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "one"
type = "csv-output"
file = "one.csv"
[[steps]]
name = "two"
type = "csv-output"
file = "two.csv"
[[hops]]
from = "input"
to = "one"
[[hops]]
from = "input"
to = "two"
"#,
    )
    .unwrap();
    let files = std::collections::HashMap::from([
        ("one".to_string(), d.join("one.rows")),
        ("two".to_string(), d.join("two.rows")),
    ]);
    let capture = std::sync::Arc::new(hoppin_engine::runner::Capture::durable_outputs(
        files.clone(),
    ));
    run(
        &def,
        &RunOptions {
            capture: Some(capture),
            ..opts(&d)
        },
    )
    .unwrap();
    for path in files.values() {
        let mut rows = Vec::new();
        let info = hoppin_engine::spill::read_durable_rows(path, |row| {
            rows.push(row);
            Ok(())
        })
        .unwrap();
        assert_eq!(info.rows, 2);
        assert_eq!(rows[0].values[1].to_string(), "東京");
    }
    assert!(!d.join("one.csv").exists());
    assert!(!d.join("two.csv").exists());
}

#[test]
fn cancelled_workflows_stop_before_the_next_action() {
    let d = dir("cancel-wf");
    let wf = hoppin_engine::workflow::parse(
        r#"
format = 1
name = "月次"

[[actions]]
name = "記録"
type = "log"
text = "開始"
"#,
    )
    .unwrap();
    let o = RunOptions {
        cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            true,
        ))),
        ..opts(&d)
    };
    let e = hoppin_engine::workflow::run(&wf, &o).unwrap_err();
    assert!(e.contains("cancelled before action `記録`"), "{e}");
}

#[test]
fn workflows_resume_from_the_action_that_failed() {
    let d = dir("resume-wf");
    let wf = hoppin_engine::workflow::parse(
        r#"
format = 1
name = "月次"

[[actions]]
name = "準備"
type = "log"
text = "開始"

[[actions]]
name = "確認"
type = "file-exists"
file = "入力.csv"

[[actions]]
name = "完了"
type = "log"
text = "終了"

[[hops]]
from = "準備"
to = "確認"

[[hops]]
from = "確認"
to = "完了"
"#,
    )
    .unwrap();
    let first = hoppin_engine::workflow::run(&wf, &opts(&d)).unwrap();
    assert!(!first.ok);
    let ran: Vec<_> = first.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(ran, ["準備", "確認"]);

    std::fs::write(d.join("入力.csv"), "a\n1\n").unwrap();
    let o = RunOptions {
        resume_from: Some("確認".into()),
        ..opts(&d)
    };
    let again = hoppin_engine::workflow::run(&wf, &o).unwrap();
    assert!(again.ok);
    let ran: Vec<_> = again.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(ran, ["確認", "完了"]);

    let o = RunOptions {
        resume_from: Some("確忍".into()),
        ..opts(&d)
    };
    let e = hoppin_engine::workflow::run(&wf, &o).unwrap_err();
    assert!(e.contains("no action `確忍`"), "{e}");
}

/// `to-result` hands a pipeline's rows to the next pipeline in the
/// workflow, which reads them with `from-result` (a missing column is
/// NULL); run on its own, `from-result` gives no rows.
#[test]
fn rows_pass_between_pipelines() {
    let d = dir("result-rows");
    std::fs::write(
        d.join("出す.hoppin.toml"),
        r#"
format = 1
name = "出す"

[[steps]]
name = "行"
type = "data-grid"
columns = ["コード", "数量"]
rows = [["A", "2"], ["B", ""]]

[[steps]]
name = "渡す"
type = "to-result"
"#,
    )
    .unwrap();
    std::fs::write(
        d.join("受ける.hoppin.toml"),
        r#"
format = 1
name = "受ける"

[[steps]]
name = "受け取り"
type = "from-result"
columns = ["コード", "数量", "備考"]

[[steps]]
name = "書く"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let wf = hoppin_engine::workflow::parse(
        r#"
format = 1
name = "受け渡し"

[[actions]]
name = "出す"
type = "pipeline"
file = "出す.hoppin.toml"

[[actions]]
name = "受ける"
type = "pipeline"
file = "受ける.hoppin.toml"

[[hops]]
from = "出す"
to = "受ける"
"#,
    )
    .unwrap();
    let r = hoppin_engine::workflow::run(&wf, &opts(&d)).unwrap();
    assert!(r.ok, "{:?}", r.actions);
    assert_eq!(read(&d, "out.csv"), "コード,数量,備考\nA,2,\nB,,\n");

    let alone = hoppin_engine::definition::read(&d.join("受ける.hoppin.toml")).unwrap();
    hoppin_engine::runner::run(&alone, &opts(&d)).unwrap();
    assert_eq!(read(&d, "out.csv"), "コード,数量,備考\n");

    // Without `columns`: the columns handed on.
    std::fs::write(
        d.join("受ける.hoppin.toml"),
        "format = 1\nname = \"受ける\"\n[[steps]]\nname = \"受け取り\"\ntype = \"from-result\"\n[[steps]]\nname = \"書く\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    )
    .unwrap();
    let r = hoppin_engine::workflow::run(&wf, &opts(&d)).unwrap();
    assert!(r.ok, "{:?}", r.actions);
    assert_eq!(read(&d, "out.csv"), "コード,数量\nA,2\nB,\n");
}

/// `how = "cross"`: every left row with every right row.
#[test]
fn cross_join_pairs_every_row() {
    let d = dir("cross-join");
    let def = hoppin_engine::definition::parse(
        r#"
format = 1
name = "cross"

[[steps]]
name = "a"
type = "data-grid"
columns = ["x"]
rows = [["1"], ["2"]]

[[steps]]
name = "b"
type = "data-grid"
columns = ["y"]
rows = [["p"], ["q"], ["r"]]

[[steps]]
name = "j"
type = "join"
left = "a"
right = "b"
how = "cross"

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "a"
to = "j"

[[hops]]
from = "b"
to = "j"

[[hops]]
from = "j"
to = "out"
"#,
    )
    .unwrap();
    hoppin_engine::runner::run(&def, &opts(&d)).unwrap();
    let out = read(&d, "out.csv");
    let mut lines: Vec<&str> = out.lines().skip(1).collect();
    lines.sort();
    assert_eq!(lines, ["1,p", "1,q", "1,r", "2,p", "2,q", "2,r"]);
}

#[test]
fn xml_output_follows_the_template() {
    let d = dir("xml-output");
    let def = parse(
        r#"
format = 1
name = "xml"

[[steps]]
name = "a"
type = "data-grid"
columns = ["region", "id"]
rows = [["EU", "1"], ["EU", "2"], ["US", "3"]]

[[steps]]
name = "out"
type = "xml-output"
file = "out.xml"
compact = true
template = '''
<regions>
  <region hoppin:each="region" code="{region}">
    <order hoppin:each="row">{id}</order>
  </region>
</regions>
'''

[[hops]]
from = "a"
to = "out"
"#,
    )
    .unwrap();
    // The definition survives a round trip through TOML.
    assert_eq!(parse(&def.to_toml()).unwrap().steps, def.steps);
    run(&def, &opts(&d)).unwrap();
    assert_eq!(
        read(&d, "out.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<regions><region code=\"EU\"><order>1</order><order>2</order></region><region code=\"US\"><order>3</order></region></regions>"
    );
    let e = parse(&def.to_toml().replace("{id}", "{id"))
        .unwrap_err()
        .to_string();
    assert!(e.contains("`template`"), "{e}");
}

#[test]
fn properties_and_file_contents() {
    let d = dir("props");
    std::fs::write(
        d.join("app.properties"),
        "# settings\nhost = db.local\nport: 5432\n",
    )
    .unwrap();
    std::fs::create_dir_all(d.join("notes")).unwrap();
    std::fs::write(d.join("notes/a.txt"), "first").unwrap();
    std::fs::write(d.join("notes/b.txt"), "second\nline").unwrap();
    let def = parse(
        r#"
format = 1
name = "props"

[[steps]]
name = "p"
type = "properties-input"
file = "app.properties"

[[steps]]
name = "out"
type = "csv-output"
file = "props.csv"

[[steps]]
name = "missing"
type = "properties-input"
file = "none.properties"
required = false

[[steps]]
name = "out2"
type = "csv-output"
file = "none.csv"

[[steps]]
name = "files"
type = "file-list"
folder = "notes"
content = true

[[steps]]
name = "keep"
type = "select"
columns = ["short_filename", "content"]

[[steps]]
name = "by regex"
type = "file-list"
folder = "notes"
regex = "[a]\\.txt"

[[steps]]
name = "out4"
type = "csv-output"
file = "regex.csv"

[[hops]]
from = "by regex"
to = "out4"

[[steps]]
name = "out3"
type = "csv-output"
file = "notes.csv"

[[hops]]
from = "p"
to = "out"

[[hops]]
from = "missing"
to = "out2"

[[hops]]
from = "files"
to = "keep"

[[hops]]
from = "keep"
to = "out3"
"#,
    )
    .unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap().steps, def.steps);
    run(&def, &opts(&d)).unwrap();
    assert_eq!(
        read(&d, "props.csv"),
        "key,value\nhost,db.local\nport,5432\n"
    );
    assert_eq!(read(&d, "none.csv"), "key,value\n");
    let listed = read(&d, "regex.csv");
    assert!(
        listed.contains("a.txt") && !listed.contains("b.txt"),
        "{listed}"
    );
    assert_eq!(
        read(&d, "notes.csv"),
        "short_filename,content\na.txt,first\nb.txt,\"second\nline\"\n"
    );
}

#[test]
fn profiling_reports_each_step_without_changing_rows() {
    use hoppin_engine::runner::Progress;
    use std::sync::Arc;
    let d = dir("profile");
    std::fs::write(d.join("tokyo.csv"), "伝票,金額\nT1,100\nT2,-10\n").unwrap();
    std::fs::write(d.join("osaka.csv"), "伝票,金額\nO1,500\n").unwrap();
    let def = parse(&format!("{STEPS}{HOPS}")).unwrap();
    let plain = run(&def, &opts(&d)).unwrap();
    assert!(plain.steps.iter().all(|s| s.processing_ns.is_none()));
    let plain_out = read(&d, "out/ok.csv");
    let progress = Arc::new(Progress::profiled());
    let profiled = run(
        &def,
        &RunOptions {
            progress: Some(progress.clone()),
            ..opts(&d)
        },
    )
    .unwrap();
    assert_eq!(
        (plain.report.read, plain.report.written),
        (profiled.report.read, profiled.report.written)
    );
    let sorted = |s: String| {
        let mut lines: Vec<_> = s.lines().map(str::to_owned).collect();
        lines[1..].sort();
        lines
    };
    assert_eq!(sorted(plain_out), sorted(read(&d, "out/ok.csv")));
    assert_eq!(profiled.steps.len(), 7);
    assert!(profiled.steps.iter().all(|s| s.processing_ns.is_some()));
    assert!(
        profiled
            .steps
            .iter()
            .filter(|s| s.rows_in > 0)
            .all(|s| s.processing_ns.unwrap() > 0)
    );
    assert!(
        progress
            .snapshot()
            .iter()
            .all(|s| s.processing_ns.is_some())
    );
}

/// `Graph.tla`: one input feeds both sides of a join (one through a filter)
/// and a second output, with far more rows than the queues hold.
fn join_fed_twice(d: &Path, last: &str) -> Result<(), String> {
    let mut input = String::from("id\n");
    (0..50_000).for_each(|i| input.push_str(&format!("{i}\n")));
    std::fs::write(d.join("in.csv"), input).unwrap();
    let def = parse(&format!(
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "even"
type = "filter"
condition = "id % 2 = 0"
[[steps]]
name = "join"
type = "join"
left = "in"
right = "even"
keys = ["id"]
how = "left"
[[steps]]
name = "joined"
type = "csv-output"
file = "joined.csv"
[[steps]]
name = "all"
type = "csv-output"
file = "{last}"
[[hops]]
from = "in"
to = "join"
[[hops]]
from = "in"
to = "even"
[[hops]]
from = "even"
to = "join"
[[hops]]
from = "in"
to = "all"
[[hops]]
from = "join"
to = "joined"
"#
    ))?;
    let opts = opts(d);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run(&def, &opts).map(|_| ()).map_err(|e| e.to_string()));
    });
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .expect("the run stops: no deadlock")
}

#[test]
fn a_join_fed_twice_from_one_input_finishes() {
    let d = dir("fed-twice");
    join_fed_twice(&d, "all.csv").unwrap();
    assert_eq!(read(&d, "joined.csv").lines().count(), 50_001);
    assert_eq!(read(&d, "all.csv").lines().count(), 50_001);
}

#[test]
fn a_failing_output_stops_every_step_and_writes_nothing() {
    let d = dir("fed-twice-fails");
    std::fs::write(d.join("blocker"), "").unwrap();
    join_fed_twice(&d, "blocker/all.csv").unwrap_err();
    assert!(!d.join("joined.csv").exists());
}

#[test]
fn rejected_rows_are_counted_by_reason() {
    let d = dir("reasons");
    std::fs::write(d.join("in.csv"), "n,m\n1,1\nx,2\ny,3\n4,z\n").unwrap();
    let def = r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "types"
type = "cast"
columns = { n = "integer", m = "integer" }

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "in"
to = "types"

[[hops]]
from = "types"
to = "out"
"#;
    let def = parse(def).unwrap();
    let r = run(&def, &opts(&d)).unwrap();
    let types = r.steps.iter().find(|s| s.name == "types").unwrap();
    assert_eq!(types.rejected, 3);
    let counts: Vec<_> = types
        .reasons
        .iter()
        .map(|r| (r.column.as_deref(), r.reason.as_str(), r.rows))
        .collect();
    assert_eq!(
        counts,
        [
            (Some("n"), "`…` is not a valid integer", 2),
            (Some("m"), "`…` is not a valid integer", 1),
        ]
    );
}
