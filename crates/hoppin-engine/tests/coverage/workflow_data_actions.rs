//! Workflow actions that work on a database, run tests, repeat and check.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_engine::runner::RunOptions;
use hoppin_engine::workflow::{WorkflowResult, parse, run};

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "hoppin-wf-data-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn one(d: &Path, ty: &str, body: &str) -> WorkflowResult {
    let src = format!("[[actions]]\nname = \"a\"\ntype = \"{ty}\"\n{body}\n");
    let def = parse(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
    let opts = RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &opts).unwrap_or_else(|e| panic!("{src}: {e}"))
}

#[track_caller]
fn ok(d: &Path, ty: &str, body: &str) {
    let r = one(d, ty, body);
    assert!(r.ok, "{ty} {body}: {}", r.actions[0].message);
}

#[track_caller]
fn fails(d: &Path, ty: &str, body: &str, want: &str) {
    let r = one(d, ty, body);
    let m = &r.actions[0].message;
    assert!(!r.ok && m.contains(want), "{ty} {body}: {m}");
}

#[test]
fn database_actions() {
    let d = folder();
    let url = format!(
        "url = \"sqlite://{}?mode=rwc\"",
        d.join("w.db").display().to_string().replace('\\', "/")
    );
    ok(
        &d,
        "sql",
        &format!("{url}\nsql = \"CREATE TABLE t (i INTEGER); INSERT INTO t VALUES (1)\""),
    );
    std::fs::write(d.join("s.sql"), "INSERT INTO t VALUES (2)").unwrap();
    ok(&d, "sql", &format!("{url}\nfile = \"s.sql\""));
    fails(
        &d,
        "sql",
        &format!("{url}\nfile = \"none.sql\""),
        "cannot read",
    );
    fails(
        &d,
        "sql",
        &format!("{url}\nsql = \"SELECT ${{ZZ}}\"\nvariables = [\"ZZ\"]"),
        "no value for ZZ",
    );
    ok(&d, "row-count", &format!("{url}\ntable = \"t\""));
    ok(
        &d,
        "row-count",
        &format!("{url}\nquery = \"SELECT i FROM t\"\nis = \"equal\"\nto = 2"),
    );
    fails(
        &d,
        "row-count",
        &format!("{url}\ntable = \"t\"\nis = \"less\""),
        "",
    );
    fails(&d, "row-count", &format!("{url}\ntable = \"none\""), "none");
    ok(&d, "check-db", &url);
    fails(&d, "check-db", "url = \"sqlite:///nonexistent/x.db\"", "");
}

#[test]
fn run_tests_action() {
    let d = folder();
    std::fs::write(d.join("in.csv"), "a\n1\n").unwrap();
    std::fs::write(
        d.join("p.hoppin.toml"),
        "[[steps]]\nname = \"r\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n",
    )
    .unwrap();
    fails(
        &d,
        "run-tests",
        "file = \"none.test.toml\"",
        "none.test.toml",
    );
    std::fs::write(d.join("bad.test.toml"), "nope = 1\n").unwrap();
    fails(&d, "run-tests", "file = \"bad.test.toml\"", "");
}

#[test]
fn repeats_and_rows() {
    let d = folder();
    std::fs::write(
        d.join("w.toml"),
        "[[actions]]\nname = \"l\"\ntype = \"log\"\ntext = \"x\"\n",
    )
    .unwrap();
    std::fs::write(
        d.join("end.toml"),
        "[[actions]]\nname = \"e\"\ntype = \"end-repeat\"\n",
    )
    .unwrap();
    ok(&d, "repeat", "file = \"end.toml\"");
    fails(
        &d,
        "repeat",
        "file = \"w.toml\"\nuntil = \"X\"\nuntil-value = \"\"\nmax = 2",
        "still not done",
    );
    let r = one(&d, "repeat", "file = \"w.toml\"\nmax = 2\nwait = 0");
    assert!(!r.actions.is_empty());
    std::fs::write(
        d.join("p.toml"),
        "[[steps]]\nname = \"r\"\ntype = \"data-grid\"\ncolumns = [\"v\"]\nrows = [[\"1\"]]\n",
    )
    .unwrap();
    ok(&d, "pipeline-each-row", "file = \"p.toml\"");
}

#[test]
fn checks_and_files() {
    let d = folder();
    for (body, want) in [
        (
            "value = \"a\"\nis = \"less\"\nto = \"b\"\nas = \"number\"",
            "a",
        ),
        ("value = \"1\"\nis = \"equal\"\nto = \"2\"", "`1`"),
    ] {
        fails(&d, "check", body, want);
    }
    fails(
        &d,
        "folder-empty",
        "folder = \"s3://b/x\"",
        "local folders only",
    );
    fails(
        &d,
        "file-metrics",
        "source = \"s3://b/x\"\nmetric = \"count\"\nis = \"equal\"\nvalue = \"0\"",
        "local files only",
    );
    fails(
        &d,
        "file-metrics",
        "source = \".\"\nmetric = \"count\"\nis = \"equal\"\nvalue = \"x\"",
        "file-metrics value",
    );
    ok(&d, "delete-folder", "folder = \"none\"");
    std::fs::write(d.join("f"), "x").unwrap();
    fails(&d, "delete-folder", "folder = \"f\"", "not a folder");
    ok(&d, "create-file", "file = \"f\"");
    fails(&d, "write-file", "file = \".\"\ntext = \"a\"", "cannot");
    ok(&d, "write-file", "file = \"deep/er/x\"\ntext = \"a\"");
}
