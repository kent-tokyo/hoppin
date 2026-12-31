//! The projects under `examples/` give the results their READMEs describe.
//!
//! The load of `excel-to-mysql` needs `HOPPIN_TEST_MYSQL_URL` or
//! `HOPPIN_TEST_MARIADB_URL` (the Databases workflow sets them).

use std::path::{Path, PathBuf};
use std::process::Command;

/// A copy of `examples/<name>`, so that runs leave nothing in the repository.
fn copy(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let to = std::env::temp_dir().join(format!("hoppin-example-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
    to
}

fn run(dir: &Path, args: &[&str], url: Option<&str>) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hoppin"));
    command.args(args).current_dir(dir);
    if let Some(url) = url {
        command.env("HOPPIN_DB_URL", url);
    }
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{args:?}: {text}");
    text
}

fn same(dir: &Path, example: &str, file: &str) {
    let expected = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(example)
        .join("expected")
        .join(file);
    let read = |path: &Path| std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    assert_eq!(read(&dir.join("out").join(file)), read(&expected), "{file}");
}

#[test]
fn data_quality() {
    let dir = copy("data-quality");
    run(&dir, &["run", "check_customers.toml"], None);
    for file in ["valid.csv", "rejected.csv", "duplicates.csv"] {
        same(&dir, "data-quality", file);
    }
}

#[test]
fn hop_migration() {
    let dir = copy("hop-migration");
    let report = run(&dir, &["hop", "analyze", "sales.hpl"], None);
    assert!(report.contains("Ready with warnings"), "{report}");
    run(&dir, &["hop", "import", "sales.hpl"], None);
    run(&dir, &["run", "sales.hoppin.toml"], None);
    same(&dir, "hop-migration", "sales_202612.csv");
}

#[test]
fn pentaho_migration() {
    let dir = copy("pentaho-migration");
    run(&dir, &["kettle", "analyze", "sales_report.ktr"], None);
    run(&dir, &["kettle", "import", "sales_report.ktr"], None);
    run(&dir, &["run", "sales_report.hoppin.toml"], None);
    same(&dir, "pentaho-migration", "sales_report.csv");
}

#[test]
fn japanese_cp932() {
    let dir = copy("japanese-cp932");
    let report = run(&dir, &["inspect", "sales_cp932.csv"], None);
    assert!(report.contains("cp932"), "{report}");
    run(&dir, &["run", "monthly_by_store.toml"], None);
    for file in ["details.csv", "totals.csv", "rejected.csv"] {
        same(&dir, "japanese-cp932", file);
    }
}

#[test]
fn excel_to_mysql() {
    let urls: Vec<String> = ["HOPPIN_TEST_MYSQL_URL", "HOPPIN_TEST_MARIADB_URL"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .collect();
    for url in urls {
        let dir = copy("excel-to-mysql");
        // A table of its own: other tests share the database.
        let table = "hoppin_example_sales";
        let definition = dir.join("sales_to_mysql.toml");
        let text = std::fs::read_to_string(&definition).unwrap();
        let text = text.replace("table = \"sales\"", &format!("table = \"{table}\""));
        std::fs::write(&definition, text).unwrap();
        let create = std::fs::read_to_string(dir.join("create_table.sql")).unwrap();
        let create = create.replace("TABLE sales", &format!("TABLE {table}"));
        sql(&url, &format!("DROP TABLE IF EXISTS {table}"));
        sql(&url, create.trim().trim_end_matches(';'));

        for _ in 0..2 {
            run(&dir, &["run", "sales_to_mysql.toml"], Some(&url));
            same(&dir, "excel-to-mysql", "rejected.csv");
            let query = format!("SELECT COUNT(*) AS n, SUM(amount) AS total FROM {table}");
            let rows = run(
                &dir,
                &["db", "export", "--url", &url, "--query", &query],
                None,
            );
            assert!(rows.contains("5,67280"), "{rows}");
        }
        sql(&url, &format!("DROP TABLE {table}"));
    }
}

fn sql(url: &str, statement: &str) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            db.execute(statement).await.unwrap();
        });
}
