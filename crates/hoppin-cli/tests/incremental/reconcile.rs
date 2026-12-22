//! Reconciliation of rows older than the watermark.

#[cfg(feature = "fault-injection")]
use std::process::Command;

use crate::common::hoppin;
use crate::support::{cleanup_atomic_job, sql};

#[test]
fn sqlite_reconciliation_repairs_old_rows_without_advancing_watermark() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_insert AFTER INSERT ON target BEGIN INSERT INTO changes VALUES ('insert'); END",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','newest'),(3,'2026-12-21 10:00:00','deleted')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let run = || {
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "reconcile",
            "--batch-size",
            "1",
            def,
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "DELETE FROM changes",
            "UPDATE source SET payload = 'fixed' WHERE id = 1",
            "INSERT INTO source VALUES (4,'2026-12-21 07:30:00',NULL)",
            "DELETE FROM source WHERE id = 3",
        ],
    );
    let report1 = dir.join("missing1.csv");
    let report2 = dir.join("missing2.csv");
    let args = [
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        report1.to_str().unwrap(),
        "--json",
        def,
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let result: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["missing"], 1);
    assert_eq!(
        std::fs::read_to_string(&report1)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    assert_eq!(
        export("SELECT id,payload FROM target ORDER BY id"),
        "id,payload\n1,fixed\n2,newest\n3,deleted\n4,\n"
    );
    assert_eq!(
        export("SELECT operation,COUNT(*) AS n FROM changes GROUP BY operation ORDER BY operation"),
        "operation,n\ninsert,1\nupdate,1\n"
    );
    sql(&url, &["DELETE FROM changes"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(format!("{out}{err}").contains("already exists"));
    assert_eq!(export("SELECT COUNT(*) AS n FROM changes"), "n\n0\n");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        report2.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export("SELECT COUNT(*) AS n FROM changes"), "n\n0\n");
    sql(
        &url,
        &["INSERT INTO source VALUES (5,'2026-12-21 09:00:00','outside')"],
    );
    run();
    assert_eq!(
        export("SELECT COUNT(*) AS n FROM target WHERE id = 5"),
        "n\n0\n"
    );
    sql(&url, &["DELETE FROM source"]);
    let empty_report = dir.join("missing-empty.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        empty_report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
        4
    );
    assert_eq!(export("SELECT COUNT(*) AS n FROM target"), "n\n4\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_reconciliation_range_does_not_report_keys_moved_outside_range() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-range-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 08:30:00','moved'),(3,'2026-12-21 08:45:00','deleted'),(4,'2026-12-21 12:00:00','latest')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "range", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='fixed' WHERE id=1",
            "UPDATE source SET stamp='2026-12-21 12:30:00' WHERE id=2",
            "DELETE FROM source WHERE id=3",
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "range",
        "--reconcile",
        "--reconcile-from",
        "2026-12-21 08:00:00",
        "--reconcile-until",
        "2026-12-21 09:00:00",
        "--missing-keys",
        report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let result: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["missing"], 1);
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,stamp,payload FROM target WHERE id IN (1,2) ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,stamp,payload\n1,2026-12-21 08:00:00,fixed\n2,2026-12-21 08:30:00,moved\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_repairs_old_rows(url: &str, label: &str, time_type: &str, engine: &str) {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rec_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rec_dst_{label}_{}", std::process::id());
    let target_payload = if label == "pg" {
        "VARCHAR(128)"
    } else {
        "TEXT"
    };
    let job = format!("reconcile-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {target_payload}){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest'),(3,'2026-12-21 10:00:00','deleted')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[
            &format!("UPDATE {source} SET payload='fixed' WHERE id=1"),
            &format!("INSERT INTO {source} VALUES (4,'2026-12-21 07:30:00',NULL)"),
            &format!("DELETE FROM {source} WHERE id=3"),
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
        1
    );
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT id,payload FROM {target} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,payload\n1,fixed\n2,latest\n3,deleted\n4,\n"
    );
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_repairs_old_rows() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_repairs_old_rows(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_repairs_old_rows() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_repairs_old_rows(&url, "mysql", "DATETIME", " ENGINE=InnoDB");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_survives_kill_before_and_after_commit() {
    for (label, variable) in [
        ("before", "HOPPIN_TEST_INCREMENTAL_PREPARED"),
        ("after", "HOPPIN_TEST_INCREMENTAL_COMMITTED"),
    ] {
        let dir =
            std::env::temp_dir().join(format!("hoppin-rec-kill-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        sql(
            &url,
            &[
                "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
                "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
                "CREATE TABLE changes (operation TEXT NOT NULL)",
                "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
                "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')",
            ],
        );
        let def = dir.join("pipeline.toml");
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
            ),
        )
        .unwrap();
        let def = def.to_str().unwrap();
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", "kill-reconcile", def]);
        assert_eq!(code, Some(0), "{out}{err}");
        sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
        let report = dir.join("missing.csv");
        let barrier = dir.join("barrier");
        let args = [
            "run",
            "--atomic-incremental",
            "kill-reconcile",
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            def,
        ];
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(variable, &barrier)
            .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !barrier.exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "child stopped before {label} barrier"
            );
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("no {label} barrier");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(
            !report.exists(),
            "report must not be published before process completes"
        );
        let query = || {
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                &url,
                "--query",
                "SELECT payload FROM target WHERE id=1",
            ]);
            assert_eq!(code, Some(0), "{out}{err}");
            out.replace("\r\n", "\n")
        };
        assert_eq!(
            query(),
            if label == "before" {
                "payload\nold\n"
            } else {
                "payload\nfixed\n"
            }
        );
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(query(), "payload\nfixed\n");
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n"
        );
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM changes",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n1\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn sqlite_reconciliation_rolls_back_output_error_and_does_not_publish_report() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL CHECK(payload <> 'bad'))",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','good')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "fail-reconcile", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='bad' WHERE id=1",
            "UPDATE source SET payload='changed' WHERE id=2",
        ],
    );
    let report = dir.join("missing.csv");
    let args = [
        "run",
        "--atomic-incremental",
        "fail-reconcile",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,payload FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id,payload\n1,old\n2,good\n");
    sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(report.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_rejects_stale_snapshot_after_incremental_commit() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','old')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let run = || {
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", "stale-reconcile", def]);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["UPDATE source SET payload='intermediate' WHERE id=1"],
    );
    let report = dir.join("missing.csv");
    let barrier = dir.join("barrier");
    let release = dir.join("release");
    let args = [
        "run",
        "--atomic-incremental",
        "stale-reconcile",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
        .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "reconcile stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no reconcile barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    sql(
        &url,
        &["UPDATE source SET stamp='2026-12-21 13:00:00',payload='new' WHERE id=1"],
    );
    run();
    std::fs::write(release, b"go").unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT payload FROM target WHERE id=1",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nnew\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn server_reconciliation_kill(url: &str, label: &str, time_type: &str, engine: &str) {
    for (stage, variable) in [
        ("before", "HOPPIN_TEST_INCREMENTAL_PREPARED"),
        ("after", "HOPPIN_TEST_INCREMENTAL_COMMITTED"),
    ] {
        let dir =
            std::env::temp_dir().join(format!("hoppin-rec-{label}-{stage}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = format!("hoppin_rec_src_{label}_{stage}_{}", std::process::id());
        let target = format!("hoppin_rec_dst_{label}_{stage}_{}", std::process::id());
        let job = format!("reconcile-{label}-{stage}-{}", std::process::id());
        sql(
            url,
            &[
                &format!(
                    "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
                ),
                &format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
                ),
                &format!(
                    "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')"
                ),
            ],
        );
        let def = dir.join("pipeline.toml");
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
            ),
        )
        .unwrap();
        let def = def.to_str().unwrap();
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
        assert_eq!(code, Some(0), "{out}{err}");
        sql(
            url,
            &[&format!("UPDATE {source} SET payload='fixed' WHERE id=1")],
        );
        let report = dir.join("missing.csv");
        let barrier = dir.join("barrier");
        let args = [
            "run",
            "--atomic-incremental",
            &job,
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            def,
        ];
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(variable, &barrier)
            .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !barrier.exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "child stopped before {stage} barrier"
            );
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("no {stage} barrier");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!report.exists());
        let query = || {
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                url,
                "--query",
                &format!("SELECT payload FROM {target} WHERE id=1"),
            ]);
            assert_eq!(code, Some(0), "{out}{err}");
            out.replace("\r\n", "\n")
        };
        assert_eq!(
            query(),
            if stage == "before" {
                "payload\nold\n"
            } else {
                "payload\nfixed\n"
            }
        );
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(query(), "payload\nfixed\n");
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n"
        );
        cleanup_atomic_job(url, &job);
        sql(
            url,
            &[
                &format!("DROP TABLE {target}"),
                &format!("DROP TABLE {source}"),
            ],
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_reconciliation_survives_kill_before_and_after_commit() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_kill(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_reconciliation_survives_kill_before_and_after_commit() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_kill(&url, "mysql", "DATETIME", " ENGINE=InnoDB");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_reconciliation_preserves_composite_text_keys_and_transforms() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-composite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (part TEXT NOT NULL COLLATE BINARY, id INTEGER NOT NULL, stamp TEXT NOT NULL, payload TEXT, PRIMARY KEY(part,id))",
            "CREATE TABLE target (part TEXT NOT NULL COLLATE BINARY, id INTEGER NOT NULL, stamp TEXT NOT NULL, payload TEXT, PRIMARY KEY(part,id))",
            "INSERT INTO source VALUES ('A',1,'2026-12-21 08:00:00','old'),('a',1,'2026-12-21 08:00:00','old'),('A ',1,'2026-12-21 12:00:00','old')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'mapping'
type = 'map'
column = 'payload'
values = {{ fixed = 'mapped' }}
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['part', 'id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "composite", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='fixed' WHERE part='A'",
            "DELETE FROM source WHERE part='a'",
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "composite",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "part,id\na,1\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT part,id,payload FROM target ORDER BY part,id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "part,id,payload\nA,1,mapped\nA ,1,old\na,1,old\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reconciliation_repairs_across_supported_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite_in = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_out = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut inputs = vec![("sqlite", sqlite_in.as_str(), "TEXT", "")];
    let mut outputs = vec![("sqlite", sqlite_out.as_str(), "TEXT", "")];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("pg", url, "TIMESTAMP", ""));
        outputs.push(("pg", url, "TIMESTAMP", ""));
    }
    if let Some(url) = mysql.as_deref() {
        inputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
        outputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
    }
    for (in_name, in_url, in_type, in_engine) in &inputs {
        for (out_name, out_url, out_type, out_engine) in &outputs {
            let tag = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_rmx_src_{tag}");
            let target = format!("hoppin_rmx_dst_{tag}");
            let job = format!("reconcile-matrix-{tag}");
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {in_type} NOT NULL, payload TEXT){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest'),(3,'2026-12-21 10:00:00','deleted')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {out_type} NOT NULL, payload TEXT){out_engine}"
                )],
            );
            let def = dir.join(format!("{tag}.toml"));
            std::fs::write(
                &def,
                format!(
                    r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{in_url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{out_url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
                ),
            )
            .unwrap();
            let def = def.to_str().unwrap();
            let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            sql(
                in_url,
                &[
                    &format!("UPDATE {source} SET payload='fixed' WHERE id=1"),
                    &format!("INSERT INTO {source} VALUES (4,'2026-12-21 07:30:00',NULL)"),
                    &format!("DELETE FROM {source} WHERE id=3"),
                ],
            );
            let report = dir.join(format!("{tag}.csv"));
            let (code, out, err) = hoppin(&[
                "run",
                "--atomic-incremental",
                &job,
                "--reconcile",
                "--missing-keys",
                report.to_str().unwrap(),
                "--json",
                def,
            ]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
                1,
                "{tag}"
            );
            assert_eq!(
                std::fs::read_to_string(report)
                    .unwrap()
                    .replace("\r\n", "\n"),
                "id\n3\n",
                "{tag}"
            );
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id,payload FROM {target} ORDER BY id"),
            ]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id,payload\n1,fixed\n2,latest\n3,deleted\n4,\n",
                "{tag}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_reconciliation_handles_ten_thousand_rows_and_repeat_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_insert AFTER INSERT ON target BEGIN INSERT INTO changes VALUES ('insert'); END",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10003) INSERT INTO source SELECT x, CASE WHEN x=10003 THEN '2026-12-21 12:00:00' ELSE '2026-12-21 08:00:00' END, 'old' FROM n",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "large-reconcile",
        "--batch-size",
        "127",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "DELETE FROM changes",
            "UPDATE source SET payload='fixed' WHERE id BETWEEN 1 AND 10",
            "INSERT INTO source VALUES (10004,'2026-12-21 07:00:00',NULL)",
            "DELETE FROM source WHERE id=50",
        ],
    );
    for attempt in 0..2 {
        let report = dir.join(format!("missing-{attempt}.csv"));
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "large-reconcile",
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            "--json",
            def,
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
            1
        );
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n50\n"
        );
    }
    let query = "SELECT (SELECT COUNT(*) FROM target) AS total, (SELECT COUNT(*) FROM target WHERE payload='fixed') AS fixed, (SELECT COUNT(*) FROM target WHERE id=10004 AND payload IS NULL) AS inserted, (SELECT COUNT(*) FROM changes WHERE operation='update') AS updates, (SELECT COUNT(*) FROM changes WHERE operation='insert') AS inserts";
    let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "total,fixed,inserted,updates,inserts\n10004,10,1,10,1\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS mismatch FROM source s LEFT JOIN target t ON s.id=t.id WHERE t.id IS NULL OR s.stamp IS NOT t.stamp OR s.payload IS NOT t.payload",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "mismatch\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_decimal_precision_loss(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir =
        std::env::temp_dir().join(format!("hoppin-rec-decimal-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rec_dec_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rec_dec_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-decimal-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(12,3) NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(12,2) NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.230),(2,'2026-12-21 12:00:00',2.000)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (3,'2026-12-21 12:15:00',1.234)"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(
        code,
        Some(1),
        "lossy incremental decimal must fail: {out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target} WHERE id=3"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount=1.230 WHERE id=3")],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount=1.234 WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy decimal must fail before commit: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.23\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_decimal_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_decimal_precision_loss(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_decimal_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_decimal_precision_loss(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn postgres_to_sqlite_reconciliation_rejects_binary_precision_loss() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-rec-binary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite = format!("sqlite://{}?mode=rwc", dir.join("target.sqlite").display());
    let source = format!("hoppin_rec_bin_src_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp TIMESTAMP NOT NULL, amount DECIMAL(20,4) NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.2500),(2,'2026-12-21 12:00:00',2.0000)"
            ),
        ],
    );
    sql(
        &sqlite,
        &[
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, amount NUMERIC(20,4) NOT NULL)",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{sqlite}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "binary-loss", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[&format!(
            "UPDATE {source} SET amount=12345678901234.5678 WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "binary-loss",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "SQLite binary loss must fail: {out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &sqlite,
        "--query",
        "SELECT amount FROM target WHERE id=1",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.25\n");
    sql(&url, &[&format!("DROP TABLE {source}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_float_loss(
    url: &str,
    label: &str,
    time_type: &str,
    float_type: &str,
    lossy: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-float-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rf_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rf_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-float-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(20,4) NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount {float_type} NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.5000),(2,'2026-12-21 12:00:00',2.0000)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount={lossy} WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy floating-point output must fail: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.5\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_float32_and_float64_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_float_loss(&url, "pg32", "TIMESTAMP", "REAL", "1.1000", "");
        server_reconciliation_rejects_float_loss(
            &url,
            "pg64",
            "TIMESTAMP",
            "DOUBLE PRECISION",
            "12345678901234.5678",
            "",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_float32_and_float64_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_float_loss(
            &url,
            "my32",
            "DATETIME",
            "FLOAT",
            "1.1000",
            " ENGINE=InnoDB",
        );
        server_reconciliation_rejects_float_loss(
            &url,
            "my64",
            "DATETIME",
            "DOUBLE",
            "12345678901234.5678",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_timestamp_to_date_loss(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-date-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rd_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rd_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-date-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_time {time_type} NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_time DATE NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','2026-12-20 00:00:00'),(2,'2026-12-21 12:00:00','2026-12-20 00:00:00')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (3,'2026-12-21 12:30:00','2026-12-20 12:34:56')"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(
        code,
        Some(1),
        "lossy incremental date conversion must fail: {out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target} WHERE id=3"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_time='2026-12-20 00:00:00' WHERE id=3"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_time='2026-12-20 12:34:56' WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy timestamp-to-date output must fail: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT event_time FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "event_time\n2026-12-20\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_timestamp_to_date_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_timestamp_to_date_loss(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_timestamp_to_date_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_timestamp_to_date_loss(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_reports_post_commit_publish_failure_and_retries_safely() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-publish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "publish-failure", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
    let report = dir.join("missing.csv");
    let barrier = dir.join("barrier");
    let release = dir.join("release");
    let args = [
        "run",
        "--atomic-incremental",
        "publish-failure",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
        .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "reconcile stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no reconcile barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::write(&report, b"other data").unwrap();
    std::fs::write(release, b"go").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("reconciliation committed"));
    assert_eq!(std::fs::read(&report).unwrap(), b"other data");
    let second = dir.join("missing-retry.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "publish-failure",
        "--reconcile",
        "--missing-keys",
        second.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT (SELECT payload FROM target WHERE id=1) AS payload, (SELECT COUNT(*) FROM changes) AS n",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload,n\nfixed,1\n");
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_integer_range_loss(
    url: &str,
    label: &str,
    time_type: &str,
    target_type: &str,
    lossy: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-int-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table_label = label.replace('-', "_");
    let source = format!("hoppin_ri_src_{table_label}_{}", std::process::id());
    let target = format!("hoppin_ri_dst_{table_label}_{}", std::process::id());
    let job = format!("reconcile-int-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount BIGINT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount {target_type} NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',10),(2,'2026-12-21 12:00:00',20)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount={lossy} WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "out-of-range integer must fail: {out}{err}");
    assert!(err.contains("out of range"), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n10\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_integer_range_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "pg",
            "TIMESTAMP",
            "SMALLINT",
            "40000",
            "",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_integer_range_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "my-small",
            "DATETIME",
            "SMALLINT",
            "40000",
            " ENGINE=InnoDB",
        );
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "my-unsigned",
            "DATETIME",
            "INT UNSIGNED",
            "-1",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_implicit_numeric_date(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-cast-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_cast_src_{label}_{}", std::process::id());
    let target = format!("hoppin_cast_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-cast-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_day BIGINT){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_day DATE){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',NULL),(2,'2026-12-21 12:00:00',NULL)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_day=20261220 WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "implicit numeric-to-date conversion must fail: {out}{err}"
    );
    assert!(err.contains("incompatible typed value"), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT event_day FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "event_day\n\"\"\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_implicit_numeric_date() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_implicit_numeric_date(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_implicit_numeric_date() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_implicit_numeric_date(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_fixed_char_padding(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-char-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rc_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rc_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-char-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload CHAR(4) NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','ABCD'),(2,'2026-12-21 12:00:00','EFGH')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='x' WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "fixed-width padding must fail: {out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT payload FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nABCD\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='ABC ' WHERE id=1")],
    );
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "trailing spaces must fail closed: {out}{err}"
    );
    assert!(!report.exists());
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='WXYZ' WHERE id=1")],
    );
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "fixed-width value should load: {out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT payload FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nWXYZ\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_fixed_char_padding() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_fixed_char_padding(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_fixed_char_padding() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_fixed_char_padding(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}
