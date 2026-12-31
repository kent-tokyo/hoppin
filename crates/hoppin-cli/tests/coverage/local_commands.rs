//! `lineage`, `serve` refusals and `hop audit`/`reimport` outcomes.

use std::path::{Path, PathBuf};
use std::process::Command;

fn hoppin(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

fn fails(dir: &Path, args: &[&str], want: &str) {
    let (code, out) = hoppin(dir, args);
    assert_ne!(code, Some(0), "{args:?}: {out}");
    assert!(out.contains(want), "{args:?}: {out}");
}

#[test]
fn lineage_in_every_format() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fails(d, &["lineage", "--folder"], "--folder needs a directory");
    fails(d, &["lineage", "--what"], "unknown option");
    fails(d, &["lineage", "--json", "--mermaid"], "choose one of");
    fails(d, &["lineage", "--folder", "none"], "not a folder");
    let (code, out) = hoppin(d, &["lineage", "--help"]);
    assert_eq!(code, Some(0), "{out}");
    let (_, out) = hoppin(d, &["lineage"]);
    assert!(out.contains("No pipelines or workflows"), "{out}");

    std::fs::write(
        d.join("load.toml"),
        "name = 'load \"x\"'\n\
         [[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n\
         [[steps]]\nname='db'\ntype='db-output'\nurl='sqlite:app.db'\ntable='<sales>'\n\
         [[steps]]\nname='p'\ntype='csv-input'\nfile='${WHERE}/in.csv'\n\
         [[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n",
    )
    .unwrap();
    std::fs::write(
        d.join("flow.toml"),
        "[[actions]]\nname='run'\ntype='pipeline'\nfile='load.toml'\n",
    )
    .unwrap();
    std::fs::write(d.join("bad.toml"), "[[steps]]\nname='x'\ntype='nope'\n").unwrap();
    let (code, out) = hoppin(d, &["lineage", "--folder", "."]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("-->"), "{out}");
    let (code, out) = hoppin(d, &["lineage", "--json"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("\"edges\""), "{out}");
    let (code, out) = hoppin(d, &["lineage", "--mermaid"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.starts_with("flowchart LR"), "{out}");
}

#[test]
fn serve_refuses_what_it_cannot_do() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let (code, out) = hoppin(d, &["serve", "--help"]);
    assert_eq!(code, Some(0), "{out}");
    for (args, want) in [
        (vec!["serve", "--port"], "needs a value"),
        (vec!["serve", "--port", "x"], "invalid port"),
        (vec!["serve", "--host", "x"], "invalid address"),
        (vec!["serve", "--keep-days", "x"], "invalid number"),
        (vec!["serve", "--nope"], "unknown option"),
        (vec!["serve", "--folder", "none"], "--folder none"),
    ] {
        fails(d, &args, want);
    }
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let (code, out) = hoppin(
        d,
        &[
            "serve",
            "--port",
            &port,
            "--no-history",
            "--no-ai",
            "--no-keychain",
            "--history",
            "h.sqlite",
        ],
    );
    assert_eq!(code, Some(3), "{out}");
}

fn brackets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/brackets")
}

#[test]
fn hop_audit_and_reimport_report_each_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fails(d, &["hop", "audit", "none"], "not found");
    fails(d, &["hop", "audit", "."], "no definitions converted");
    let (code, out) = hoppin(d, &["hop", "audit", "--help"]);
    assert_eq!(code, Some(0), "{out}");
    let (code, out) = hoppin(d, &["hop", "reimport", "--help"]);
    assert_eq!(code, Some(0), "{out}");
    fails(d, &["hop", "audit", ".", "--nope"], "nope");

    let source = std::fs::read_to_string(brackets().join("script.hpl")).unwrap();
    std::fs::write(d.join("p.hpl"), &source).unwrap();
    let (code, out) = hoppin(d, &["hop", "import", "p.hpl"]);
    assert_eq!(code, Some(0), "{out}");
    let made = std::fs::read_to_string(d.join("p.hoppin.toml")).unwrap();
    let (code, out) = hoppin(d, &["hop", "audit", "p.hoppin.toml", "--json"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("\"current\""), "{out}");

    // Changed by hand, a converter change and a Hop file that is gone.
    std::fs::write(
        d.join("p.hoppin.toml"),
        made.replace("name = \"出力\"", "name = \"書出\""),
    )
    .unwrap();
    std::fs::write(
        d.join("gone.hoppin.toml"),
        "[[steps]]\nname='x'\ntype='pass'\n",
    )
    .unwrap();
    std::fs::write(d.join("broken.hpl"), "<pipeline>").unwrap();
    std::fs::write(
        d.join("broken.hoppin.toml"),
        "[[steps]]\nname='x'\ntype='pass'\n",
    )
    .unwrap();
    std::fs::write(d.join("odd.hpl"), &source).unwrap();
    std::fs::write(
        d.join("odd.hoppin.toml"),
        "# Imported from odd.hpl. Not carried over: x\nnot toml [",
    )
    .unwrap();
    let (code, out) = hoppin(d, &["hop", "audit", ".", "--json"]);
    assert_eq!(code, Some(2), "{out}");
    let (code, out) = hoppin(d, &["hop", "audit", "."]);
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("to look at"), "{out}");
    let (_, out) = hoppin(d, &["hop", "reimport", ".", "--json", "--dry-run"]);
    assert!(out.contains("\"dry_run\":true"), "{out}");
    let (_, out) = hoppin(d, &["hop", "reimport", ".", "--force", "--dry-run"]);
    assert!(out.contains("would"), "{out}");
    let (_, out) = hoppin(d, &["hop", "reimport", ".", "--force"]);
    assert!(out.contains("rewritten"), "{out}");
    let (_, out) = hoppin(d, &["hop", "reimport", "."]);
    assert!(out.contains("definitions:"), "{out}");

    // A conversion with an environment file needs it again.
    std::fs::write(d.join("env.json"), "{\"variables\":[]}").unwrap();
    std::fs::write(d.join("e.hpl"), &source).unwrap();
    let (code, out) = hoppin(d, &["hop", "import", "e.hpl", "--env", "env.json"]);
    assert_eq!(code, Some(0), "{out}");
    let (_, out) = hoppin(d, &["hop", "audit", "e.hoppin.toml"]);
    assert!(out.contains("--env"), "{out}");
    let (_, out) = hoppin(d, &["hop", "audit", "e.hoppin.toml", "--env", "env.json"]);
    assert!(out.contains("definitions"), "{out}");
}

#[test]
fn a_run_is_written_to_the_audit_log_of_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir(d.join(".hoppin")).unwrap();
    std::fs::write(
        d.join("load.toml"),
        "[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['a']\nrows=[['1']]\n\
         [[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n",
    )
    .unwrap();
    let (code, out) = hoppin(d, &["run", "load.toml"]);
    assert_eq!(code, Some(0), "{out}");
    let history = std::fs::read(d.join(".hoppin/history.sqlite")).unwrap();
    let has = |part: &[u8]| history.windows(part.len()).any(|w| w == part);
    assert!(has(b"load.toml") && has(b"CLI"), "no audit entry");
}

#[test]
fn appending_to_a_database_checks_its_options() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("in.csv"), "id,qty,month\n1,2,202612\nTotal,2,\n").unwrap();
    let url = "sqlite:app.db?mode=rwc";
    let base = ["db", "load", "--url", url, "--mode", "append"];
    let with = |more: &[&'static str]| [&base[..], more].concat();

    let (code, out) = hoppin(
        d,
        &with(&[
            "--table",
            "sales",
            "--sum-columns",
            "qty",
            "--encoding",
            "auto",
            "--null",
            "-",
            "--skip-total-rows",
            "--skip-total-rows",
            "--skip-rows",
            "id=Total",
            "--match-columns",
            "position",
            "--columns",
            "id,qty,month",
            "--history-table",
            "h",
            "--load-id",
            "x1",
            "--add-column",
            "src=text:a",
            "in.csv",
        ]),
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("dry run"), "{out}");
    let (code, out) = hoppin(
        d,
        &with(&["--table", "s.sales", "--columns", "id,qty", "in.csv"]),
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("dry run"), "{out}");
    let (code, out) = hoppin(d, &with(&["--help"]));
    assert_eq!(code, Some(0), "{out}");

    for (args, why) in [
        (with(&["in.csv"]), "--table is required"),
        (with(&["--table", "t"]), "no input files"),
        (with(&["--table"]), "needs a value"),
        (with(&["--table", "t", "--max-change", "1"]), "--max-change"),
        (with(&["--table", "t", "--nope"]), "unknown option"),
        (
            with(&["--table", "t", "--encoding", "x", "in.csv"]),
            "--encoding",
        ),
        (vec!["db", "load", "--mode", "upsert"], "replace or append"),
        (vec!["db", "load", "--url"], "needs a value"),
        (
            vec!["db", "load", "--mode", "append", "--table", "t", "in.csv"],
            "HOPPIN_DB_URL",
        ),
    ] {
        fails(d, &args, why);
    }
}
