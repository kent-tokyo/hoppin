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

#[test]
fn every_database_step_and_the_sql_it_runs() {
    let d = tmpdir("steps");
    let root = d.to_string_lossy().replace('\\', "/");
    let sqlite = |name: &str| format!("url = \"sqlite://{root}/{name}.sqlite\"");
    let steps = [
        (
            "a",
            "db-input",
            format!("{}\nquery = \"ATTACH 'x' AS y\"", sqlite("in")),
        ),
        (
            "b",
            "db-lookup",
            format!(
                "{}\ntable = \"t\"\nkeys = {{ a = \"b\" }}\nvalues = {{ v = \"w\" }}",
                sqlite("lookup")
            ),
        ),
        (
            "c",
            "db-output",
            format!("{}\ntable = \"t\"", sqlite("out")),
        ),
        (
            "e",
            "db-query",
            format!(
                "{}\nquery-column = \"sql\"\nexecute = true",
                sqlite("query")
            ),
        ),
        (
            "f",
            "dimension",
            format!(
                "{}\ntable = \"d\"\nkey = \"k\"\nkeys = [\"id\"]\ntechnical-key = \"uuid\"\noutput = \"sk\"",
                sqlite("dim")
            ),
        ),
        (
            "g",
            "clickhouse-input",
            "url = \"clickhouse://h/d\"\ntable = \"t\"".to_string(),
        ),
        (
            "h",
            "firebird-output",
            "url = \"firebird://h/d\"\ntable = \"t\"".to_string(),
        ),
        (
            "i",
            "cassandra-input",
            "url = \"cassandra://h/k\"\nquery = \"select 1\"".to_string(),
        ),
        (
            "j",
            "dynamodb-input",
            "url = \"dynamodb+http://h\"\ntable = \"t\"".to_string(),
        ),
        (
            "k",
            "elasticsearch-output",
            "url = \"http://h\"\nindex = \"i\"".to_string(),
        ),
        (
            "l",
            "trino-input",
            "url = \"trino://u@h/c/s\"\ntable = \"t\"".to_string(),
        ),
        (
            "m",
            "db-input",
            "url = \"postgres://u:${NOT_SET_PASSWORD_1}@h/d\"\ntable = \"t\"".to_string(),
        ),
        (
            "n",
            "db-input",
            "url = \"${NOT_SET_URL_1}\"\ntable = \"t\"".to_string(),
        ),
        (
            "o",
            "db-input",
            "url = \"sqlite::memory:\"\nquery = \"select 1\"".to_string(),
        ),
        (
            "p",
            "file-exists",
            "column = \"path\"\nresult = \"r\"".to_string(),
        ),
    ];
    let text: String = steps
        .iter()
        .map(|(name, ty, body)| format!("[[steps]]\nname = \"{name}\"\ntype = \"{ty}\"\n{body}\n"))
        .collect();
    std::fs::write(d.join("p.hoppin.toml"), text).unwrap();
    let r = walk(&d.join("p.hoppin.toml"), &[], &[]);
    for name in ["in", "lookup", "out", "query", "dim"] {
        assert!(
            r.paths
                .iter()
                .any(|p| p.ends_with(format!("{name}.sqlite"))),
            "{name}: {:?}",
            r.paths
        );
    }
    let why = r.unresolved.join("\n");
    for part in [
        "ATTACH or VACUUM",
        "runs the SQL in column `sql`",
        "NOT_SET_URL_1",
        "looks for the paths in column `path`",
    ] {
        assert!(why.contains(part), "no {part:?} in {why}");
    }
    assert!(!why.contains("NOT_SET_PASSWORD_1"), "{why}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn every_file_action() {
    let d = tmpdir("actions");
    let root = d.to_string_lossy().replace('\\', "/");
    std::fs::write(d.join("s.sql"), "VACUUM INTO 'copy.db'").unwrap();
    std::fs::create_dir_all(d.join("tests")).unwrap();
    std::fs::write(
        d.join("tests/a.test.toml"),
        "pipeline = \"tested.hoppin.toml\"\n[[expect]]\nstep = \"s\"\nfile = \"expected.csv\"\n",
    )
    .unwrap();
    let db = format!("url = \"sqlite://{root}/w.sqlite\"");
    let actions = [
        ("script", "sql", format!("{db}\nfile = \"s.sql\"")),
        (
            "count",
            "row-count",
            format!("{db}\ntable = \"t\"\nis = \"greater\"\nto = 0"),
        ),
        (
            "up",
            "check-db",
            format!("urls = [\"sqlite://{root}/up.sqlite\"]"),
        ),
        (
            "table",
            "check-table",
            format!("{db}\ntable = \"t\"\nwhere = \"1 = 1\"\nmin-rows = 1"),
        ),
        (
            "disk",
            "check-system",
            format!("folder = \"{root}/disk\"\nmax-disk = 90"),
        ),
        (
            "get",
            "sftp-get",
            "host = \"h\"\nuser = \"u\"\nremote = \"/f\"\nlocal = \"got\"".to_string(),
        ),
        (
            "size",
            "file-metrics",
            "source = \"metrics\"\nmetric = \"count\"\nis = \"greater\"\nvalue = 0".to_string(),
        ),
        (
            "s3",
            "publish-s3",
            "file = \"publish.csv\"\nto = \"s3://b/k\"".to_string(),
        ),
        (
            "fresh",
            "file-fresh",
            "file = \"fresh.csv\"\nmax-age = \"1d\"".to_string(),
        ),
        ("mk", "create-folder", "folder = \"made\"".to_string()),
        (
            "cp",
            "copy-files",
            "files = \"from/*.csv\"\nto = \"copied\"".to_string(),
        ),
        (
            "cmp",
            "compare-files",
            "file = \"left\"\nother = \"right\"".to_string(),
        ),
        ("tests", "run-tests", "files = [\"tests\"]".to_string()),
    ];
    let mut text = String::from("name = \"wf\"\n");
    for (name, ty, body) in &actions {
        text.push_str(&format!(
            "[[actions]]\nname = \"{name}\"\ntype = \"{ty}\"\n{body}\n"
        ));
    }
    for pair in actions.windows(2) {
        text.push_str(&format!(
            "[[hops]]\nfrom = \"{}\"\nto = \"{}\"\n",
            pair[0].0, pair[1].0
        ));
    }
    std::fs::write(d.join("wf.hoppin.toml"), &text).unwrap();
    workflow::parse(&text).unwrap();
    let r = walk(&d.join("wf.hoppin.toml"), &[], &[]);
    for name in [
        "s.sql",
        "disk",
        "got",
        "metrics",
        "publish.csv",
        "fresh.csv",
        "made",
        "copied",
        "left",
        "right",
        "w.sqlite",
        "up.sqlite",
        "expected.csv",
        "tested.hoppin.toml",
    ] {
        assert!(
            r.paths.iter().any(|p| p.ends_with(name)),
            "{name}: {:?}",
            r.paths
        );
    }
    assert!(
        r.unresolved.iter().any(|u| u.contains("ATTACH or VACUUM")),
        "{:?}",
        r.unresolved
    );
    let _ = std::fs::remove_dir_all(&d);
}
