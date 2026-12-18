//! Pipeline tests (`hoppin test`) on edge cases of the expected CSV files
//! and of the captured rows: a test must fail, or say what is wrong, rather
//! than pass by accident.

use std::path::PathBuf;

use hoppin_engine::unit_test::run_file;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-ut-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A pipeline with one text column `v` and the given rows (`None`: NULL),
/// a test expecting `expected` (the CSV text) from its last step; returns
/// whether it passed and the failures.
fn check(name: &str, rows: &[Option<&str>], expected: &str) -> (bool, Vec<String>) {
    let d = dir(name);
    let rows_toml: Vec<String> = rows
        .iter()
        .map(|r| match r {
            Some(v) => format!("[\"{v}\"]"),
            None => "[\"\"]".into(),
        })
        .collect();
    std::fs::write(
        d.join("p.toml"),
        format!(
            r#"format = 1

[[steps]]
name = "grid"
type = "data-grid"
columns = ["v"]
rows = [{}]

[[steps]]
name = "keep"
type = "pass"
"#,
            rows_toml.join(", ")
        ),
    )
    .unwrap();
    std::fs::write(d.join("expected.csv"), expected).unwrap();
    std::fs::write(
        d.join("t.test.toml"),
        "format = 1\npipeline = \"p.toml\"\n\n[[expect]]\nstep = \"keep\"\nfile = \"expected.csv\"\n",
    )
    .unwrap();
    let r = run_file(&d.join("t.test.toml"), &[], &[]);
    let _ = std::fs::remove_dir_all(&d);
    (r.ok, r.failures)
}

#[test]
fn one_column_null_rows_are_rows() {
    // One NULL row: the empty line is that row.
    assert_eq!(check("null-row", &[None], "v\n\n"), (true, vec![]));
    // Zero rows and one NULL row differ, both ways.
    let (ok, f) = check("zero-vs-null", &[], "v\n\n");
    assert!(
        !ok && f.iter().any(|f| f.contains("0 rows, expected 1")),
        "{f:?}"
    );
    let (ok, f) = check("null-vs-zero", &[None], "v\n");
    assert!(
        !ok && f.iter().any(|f| f.contains("1 rows, expected 0")),
        "{f:?}"
    );
    // NULL between values.
    assert_eq!(
        check("null-between", &[Some("a"), None, Some("b")], "v\na\n\nb\n"),
        (true, vec![])
    );
}

#[test]
fn zero_rows_match_a_header_only_file() {
    assert_eq!(check("zero", &[], "v\n"), (true, vec![]));
}

#[test]
fn broken_expected_files_are_errors() {
    let (ok, f) = check("unclosed", &[Some("a")], "v\n\"a\n");
    assert!(!ok && f.iter().any(|f| f.contains("never closed")), "{f:?}");
    let (ok, f) = check("short", &[Some("a")], "v,w\na\n");
    assert!(
        !ok && f
            .iter()
            .any(|f| f.contains("row 1 has 1 values but the header has 2")),
        "{f:?}"
    );
    let (ok, f) = check("long", &[Some("a")], "v\na,b\n");
    assert!(
        !ok && f.iter().any(|f| f.contains("row 1 has 2 values")),
        "{f:?}"
    );
}

#[test]
fn null_is_not_empty_text() {
    let (ok, _) = check("null-vs-empty", &[None], "v\n\"\"\n");
    assert!(!ok);
}
