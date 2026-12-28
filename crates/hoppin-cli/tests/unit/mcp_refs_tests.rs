use super::*;

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-refs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    hoppin_core::paths::canonicalize(&d).unwrap()
}

#[test]
fn databases_and_transfers_are_listed() {
    let d = tmpdir("kinds");
    let outside = d.join("elsewhere").to_string_lossy().replace('\\', "/");
    std::fs::write(
        d.join("wf.hoppin.toml"),
        format!(
            r#"name = "wf"
[[actions]]
name = "get"
type = "download"
url = "https://a.test/x"
file = "{outside}/got.csv"
[[actions]]
name = "look"
type = "folder-empty"
folder = "{outside}/look"
[[actions]]
name = "q"
type = "sql"
url = "sqlite://{outside}/db.sqlite"
sql = "ATTACH DATABASE 'other.db' AS o"
[[hops]]
from = "get"
to = "look"
[[hops]]
from = "look"
to = "q"
"#
        ),
    )
    .unwrap();
    let r = walk(&d.join("wf.hoppin.toml"), &[], &[]);
    for name in ["got.csv", "look", "db.sqlite"] {
        assert!(
            r.paths
                .iter()
                .any(|p| p.ends_with(format!("elsewhere/{name}"))),
            "{name}: {:?}",
            r.paths
        );
    }
    assert_eq!(r.unresolved.len(), 1, "{:?}", r.unresolved);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pipeline_workflow_and_test() {
    let d = tmpdir("walk");
    std::fs::write(
        d.join("p.hoppin.toml"),
        r#"name = "p"
[parameters]
YM = "202611"
[[steps]]
name = "in"
type = "csv-input"
file = "in/sales_${YM}.csv"
[[steps]]
name = "out"
type = "csv-output"
file = "${OUT_DIR:-out}/sales.csv"
[[hops]]
from = "in"
to = "out"
"#,
    )
    .unwrap();
    std::fs::write(
        d.join("wf.hoppin.toml"),
        r#"name = "wf"
[[actions]]
name = "load"
type = "pipeline"
file = "p.hoppin.toml"
params = { YM = "202612" }
[[actions]]
name = "clean"
type = "delete-files"
files = "tmp/*.csv"
[[actions]]
name = "sh"
type = "shell"
command = "echo hi"
[[hops]]
from = "load"
to = "clean"
[[hops]]
from = "clean"
to = "sh"
"#,
    )
    .unwrap();
    std::fs::write(
        d.join("p.test.toml"),
        r#"pipeline = "p.hoppin.toml"
[[expect]]
step = "in"
file = "expected/in.csv"
"#,
    )
    .unwrap();

    let r = walk(&d.join("p.hoppin.toml"), &[], &[]);
    assert_eq!(
        r.paths,
        [d.join("in/sales_202611.csv"), d.join("out/sales.csv")]
    );
    assert!(r.unresolved.is_empty() && r.shell.is_empty());

    let r = walk(&d.join("wf.hoppin.toml"), &[], &[]);
    assert!(
        r.paths.contains(&d.join("in/sales_202612.csv")),
        "{:?}",
        r.paths
    );
    assert!(r.paths.contains(&d.join("tmp/*.csv")));
    assert_eq!(r.shell.len(), 1);

    // An absolute folder on every platform (`/elsewhere` is relative to
    // the drive on Windows).
    let elsewhere = std::env::temp_dir().join("elsewhere");
    let r = walk(
        &d.join("p.test.toml"),
        &[(
            "OUT_DIR".into(),
            elsewhere.to_string_lossy().replace('\\', "/"),
        )],
        &[],
    );
    assert!(r.paths.contains(&d.join("expected/in.csv")));
    assert!(
        r.paths.contains(&elsewhere.join("sales.csv")),
        "{:?}",
        r.paths
    );

    // A value only known at run time.
    std::fs::write(
        d.join("q.hoppin.toml"),
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"${HOPPIN_REFS_TEST_FILE}\"\n",
    )
    .unwrap();
    let r = walk(&d.join("q.hoppin.toml"), &[], &[]);
    assert_eq!(r.unresolved.len(), 1, "{:?}", r.unresolved);
    let r = walk(
        &d.join("q.hoppin.toml"),
        &[],
        &[("HOPPIN_REFS_TEST_FILE".into(), "a.csv".into())],
    );
    assert_eq!(r.paths, [d.join("a.csv")]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn finds_steps_that_start_a_program() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("udf.hoppin.toml");
    let walk_with = |settings: &str| {
        let text = format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = []\n\n\
             [[steps]]\nname = \"call\"\ntype = \"external-udf\"\ncolumns = [\"a\"]\n\
             outputs = {{ b = \"string\" }}\n{settings}\n\n\
             [[steps]]\nname = \"end\"\ntype = \"pass\"\n"
        );
        std::fs::write(&file, text).unwrap();
        walk(&file, &[], &[])
    };
    // The transport can come from a parameter, so only "rest" is let through.
    let r =
        walk_with("transport = \"process\"\nprogram = \"${PROGRAM}\"\narguments = [\"{input}\"]");
    assert_eq!(r.shell.len(), 1);
    assert!(r.shell[0].contains("step `call`"), "{:?}", r.shell);
    let r = walk_with("transport = \"rest\"\nurl = \"https://example.com/\"");
    assert!(r.shell.is_empty() && r.unresolved.is_empty());
    let r = walk_with(&format!(
        r#"transport = "wasm"
module = "logic.wasm"
module-sha256 = "{}""#,
        "0".repeat(64)
    ));
    assert!(r.shell.is_empty() && r.unresolved.is_empty());
    assert_eq!(r.paths, [dir.path().join("logic.wasm")]);
    let r = walk_with(&format!(
        r#"transport = "native"
module = "plugin.dylib"
module-sha256 = "{}"
plugin-id = "hoppin.echo"
plugin-version = "1.0.0""#,
        "0".repeat(64)
    ));
    assert_eq!(r.shell.len(), 1);
    assert!(r.unresolved.is_empty());
    assert_eq!(r.paths, [dir.path().join("plugin.dylib")]);
}
