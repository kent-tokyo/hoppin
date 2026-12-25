//! `hoppin hop` refuses wrong arguments with a message that says why.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/sales-project")
}

fn hop(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .arg("hop")
        .args(args)
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn help() {
    for args in [
        &[][..],
        &["help"],
        &["analyze", "-h"],
        &["import", "--help"],
    ] {
        let (code, out, _) = hop(args);
        assert_eq!(code, Some(0), "{args:?}");
        assert!(out.contains("analyze"), "{args:?}: {out}");
    }
}

#[test]
fn refusals() {
    let root = fixture();
    let root = root.to_str().unwrap();
    let pipe = format!("{root}/pipelines/01-load-sales.hpl");
    let wf = format!("{root}/main.hwf");
    for (args, want) in [
        (vec!["analyse"], "did you mean `analyze`"),
        (vec!["zzz"], "commands:"),
        (vec!["analyze", "--nope"], "unknown option"),
        (vec!["analyze", root, root], "one project folder"),
        (vec!["analyze", "--env"], "--env needs"),
        (vec!["script-fingerprint"], "one .hpl"),
        (vec!["script-fingerprint", &pipe], "--step"),
        (vec!["script-fingerprint", "--step"], "needs a transform"),
        (vec!["script-fingerprint", "--x"], "unknown or repeated"),
        (vec!["script-fingerprint", "a", "b"], "one pipeline file"),
        (
            vec!["script-fingerprint", &wf, "--step", "a"],
            "needs a pipeline",
        ),
        (vec!["import"], "give a .hpl"),
        (vec!["import", "--nope"], "unknown option"),
        (vec!["import", "a", "b"], "one project folder"),
        (vec!["import", "-o"], "-o needs"),
        (vec!["import", "--env"], "--env needs"),
        (vec!["import", "--csv-manifest"], "needs a JSON file"),
        (
            vec!["import", "--csv-manifest", "a", "--csv-manifest", "b"],
            "once",
        ),
        (
            vec![
                "import",
                "--year-guard-policy",
                "a",
                "--year-guard-policy",
                "b",
            ],
            "once",
        ),
        (vec!["import", "--year-guard-policy"], "needs a JSON file"),
        (vec!["import", "--fallback-policy"], "needs a JSON file"),
        (
            vec!["import", "--staged-replace-policy"],
            "needs a JSON file",
        ),
        (
            vec![
                "import",
                "--staged-replace-policy",
                "a",
                "--staged-replace-policy",
                "b",
            ],
            "once",
        ),
        (vec!["import", root, "-o", "x.toml"], "single input file"),
        (
            vec!["import", &pipe, "--staged-replace-policy", "none.json"],
            "project folder",
        ),
    ] {
        let (code, out, err) = hop(&args);
        assert_ne!(code, Some(0), "{args:?}");
        let text = format!("{out}{err}");
        assert!(text.contains(want), "{args:?}: {text}");
    }
}

#[test]
fn import_dry_run_and_empty_folder() {
    let pipe = format!("{}/pipelines/01-load-sales.hpl", fixture().display());
    let (code, out, err) = hop(&["import", &pipe, "--dry-run"]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("dry run"), "{out}");
    let empty = std::env::temp_dir().join(format!("hoppin-hop-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    let (code, _, err) = hop(&["import", empty.to_str().unwrap()]);
    assert_ne!(code, Some(0));
    assert!(err.contains("no .hpl or .hwf"), "{err}");
}
