//! Several `--resume` of one saved run at the same time: every row arrives
//! once, with every column as the input has it.
//!
//! SQLite runs everywhere; PostgreSQL and MySQL need `HOPPIN_TEST_POSTGRES_URL`
//! and `HOPPIN_TEST_MYSQL_URL`.

use std::process::{Command, Stdio};

mod common;
use common::hoppin;
#[allow(dead_code)]
#[path = "common/rows.rs"]
mod rows;
use rows::{assert_loaded, create, input, sql};

const ROWS: usize = 20_000;
const AT_ONCE: usize = 4;

fn resume_at_once(url: &str, table: &str) {
    let dir = tempfile::tempdir().unwrap();
    let data = input(ROWS);
    std::fs::write(dir.path().join("in.csv"), &data).unwrap();
    create(url, table);
    // The recoverable run saves its rows and fails to write them: the table
    // is not there.
    let pipeline = dir.path().join("load.toml");
    std::fs::write(
        &pipeline,
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"{table}\"\n"
        ),
    )
    .unwrap();
    let saved = dir.path().join("saved");
    let saved = saved.to_str().unwrap();
    sql(url, &format!("ALTER TABLE {table} RENAME TO {table}_away"));
    let (code, out, err) = hoppin(&["run", "--recoverable", saved, pipeline.to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}{err}");
    sql(url, &format!("ALTER TABLE {table}_away RENAME TO {table}"));

    let connection = format!("out={url}");
    let resume = ["run", "--resume", saved, "--connection", &connection];
    let children: Vec<_> = (0..AT_ONCE)
        .map(|_| {
            Command::new(env!("CARGO_BIN_EXE_hoppin"))
                .args(resume)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let outputs: Vec<_> = children
        .into_iter()
        .map(|c| c.wait_with_output().unwrap())
        .collect();
    let report: String = outputs
        .iter()
        .map(|o| {
            format!(
                "{:?}: {}{}\n",
                o.status.code(),
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })
        .collect();
    println!("{report}");
    assert!(outputs.iter().any(|o| o.status.success()), "{report}");

    // Whoever lost may run again, and finds the rows there.
    let (code, out, err) = hoppin(&resume);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_loaded(url, table, &data);
    sql(url, &format!("DROP TABLE {table}"));
}

#[test]
fn resumes_at_once_load_sqlite_once() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("out.db").display());
    resume_at_once(&url, "together");
}

#[test]
fn resumes_at_once_load_a_server_once() {
    for name in ["POSTGRES", "MYSQL"] {
        let Ok(url) = std::env::var(format!("HOPPIN_TEST_{name}_URL")) else {
            continue;
        };
        if !url.is_empty() {
            resume_at_once(&url, &format!("together_{}", std::process::id()));
        }
    }
}
