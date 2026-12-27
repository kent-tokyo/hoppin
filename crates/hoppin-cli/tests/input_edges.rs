//! Input that used to change without a word, or stop a run for no reason.

mod common;

fn run(dir: &std::path::Path, toml: &str) -> (bool, String) {
    let file = dir.join("p.toml");
    std::fs::write(&file, toml).unwrap();
    let (ok, stdout, stderr) = common::hoppin_ok(&["run", file.to_str().unwrap()]);
    (ok, stdout + &stderr)
}

fn csv_copy(input: &str) -> (bool, String, String) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), input).unwrap();
    let (ok, out) = run(
        dir.path(),
        "name = \"c\"\n[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"o\"\ntype = \"json-output\"\nfile = \"out.json\"\n",
    );
    let written = std::fs::read_to_string(dir.path().join("out.json")).unwrap_or_default();
    (ok, out, written)
}

#[test]
fn a_quote_that_is_never_closed_stops_the_run() {
    let (ok, out, _) = csv_copy("a,b\n1,x\n2,\"y\n3,z\n");
    assert!(!ok && out.contains("line 3: a quoted value"), "{out}");
    let (ok, out, written) = csv_copy("a,b\n1,\"y\n\"");
    assert!(ok, "{out}");
    assert_eq!(written, "{\"a\":\"1\",\"b\":\"y\\n\"}\n");
}

#[test]
fn excels_sep_line_sets_the_separator() {
    let (ok, out, written) = csv_copy("sep=;\na;b\n1;2\n");
    assert!(ok, "{out}");
    assert_eq!(written, "{\"a\":\"1\",\"b\":\"2\"}\n");
}

#[test]
fn numbers_written_with_a_point_are_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "a,b,n\n.5,1.0,2.0\n").unwrap();
    let (ok, out) = run(
        dir.path(),
        "name = \"n\"\n[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"c\"\ntype = \"cast\"\ncolumns = { a = \"decimal(5,2)\", b = \"integer\" }\n\
         [[steps]]\nname = \"l\"\ntype = \"calc\"\ncolumns = { l = 'left(\"abc\", n)' }\n\
         [[steps]]\nname = \"o\"\ntype = \"json-output\"\nfile = \"out.json\"\n",
    );
    assert!(ok, "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.json")).unwrap(),
        "{\"a\":0.5,\"b\":1,\"n\":\"2.0\",\"l\":\"ab\"}\n"
    );
}

#[test]
fn a_key_first_seen_late_is_named_in_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let rows = "{\"a\":1}\n".repeat(1000) + "{\"a\":2,\"late\":9}\n";
    std::fs::write(dir.path().join("in.json"), rows).unwrap();
    let (ok, out) = run(
        dir.path(),
        "name = \"j\"\n[[steps]]\nname = \"i\"\ntype = \"json-input\"\nfile = \"in.json\"\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    );
    assert!(ok && out.contains("`late` (first in row 1001)"), "{out}");
}

#[test]
fn regex_groups_and_xml_characters() {
    let dir = tempfile::tempdir().unwrap();
    let grid = "[[steps]]\nname = \"g\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\n";
    let (ok, out) = run(
        dir.path(),
        &format!(
            "name = \"r\"\n{grid}rows = [[\"abc\"]]\n\
             [[steps]]\nname = \"c\"\ntype = \"calc\"\ncolumns = {{ s = \"regex_replace(a, '(b)', '$1x')\" }}\n\
             [[steps]]\nname = \"o\"\ntype = \"json-output\"\nfile = \"out.json\"\n"
        ),
    );
    assert!(ok, "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.json")).unwrap(),
        "{\"a\":\"abc\",\"s\":\"abxc\"}\n"
    );
    let (ok, out) = run(
        dir.path(),
        &format!(
            "name = \"x\"\n{grid}rows = [[\"\\u0001\"]]\n\
             [[steps]]\nname = \"o\"\ntype = \"xml-output\"\nfile = \"out.xml\"\n\
             template = '<r><o hoppin:each=\"row\">{{a}}</o></r>'\n"
        ),
    );
    assert!(!ok && out.contains("U+0001"), "{out}");
}

/// Copies `source` into `target` with the same definition as `source`, on the
/// database of the environment variable `var`; `None` without one.
fn db_copy(var: &str, setup: &[&str], source: &str, target: &str) -> Option<(bool, String)> {
    let Ok(url) = std::env::var(var) else {
        eprintln!("{var} is not set; skipped");
        return None;
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            for statement in setup {
                db.query_text(statement).await.unwrap();
            }
        });
    let dir = tempfile::tempdir().unwrap();
    Some(run(
        dir.path(),
        &format!(
            "name = \"c\"\n[[steps]]\nname = \"i\"\ntype = \"db-input\"\nurl = \"{url}\"\ntable = \"{source}\"\n\
             [[steps]]\nname = \"o\"\ntype = \"db-output\"\nurl = \"{url}\"\ntable = \"{target}\"\ntruncate = true\n"
        ),
    ))
}

#[test]
fn postgres_copies_what_only_postgres_can_hold() {
    let copied = db_copy(
        "HOPPIN_TEST_POSTGRES_URL",
        &[
            "DROP TABLE IF EXISTS edge_from",
            "DROP TABLE IF EXISTS edge_to",
            "CREATE TABLE edge_from (ts timestamp, d date, n numeric, r int4range)",
            "INSERT INTO edge_from VALUES ('infinity', '0044-03-15 BC', 'NaN', '[1,5)')",
            "CREATE TABLE edge_to (LIKE edge_from)",
        ],
        "edge_from",
        "edge_to",
    );
    if let Some((ok, out)) = copied {
        assert!(ok, "{out}");
    }
}

#[test]
fn mysql_copies_geometry() {
    let copied = db_copy(
        "HOPPIN_TEST_MYSQL_URL",
        &[
            "DROP TABLE IF EXISTS edge_from",
            "DROP TABLE IF EXISTS edge_to",
            "CREATE TABLE edge_from (g geometry, p point)",
            "INSERT INTO edge_from VALUES (ST_GeomFromText('POINT(1 2)'), NULL)",
            "CREATE TABLE edge_to LIKE edge_from",
        ],
        "edge_from",
        "edge_to",
    );
    if let Some((ok, out)) = copied {
        assert!(ok, "{out}");
    }
}
