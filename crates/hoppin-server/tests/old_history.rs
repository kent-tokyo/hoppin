//! A run history written by an earlier release still opens, with its runs
//! and schedules (`docs/compatibility.md`).

use std::str::FromStr;

use hoppin_server::history::{self, Store};
use hoppin_server::schedule;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};

/// The tables as 0.6.1, the first release to keep them, made them.
const OLD: &str = "
CREATE TABLE runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, kind TEXT NOT NULL,
    started_at INTEGER NOT NULL, again_of INTEGER, steps INTEGER NOT NULL,
    version TEXT NOT NULL, pipeline TEXT NOT NULL, answer TEXT
);
CREATE TABLE schedules (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, enabled INTEGER NOT NULL,
    spec TEXT NOT NULL, pipeline TEXT NOT NULL, next_at INTEGER, last_run INTEGER,
    created_at INTEGER NOT NULL
);
CREATE TABLE connections (name TEXT PRIMARY KEY, url TEXT NOT NULL, updated_at INTEGER NOT NULL);
INSERT INTO runs (name, kind, started_at, steps, version, pipeline)
    VALUES ('old run', 'pipeline', 1797500000000, 2, 'abc', '{}');
INSERT INTO schedules (name, enabled, spec, pipeline, created_at)
    VALUES ('old schedule', 0, '{\"every\":\"day\",\"time\":\"03:00\"}', '{}', 1797500000000);
";

#[tokio::test(flavor = "multi_thread")]
async fn a_history_from_0_6_1_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = history::default_path(dir.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let opts = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(&path)
        .create_if_missing(true);
    let old = SqlitePool::connect_with(opts).await.unwrap();
    sqlx::raw_sql(OLD).execute(&old).await.unwrap();
    old.close().await;

    let store = Store::open(&path, 0).await.unwrap();
    let runs = store.list(10).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].name, "old run");
    assert_eq!(runs[0].started_by, None);
    history::install(store).unwrap();
    let schedules = schedule::list().await.unwrap();
    assert_eq!(schedules.len(), 1, "{schedules:?}");
    assert_eq!(schedules[0].name, "old schedule");
}
