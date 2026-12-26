//! Ties what is said about a definition to what running it does: the broken
//! designs of `formal/tla/` and the findings of the design check
//! (`hoppin run --check`). See `formal/tla/tests.txt`.

use std::path::{Path, PathBuf};
use std::process::Command;

mod common;
use common::hoppin;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-formal-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn url(d: &Path) -> String {
    format!("sqlite://{}?mode=rwc", d.join("db.sqlite").display())
}

fn sql(url: &str, statement: &'static str) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            db.execute(statement).await.unwrap();
        });
}

fn rows(url: &str, table: &str) -> String {
    let query = format!("SELECT COUNT(*) AS n FROM {table}");
    let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", &query]);
    assert_eq!(code, Some(0), "{out}{err}");
    out.lines().nth(1).unwrap_or_default().to_string()
}

fn write(d: &Path, name: &str, text: &str) -> String {
    let path = d.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

fn run(file: &str, succeeds: bool) {
    let (code, out, err) = hoppin(&["run", file]);
    assert_eq!(code == Some(0), succeeds, "{out}{err}");
}

/// The codes of what `--check` finds.
fn findings(file: &str) -> Vec<String> {
    let (code, out, err) = hoppin(&["run", file, "--check", "--json"]);
    assert_eq!(code, Some(0), "{out}{err}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    answer["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect()
}

/// A pipeline that loads two rows into `t`; `output` is added to the output step.
fn load(d: &Path, output: &str) -> String {
    write(d, "in.csv", "id\n1\n2\n");
    let url = url(d);
    write(
        d,
        "load.toml",
        &format!(
            "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"t\"\n{output}\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
}

#[test]
fn an_append_is_warned_about_and_does_add_twice() {
    let d = dir("append");
    sql(&url(&d), "CREATE TABLE t (id TEXT)");
    let file = load(&d, "");
    assert!(findings(&file).contains(&"adds-again".into()));
    run(&file, true);
    run(&file, true);
    assert_eq!(rows(&url(&d), "t"), "4");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_upsert_is_not_warned_about_and_adds_once() {
    let d = dir("upsert");
    sql(&url(&d), "CREATE TABLE t (id TEXT PRIMARY KEY)");
    let file = load(&d, "mode = \"upsert\"\nkeys = [\"id\"]");
    assert!(!findings(&file).contains(&"adds-again".into()));
    run(&file, true);
    run(&file, true);
    assert_eq!(rows(&url(&d), "t"), "2");
    std::fs::remove_dir_all(d).unwrap();
}

/// Workflow that runs `load.toml` and then `rest`.
fn after_load(d: &Path, rest: &str) -> String {
    write(
        d,
        "flow.toml",
        &format!(
            "name = \"flow\"\n[[actions]]\nname = \"load\"\ntype = \"pipeline\"\nfile = \"load.toml\"\n{rest}"
        ),
    )
}

#[test]
fn a_failure_after_an_append_is_warned_about_and_a_rerun_adds_twice() {
    let d = dir("rerun");
    sql(&url(&d), "CREATE TABLE t (id TEXT)");
    load(&d, "");
    let flow = after_load(
        &d,
        "[[actions]]\nname = \"stop\"\ntype = \"fail\"\n[[hops]]\nfrom = \"load\"\nto = \"stop\"\n",
    );
    assert!(findings(&flow).contains(&"rerun-adds-again".into()));
    run(&flow, false);
    run(&flow, false);
    assert_eq!(rows(&url(&d), "t"), "4");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_failure_that_only_reaches_a_log_is_warned_about_and_ends_as_a_success() {
    let d = dir("hidden");
    load(&d, "");
    // No table: the load fails.
    let flow = after_load(
        &d,
        "[[actions]]\nname = \"tell\"\ntype = \"log\"\ntext = \"failed\"\n\
         [[hops]]\nfrom = \"load\"\nto = \"tell\"\nwhen = \"failure\"\n",
    );
    sql(&url(&d), "CREATE TABLE t (other INTEGER NOT NULL)");
    assert!(findings(&flow).contains(&"failure-ends-ok".into()));
    run(&flow, true);
    assert_eq!(rows(&url(&d), "t"), "0");
    std::fs::remove_dir_all(d).unwrap();
}

/// `Recovery.tla`: two resumes at once, and a resume of a capture that is
/// not complete.
#[test]
fn two_resumes_at_once_write_each_output_once() {
    let d = dir("resume");
    let url = url(&d);
    let mut input = String::from("id\n");
    (0..20_000).for_each(|i| input.push_str(&format!("{i}\n")));
    write(&d, "in.csv", &input);
    let def = write(
        &d,
        "two.toml",
        &format!(
            "name = \"two\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"a\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"a\"\n\
             [[steps]]\nname = \"b\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"b\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"a\"\n[[hops]]\nfrom = \"in\"\nto = \"b\"\n"
        ),
    );
    let captured = d.join("captured");
    let captured_arg = captured.to_str().unwrap();
    // The tables are missing: the rows are captured, nothing is written.
    let (code, out, err) = hoppin(&["run", "--recoverable", captured_arg, &def]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(captured.join("ready.json").exists(), "{out}{err}");
    sql(&url, "CREATE TABLE a (id TEXT)");
    sql(&url, "CREATE TABLE b (id TEXT)");

    let resume = || {
        let connection = |name: &str| format!("{name}={url}");
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["run", "--resume", captured_arg])
            .args(["--connection", &connection("a")])
            .args(["--connection", &connection("b")])
            .output()
            .unwrap()
    };

    // A capture without ready.json is refused.
    std::fs::rename(captured.join("ready.json"), d.join("ready.json")).unwrap();
    assert!(!resume().status.success());
    assert_eq!(rows(&url, "a"), "0");
    std::fs::rename(d.join("ready.json"), captured.join("ready.json")).unwrap();

    let both = std::thread::scope(|s| {
        let first = s.spawn(resume);
        let second = s.spawn(resume);
        [first.join().unwrap(), second.join().unwrap()]
    });
    // One may lose the race for the database; neither may write twice.
    assert!(both.iter().any(|o| o.status.success()), "{both:?}");
    assert!(resume().status.success());
    assert_eq!(rows(&url, "a"), "20000");
    assert_eq!(rows(&url, "b"), "20000");
    std::fs::remove_dir_all(d).unwrap();
}

/// `Checkpoint.tla`, `UPSERT=FALSE`: a stop after the output and before the
/// state file is saved makes an appending incremental run add its rows again.
/// Taking the state file away leaves what such a stop leaves.
#[test]
fn an_incremental_append_adds_twice_when_the_mark_was_not_saved() {
    let d = dir("mark");
    let url = url(&d);
    sql(&url, "CREATE TABLE src (id INTEGER PRIMARY KEY)");
    sql(&url, "CREATE TABLE t (id INTEGER)");
    sql(&url, "INSERT INTO src VALUES (1), (2)");
    let file = write(
        &d,
        "inc.toml",
        &format!(
            "name = \"inc\"\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
             table = \"src\"\nincremental = \"id\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"t\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    );
    assert!(findings(&file).contains(&"incremental-adds-again".into()));
    run(&file, true);
    run(&file, true);
    assert_eq!(rows(&url, "t"), "2", "the saved mark skips the rows");
    std::fs::remove_file(d.join("inc.state.json")).unwrap();
    run(&file, true);
    assert_eq!(rows(&url, "t"), "4");
    std::fs::remove_dir_all(d).unwrap();
}
