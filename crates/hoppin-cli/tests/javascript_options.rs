//! The options of a `javascript` step are read from the file.
#![cfg(feature = "javascript")]

mod common;

fn run(options: &str, script: &str) -> (bool, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("p.hoppin.toml");
    std::fs::write(
        &file,
        format!(
            r#"format = 1
name = "p"

[[steps]]
name = "in"
type = "data-grid"
columns = ["a"]
rows = [[""], ["0"]]

[[steps]]
name = "js"
type = "javascript"
script = '{script}'
outputs = [{{ variable = "r", type = "string" }}]
{options}

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#
        ),
    )
    .unwrap();
    let (ok, _, err) = common::hoppin_ok(&["run", file.to_str().unwrap()]);
    let out = std::fs::read_to_string(dir.path().join("out.csv")).unwrap_or_default();
    (ok, out, err)
}

#[test]
fn hop_columns_are_objects() {
    let script = r#"var r = a === null ? "null" : (a ? "y" : "n") + typeof a;"#;
    let (ok, plain, err) = run("", script);
    assert!(ok, "{err}");
    assert!(
        plain.contains("nstring") || plain.contains("ystring"),
        "{plain}"
    );
    let (ok, hop, err) = run("hop-columns = true", script);
    assert!(ok, "{err}");
    assert!(hop.contains("yobject"), "{hop}");
}

#[test]
fn the_time_limit_is_kept() {
    let (ok, _, err) = run("time-limit = 1", "while (true) {} var r = 1;");
    assert!(!ok);
    assert!(err.contains("time"), "{err}");
}

#[test]
fn a_with_statement_is_refused() {
    let (ok, _, err) = run("", "with (Math) { var r = max(1, 2); }");
    assert!(!ok);
    assert!(err.contains("with statements are not supported"), "{err}");
}

/// The engine does not know the system's time zone by itself.
#[cfg(unix)]
#[test]
fn dates_are_in_local_time() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("p.hoppin.toml");
    let definition = r#"format = 1
name = "p"

[[steps]]
name = "in"
type = "data-grid"
columns = ["a"]
rows = [["2024-07-15 13:45:10"], ["2024-12-15 13:45:10"]]

[[steps]]
name = "types"
type = "cast"
columns = { a = "timestamp" }

[[steps]]
name = "js"
type = "javascript"
script = 'var r = a.toISOString() + " " + a.getTimezoneOffset(); var same = a;'
outputs = [{ variable = "r", type = "string" }, { variable = "same", type = "timestamp" }]

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#;
    std::fs::write(&file, definition).unwrap();
    let done = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["run", file.to_str().unwrap()])
        .env("TZ", "America/New_York")
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    let out = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    for row in [
        "2024-07-15T17:45:10.000Z 240,2024-07-15 13:45:10",
        "2024-12-15T18:45:10.000Z 300,2024-12-15 13:45:10",
    ] {
        assert!(out.contains(row), "{out}");
    }
}
