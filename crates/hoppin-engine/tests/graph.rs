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
