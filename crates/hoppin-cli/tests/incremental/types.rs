//! Single-precision floats as the incremental column, and binary and bit
//! columns copied between tables.

use super::*;

fn urls() -> Vec<(&'static str, String)> {
    [
        ("postgres", "HOPPIN_TEST_POSTGRES_URL"),
        ("mysql", "HOPPIN_TEST_MYSQL_URL"),
        ("mariadb", "HOPPIN_TEST_MARIADB_URL"),
    ]
    .into_iter()
    .filter_map(|(name, var)| Some((name, std::env::var(var).ok().filter(|u| !u.is_empty())?)))
    .collect()
}

fn sql(url: &str, statements: &[&str]) -> Vec<Vec<Option<String>>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            let (last, first) = statements.split_last().unwrap();
            for s in first {
                db.execute(s).await.unwrap();
            }
            db.query_text(last).await.unwrap()
        })
}

fn run(dir: &std::path::Path, name: &str, toml: &str) -> String {
    let file = dir.join(format!("{name}.toml"));
    std::fs::write(&file, toml).unwrap();
    let (ok, stdout, stderr) = common::hoppin_ok(&["run", file.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    stdout + &stderr
}

#[test]
fn a_float_column_does_not_reread_its_last_row() {
    for (name, url) in urls() {
        let dir = tempfile::tempdir().unwrap();
        let real = if name == "postgres" { "real" } else { "float" };
        sql(
            &url,
            &[
                "DROP TABLE IF EXISTS hoppin_float_inc",
                &format!("CREATE TABLE hoppin_float_inc (id INT PRIMARY KEY, r {real})"),
                "INSERT INTO hoppin_float_inc VALUES (1, 0.1), (2, 0.3)",
                "SELECT 1",
            ],
        );
        let pipeline = format!(
            "name = \"float\"\n[[steps]]\nname = \"i\"\ntype = \"db-input\"\nurl = \"{url}\"\n\
             table = \"hoppin_float_inc\"\nincremental = \"r\"\n\
             [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
        );
        for (round, rows) in [(1, 2), (2, 0)] {
            let log = run(dir.path(), "float", &pipeline);
            assert!(
                log.contains(&format!("{rows} rows read")),
                "{name} {round}: {log}"
            );
        }
    }
}

#[test]
fn binary_and_bit_columns_copy_as_their_bytes() {
    for (name, url) in urls() {
        let dir = tempfile::tempdir().unwrap();
        let (binary, bit) = if name == "postgres" {
            ("bytea", "boolean")
        } else {
            ("varbinary(8)", "bit(8)")
        };
        let (bytes, flag) = if name == "postgres" {
            ("'\\x41ff'", "true")
        } else {
            ("x'41ff'", "b'101'")
        };
        sql(
            &url,
            &[
                "DROP TABLE IF EXISTS hoppin_bin_src",
                "DROP TABLE IF EXISTS hoppin_bin_dst",
                &format!("CREATE TABLE hoppin_bin_src (b {binary}, f {bit})"),
                &format!("CREATE TABLE hoppin_bin_dst (b {binary}, f {bit})"),
                &format!("INSERT INTO hoppin_bin_src VALUES ({bytes}, {flag})"),
                "SELECT 1",
            ],
        );
        run(
            dir.path(),
            "copy",
            &format!(
                "name = \"copy\"\n[[steps]]\nname = \"i\"\ntype = \"db-input\"\nurl = \"{url}\"\n\
                 table = \"hoppin_bin_src\"\n[[steps]]\nname = \"o\"\ntype = \"db-output\"\n\
                 url = \"{url}\"\ntable = \"hoppin_bin_dst\"\n"
            ),
        );
        let read = if name == "postgres" {
            "SELECT encode(b, 'hex'), f::int::text FROM hoppin_bin_dst"
        } else {
            "SELECT LOWER(HEX(b)), CAST(f + 0 AS CHAR) FROM hoppin_bin_dst"
        };
        let want = if name == "postgres" { "1" } else { "5" };
        assert_eq!(
            sql(&url, &[read])[0],
            vec![Some("41ff".into()), Some(want.into())],
            "{name}"
        );
    }
}

#[test]
fn a_numeric_without_a_declared_scale_goes_to_parquet() {
    for (name, url) in urls().into_iter().filter(|(n, _)| *n == "postgres") {
        let dir = tempfile::tempdir().unwrap();
        sql(
            &url,
            &[
                "DROP TABLE IF EXISTS hoppin_numeric",
                "CREATE TABLE hoppin_numeric (n numeric)",
                "INSERT INTO hoppin_numeric VALUES (1.50), (NULL), (-2)",
                "SELECT 1",
            ],
        );
        let out = run(
            dir.path(),
            "numeric",
            &format!(
                "name = \"n\"\n[[steps]]\nname = \"i\"\ntype = \"db-input\"\nurl = \"{url}\"\n\
                 table = \"hoppin_numeric\"\n[[steps]]\nname = \"o\"\ntype = \"parquet-output\"\n\
                 file = \"out.parquet\"\n"
            ),
        );
        assert!(out.contains("3 written"), "{name}: {out}");
    }
}
