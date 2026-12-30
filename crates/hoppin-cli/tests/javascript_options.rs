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
