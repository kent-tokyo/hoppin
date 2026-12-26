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

#[test]
fn check_table() {
    let d = folder();
    let url = format!(
        "url = \"sqlite://{}?mode=rwc\"",
        d.join("t.db").display().to_string().replace('\\', "/")
    );
    let sql = |statement: &str| ok(&d, "sql", &format!("{url}\nsql = \"{statement}\""));
    let table = |rest: &str| format!("{url}\ntable = \"sales\"\n{rest}");
    sql("CREATE TABLE sales (id INTEGER, at TEXT)");
    fails(&d, "check-table", &table(""), "fewer than min-rows 1");
    fails(
        &d,
        "check-table",
        &table("column = \"at\"\nmax-age = \"1d\""),
        "no date in at",
    );
    sql(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10) \
         INSERT INTO sales SELECT i, '2000-01-01 00:00:00' FROM n",
    );
    ok(&d, "check-table", &table(""));
    ok(&d, "check-table", &table("min-rows = 10\nmax-rows = 10"));
    fails(
        &d,
        "check-table",
        &table("max-rows = 9"),
        "more than max-rows 9",
    );
    let fresh = "column = \"at\"\nmax-age = \"2d\"\ntime-zone = \"UTC\"";
    fails(&d, "check-table", &table(fresh), "older than max-age 2d");
    sql("INSERT INTO sales VALUES (11, datetime('now'))");
    ok(&d, "check-table", &table(fresh));
    sql("UPDATE sales SET at = '9999-12-31' WHERE id = 1");
    fails(&d, "check-table", &table(fresh), "in the future");
    sql("UPDATE sales SET at = 'soon' WHERE id = 1");
    fails(&d, "check-table", &table(fresh), "not a date or a time");

    // The change since the last run: a first run has nothing to compare with.
    let change = table("max-decrease = 30\nmax-increase = 100");
    ok(&d, "check-table", &change);
    sql("DELETE FROM sales WHERE id <= 3");
    ok(&d, "check-table", &change);
    sql("DELETE FROM sales WHERE id <= 7");
    fails(
        &d,
        "check-table",
        &change,
        "fell by more than max-decrease 30%",
    );
    // Told once: the next run compares with what that one counted.
    ok(&d, "check-table", &change);
    sql("INSERT INTO sales SELECT * FROM sales; INSERT INTO sales SELECT * FROM sales");
    fails(
        &d,
        "check-table",
        &change,
        "grew by more than max-increase 100%",
    );
    let state = std::fs::read_to_string(d.join(".hoppin/table-checks.json")).unwrap();
    assert!(state.contains("\"rows\""), "{state}");

    // A condition picks the rows that are counted and looked at.
    ok(
        &d,
        "check-table",
        &table("where = \"id = 8 OR id = 9\"\nmin-rows = 1"),
    );
    fails(
        &d,
        "check-table",
        &table("where = \"id > 100\""),
        "fewer than min-rows 1",
    );
    fails(
        &d,
        "check-table",
        &table(
            "where = \"id > 1 AND id < 11\"\ncolumn = \"at\"\nmax-age = \"2d\"\ntime-zone = \"UTC\"",
        ),
        "older than max-age",
    );
    ok(
        &d,
        "check-table",
        &format!(
            "{url}\nquery = \"SELECT id AS n FROM sales\"\nwhere = \"n = 8;\"\nmin-rows = 4\nmax-rows = 4"
        ),
    );
    ok(
        &d,
        "check-table",
        &format!(
            "{url}\nquery = \"SELECT * FROM sales WHERE id = 8; \"\nmin-rows = 4\nmax-rows = 4"
        ),
    );
    fails(
        &d,
        "check-table",
        &format!("{url}\ntable = \"nothing\""),
        "nothing",
    );
}

#[test]
fn check_table_retries_and_reports() {
    let d = folder();
    let url = format!(
        "sqlite://{}?mode=rwc",
        d.join("r.db").display().to_string().replace('\\', "/")
    );
    let run_src = |src: &str| {
        let def = parse(src).unwrap_or_else(|e| panic!("{src}: {e}"));
        let opts = RunOptions {
            base_dir: d.to_path_buf(),
            ..RunOptions::default()
        };
        run(&def, &opts).unwrap()
    };
    let make = format!(
        "[[actions]]\nname = \"a\"\ntype = \"sql\"\nurl = \"{url}\"\nsql = \"CREATE TABLE t (i INTEGER); INSERT INTO t VALUES (1), (2)\"\n"
    );
    assert!(run_src(&make).ok);
    let watch = format!(
        "[parameters]\nURL = \"{url}\"\n\
         [[actions]]\nname = \"count\"\ntype = \"check-table\"\nurl = \"${{URL}}\"\ntable = \"t\"\nmax-decrease = 10\nretries = 1\nresult-variable = \"R\"\n\
         [[actions]]\nname = \"tell\"\ntype = \"log\"\ntext = \"got ${{R}}\"\n\
         [[hops]]\nfrom = \"count\"\nto = \"tell\"\nwhen = \"failure\"\n"
    );
    assert!(run_src(&watch).ok);
    assert!(run_src(&format!(
        "[[actions]]\nname = \"a\"\ntype = \"sql\"\nurl = \"{url}\"\nsql = \"DELETE FROM t WHERE i = 1\"\n"
    )).ok);
    // Both tries compare with the run before, so the fall is still seen.
    let r = run_src(&watch);
    let told = &r.actions.last().unwrap().message;
    assert!(
        told.starts_with("got t: 1 rows (2 the run before, -50.0%)"),
        "{told}"
    );
    // The settings survive writing the workflow out again.
    let def = parse(&watch).unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
}
