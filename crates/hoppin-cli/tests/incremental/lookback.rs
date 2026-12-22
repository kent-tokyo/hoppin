//! Atomic incremental loads with `lookback`.

#[cfg(feature = "fault-injection")]
use std::process::Command;

use crate::common::hoppin;
use crate::support::{cleanup_atomic_job, sql};

#[test]
fn sqlite_atomic_lookback_captures_late_boundary_and_same_timestamp_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-lookback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00','a'), (20,'2026-12-21 12:00:00','b')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "atomic lookback"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let path = def.to_str().unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "late-window",
        "--batch-size",
        "1",
        path,
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id,stamp,payload FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES (1,'2026-12-21 10:00:00','boundary'), (2,'2026-12-21 09:59:59','outside'), (3,'2026-12-21 12:00:00','same-time'), (30,'2026-12-21 12:30:00','new')",
        ],
    );
    run();
    let expected = "id,stamp,payload\n1,2026-12-21 10:00:00,boundary\n3,2026-12-21 12:00:00,same-time\n10,2026-12-21 12:00:00,a\n20,2026-12-21 12:00:00,b\n30,2026-12-21 12:30:00,new\n";
    assert_eq!(export(), expected);
    run();
    assert_eq!(export(), expected);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn sqlite_atomic_lookback_resume_after_kill(variable: &str) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-kill-{}-{variable}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00','a'), (20,'2026-12-21 12:00:00','b')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "window kill"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "window-kill",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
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
            "INSERT INTO source VALUES (1,'2026-12-21 10:45:00','late1'), (5,'2026-12-21 11:01:00','late2'), (30,'2026-12-21 12:30:00','new')",
        ],
    );
    let count = export("SELECT COUNT(*) AS n FROM hoppin_recovery_commits");
    let sequence: u64 = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env(variable, &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before committed barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES (0,'2026-12-21 11:00:00','behind-page'), (40,'2026-12-21 13:00:00','after-upper')",
        ],
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        if variable == "HOPPIN_TEST_INCREMENTAL_PREPARED" {
            "id\n0\n1\n5\n10\n20\n30\n"
        } else {
            "id\n1\n5\n10\n20\n30\n"
        }
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_resumes_the_original_window_after_process_kill() {
    for variable in [
        "HOPPIN_TEST_INCREMENTAL_PREPARED",
        "HOPPIN_TEST_INCREMENTAL_COMMITTED",
    ] {
        sqlite_atomic_lookback_resume_after_kill(variable);
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_fixes_upper_bound_before_the_first_page() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00')",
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
    let args = [
        "run",
        "--atomic-incremental",
        "window-start",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let barrier = dir.join("window.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_COMMITTED", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "1")
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before window marker"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no window marker");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &["INSERT INTO source VALUES (2,'2026-12-21 13:00:00')"],
    );
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    assert_eq!(export(), "id\n1\n");
    run();
    assert_eq!(export(), "id\n1\n2\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_unsafe_inputs_before_writing() {
    for scenario in [
        "append",
        "no-key",
        "wrong-key",
        "null",
        "noncanonical",
        "numeric",
        "text-key",
        "changed-key",
    ] {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-window-unsafe-{}-{scenario}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let target = if scenario == "no-key" {
            "CREATE TABLE target (id INTEGER, stamp TEXT)"
        } else {
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT)"
        };
        let value = match scenario {
            "null" => "NULL",
            "noncanonical" => "'2026-12-21T10:00:00'",
            "numeric" => "123",
            _ => "'2026-12-21 10:00:00'",
        };
        let source_type = if scenario == "numeric" {
            "INTEGER"
        } else {
            "TEXT"
        };
        let id_type = if scenario == "text-key" {
            "TEXT"
        } else {
            "INTEGER"
        };
        sql(
            &url,
            &[
                &format!("CREATE TABLE source (id {id_type} PRIMARY KEY, stamp {source_type})"),
                target,
                &format!("INSERT INTO source VALUES (1, {value})"),
            ],
        );
        let def = dir.join("pipeline.toml");
        let mode = if scenario == "append" {
            ""
        } else if scenario == "wrong-key" {
            "mode = 'upsert'\nkeys = ['stamp']"
        } else {
            "mode = 'upsert'\nkeys = ['id']"
        };
        let transform = if scenario == "changed-key" {
            "[[steps]]\nname = 'change'\ntype = 'map'\ncolumn = 'id'\nvalues = { '1' = '2' }\n"
        } else {
            ""
        };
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
{transform}
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
{mode}
"#
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "unsafe",
            "--batch-size",
            "1",
            def.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(1), "{scenario}: {out}{err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM target",
        ]);
        assert_eq!(code, Some(0), "{scenario}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n", "{scenario}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(feature = "fault-injection")]
fn live_atomic_lookback_recovers_across_a_window(
    url: String,
    label: &str,
    timestamp_type: &str,
    engine: &str,
    prepared: bool,
) {
    let stage = if prepared { "p" } else { "c" };
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-{label}-{stage}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_win_src_{stage}_{}", std::process::id());
    let target = format!("hoppin_win_dst_{stage}_{}", std::process::id());
    let job = format!("hoppin_win_job_{stage}_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (10,'2026-12-21 12:00:00','a'),(20,'2026-12-21 12:00:00','b')"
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
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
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
        &[&format!(
            "INSERT INTO {source} VALUES (1,'2026-12-21 10:45:00','late1'),(5,'2026-12-21 11:01:00','late2'),(30,'2026-12-21 12:30:00','new')"
        )],
    );
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let count = export(&format!(
        "SELECT COUNT(*) AS n FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{digest}:%'"
    ));
    let sequence = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env(
            if prepared {
                "HOPPIN_TEST_INCREMENTAL_PREPARED"
            } else {
                "HOPPIN_TEST_INCREMENTAL_COMMITTED"
            },
            &barrier,
        )
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before committed barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &[&format!(
            "INSERT INTO {source} VALUES (0,'2026-12-21 11:00:00','behind-page'),(40,'2026-12-21 13:00:00','after-upper')"
        )],
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        if prepared {
            "id\n0\n1\n5\n10\n20\n30\n"
        } else {
            "id\n1\n5\n10\n20\n30\n"
        }
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    cleanup_atomic_job(&url, &job);
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_recovers_across_a_window() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        for prepared in [true, false] {
            live_atomic_lookback_recovers_across_a_window(
                url.clone(),
                "postgres",
                "TIMESTAMP",
                "",
                prepared,
            );
        }
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_recovers_across_a_window() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        for prepared in [true, false] {
            live_atomic_lookback_recovers_across_a_window(
                url.clone(),
                "mysql",
                "DATETIME",
                " ENGINE=InnoDB",
                prepared,
            );
        }
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_can_extend_an_existing_atomic_upsert() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-migrate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    let pipeline = format!(
        r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
    );
    std::fs::write(&def, &pipeline).unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "upgrade",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (1,'2026-12-21 11:00:00')"],
    );
    std::fs::write(
        &def,
        pipeline.replace(
            "incremental = 'stamp'",
            "incremental = 'stamp'\nlookback = '2h'",
        ),
    )
    .unwrap();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id\n1\n10\n");
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n2\n");
    // An empty source must complete the window without moving H backwards.
    // Deletions are not propagated; a later in-window row is still found.
    sql(&url, &["DELETE FROM source"]);
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (2,'2026-12-21 11:30:00')"],
    );
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id\n1\n2\n10\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rolls_back_a_failed_page_and_recovers() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-failed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL CHECK(payload <> 'bad'))",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','good'), (2,'2026-12-21 12:00:00','bad'), (3,'2026-12-21 12:00:00','good')",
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
    let args = [
        "run",
        "--atomic-incremental",
        "failed-page",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    assert_eq!(export(), "id\n");
    sql(&url, &["UPDATE source SET payload = 'fixed' WHERE id = 2"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(), "id\n1\n2\n3\n");
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(), "id\n1\n2\n3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_handles_late_composite_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-composite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (a INTEGER NOT NULL, b INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (a,b))",
            "CREATE TABLE target (a INTEGER NOT NULL, b INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (a,b))",
            "INSERT INTO source VALUES (1,1,'2026-12-21 12:00:00'),(1,3,'2026-12-21 12:00:00')",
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
keys = ['a','b']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "composite",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (1,2,'2026-12-21 12:00:00')"],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT a,b FROM target ORDER BY a,b",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "a,b\n1,1\n1,2\n1,3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_noninteger_storage_in_composite_key() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-storage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER NOT NULL, part INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (id,part))",
            "CREATE TABLE target (id INTEGER NOT NULL, part INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (id,part))",
            "INSERT INTO source VALUES (1,'abc','2026-12-21 12:00:00')",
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
keys = ['id','part']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-storage",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("declared storage type"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn atomic_lookback_rejects_a_stale_writer(
    url: &str,
    label: &str,
    timestamp_type: &str,
    engine: &str,
    pause_after_read: bool,
) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-writers-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table_label = label.replace('-', "_");
    let source = format!("hoppin_writer_src_{table_label}_{}", std::process::id());
    let target = format!("hoppin_writer_dst_{table_label}_{}", std::process::id());
    let job = format!("hoppin_writer_job_{label}_{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00','old'),(2,'2026-12-21 12:00:00','two')"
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
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let barrier = dir.join("committed.barrier");
    let release = dir.join("release");
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut stale = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(
                if pause_after_read {
                    "HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE"
                } else {
                    "HOPPIN_TEST_INCREMENTAL_COMMITTED"
                },
                &barrier,
            )
            .env(
                "HOPPIN_TEST_INCREMENTAL_SEQUENCE",
                if pause_after_read { "2" } else { "1" },
            )
            .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            stale.0.try_wait().unwrap().is_none(),
            "stale writer stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            stale.0.kill().unwrap();
            stale.0.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = 'new' WHERE id = 1")],
    );
    run();
    std::fs::write(&release, b"go").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let status = loop {
        if let Some(status) = stale.0.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            stale.0.kill().unwrap();
            stale.0.wait().unwrap();
            panic!("stale writer did not stop");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        !status.success(),
        "stale writer must fail on the committed sequence"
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
    assert_eq!(out.replace("\r\n", "\n"), "id,payload\n1,new\n2,two\n");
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

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_rejects_stale_page_after_source_read() {
    let path =
        std::env::temp_dir().join(format!("hoppin-stale-page-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    atomic_lookback_rejects_a_stale_writer(&url, "sqlite-page", "TEXT", "", true);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_rejects_stale_page_after_source_read() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "postgres-page", "TIMESTAMP", "", true);
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_rejects_stale_page_after_source_read() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        atomic_lookback_rejects_a_stale_writer(
            &url,
            "mysql-page",
            "DATETIME",
            " ENGINE=InnoDB",
            true,
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_rejects_stale_writer() {
    let path = std::env::temp_dir().join(format!("hoppin-writers-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    atomic_lookback_rejects_a_stale_writer(&url, "sqlite", "TEXT", "", false);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_rejects_stale_writer() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "postgres", "TIMESTAMP", "", false);
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_rejects_stale_writer() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "mysql", "DATETIME", " ENGINE=InnoDB", false);
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_updates_only_changed_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-changes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT COLLATE NOCASE, magnitude REAL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT COLLATE NOCASE, magnitude REAL)",
            "CREATE TABLE audit (id INTEGER)",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO audit VALUES (NEW.id); END",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','a',1.0000000000000002)",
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
    let args = [
        "run",
        "--atomic-incremental",
        "changes",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM audit",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    run();
    assert_eq!(count(), "n\n0\n");
    sql(
        &url,
        &["UPDATE source SET magnitude = 1.0000000000000004 WHERE id = 1"],
    );
    run();
    assert_eq!(count(), "n\n1\n");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT source.magnitude = target.magnitude AS same FROM source JOIN target USING (id)",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "same\n1\n");
    sql(&url, &["UPDATE source SET payload = 'A' WHERE id = 1"]);
    run();
    assert_eq!(count(), "n\n2\n");
    sql(&url, &["UPDATE source SET payload = NULL WHERE id = 1"]);
    run();
    run();
    assert_eq!(count(), "n\n3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn live_atomic_lookback_updates_only_changed_values(url: &str, label: &str) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-changes-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_changes_src_{}", std::process::id());
    let target = format!("hoppin_changes_dst_{}", std::process::id());
    let audit = format!("hoppin_changes_audit_{}", std::process::id());
    let trigger = format!("hoppin_changes_trg_{}", std::process::id());
    let function = format!("hoppin_changes_fn_{}", std::process::id());
    let collation = format!("hoppin_changes_ci_{}", std::process::id());
    let is_pg = label == "postgres";
    let (time_type, payload_type, suffix) = if is_pg {
        sql(
            url,
            &[&format!(
                "CREATE COLLATION {collation} (provider = icu, locale = 'und-u-ks-level1', deterministic = false)"
            )],
        );
        ("TIMESTAMP", format!("TEXT COLLATE \"{collation}\""), "")
    } else {
        (
            "DATETIME",
            "VARCHAR(100) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci".to_owned(),
            " ENGINE=InnoDB",
        )
    };
    let number_type = if is_pg { "DOUBLE PRECISION" } else { "DOUBLE" };
    let extra = if is_pg {
        ", \"PAYLOAD\" DOUBLE PRECISION"
    } else {
        ""
    };
    let extra_value = if is_pg { ",0.0" } else { "" };
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {payload_type}, magnitude {number_type}{extra}){suffix}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {payload_type}, magnitude {number_type}{extra}){suffix}"
            ),
            &format!("CREATE TABLE {audit} (id INTEGER){suffix}"),
        ],
    );
    if is_pg {
        sql(
            url,
            &[
                &format!(
                    "CREATE FUNCTION {function}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN INSERT INTO {audit} VALUES (NEW.id); RETURN NEW; END $$"
                ),
                &format!(
                    "CREATE TRIGGER {trigger} AFTER UPDATE ON {target} FOR EACH ROW EXECUTE FUNCTION {function}()"
                ),
            ],
        );
    } else {
        sql(
            url,
            &[&format!(
                "CREATE TRIGGER {trigger} AFTER UPDATE ON {target} FOR EACH ROW INSERT INTO {audit} VALUES (NEW.id)"
            )],
        );
    }
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00','a',1.0000000000000002{extra_value})"
        )],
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
    let job = format!("hoppin_changes_{label}_{}", std::process::id());
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {audit}"),
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    run();
    assert_eq!(count(), "n\n0\n");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET magnitude = 1.0000000000000004 WHERE id = 1"
        )],
    );
    run();
    assert_eq!(count(), "n\n1\n");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!(
            "SELECT CASE WHEN s.magnitude = t.magnitude THEN 1 ELSE 0 END AS same FROM {source} s JOIN {target} t ON s.id = t.id"
        ),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "same\n1\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = 'A' WHERE id = 1")],
    );
    run();
    assert_eq!(count(), "n\n2\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = NULL WHERE id = 1")],
    );
    run();
    run();
    assert_eq!(count(), "n\n3\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
            &format!("DROP TABLE {audit}"),
        ],
    );
    if is_pg {
        sql(
            url,
            &[
                &format!("DROP FUNCTION {function}()"),
                &format!("DROP COLLATION {collation}"),
            ],
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_updates_only_changed_values() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        live_atomic_lookback_updates_only_changed_values(&url, "postgres");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_updates_only_changed_values() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        live_atomic_lookback_updates_only_changed_values(&url, "mysql");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn atomic_lookback_works_between_supported_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite_input = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_output = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut inputs = vec![("sqlite", sqlite_input.as_str(), "TEXT", "")];
    let mut outputs = vec![("sqlite", sqlite_output.as_str(), "TEXT", "")];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("postgres", url, "TIMESTAMP", ""));
        outputs.push(("postgres", url, "TIMESTAMP", ""));
    }
    if let Some(url) = mysql.as_deref() {
        inputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
        outputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
    }
    for (in_name, in_url, in_type, in_engine) in &inputs {
        for (out_name, out_url, out_type, out_engine) in &outputs {
            let label = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_mat_src_{label}");
            let target = format!("hoppin_mat_dst_{label}");
            let job = format!("hoppin_mat_job_{label}");
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {in_type} NOT NULL, payload TEXT NOT NULL){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES (10,'2026-12-21 12:00:00','a'),(20,'2026-12-21 12:00:00','b')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {out_type} NOT NULL, payload TEXT NOT NULL){out_engine}"
                )],
            );
            let def = dir.join(format!("{label}.toml"));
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
            let args = [
                "run",
                "--atomic-incremental",
                &job,
                "--batch-size",
                "1",
                def.to_str().unwrap(),
            ];
            let run = || {
                let (code, out, err) = hoppin(&args);
                assert_eq!(code, Some(0), "{label}: {out}{err}");
            };
            run();
            sql(
                in_url,
                &[&format!(
                    "INSERT INTO {source} VALUES (1,'2026-12-21 10:00:00','boundary'),(2,'2026-12-21 09:59:59','outside'),(3,'2026-12-21 12:00:00','same'),(30,'2026-12-21 12:30:00','new')"
                )],
            );
            run();
            run();
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id FROM {target} ORDER BY id"),
            ]);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id\n1\n3\n10\n20\n30\n",
                "{label}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn live_atomic_lookback_rejects_timestamp_precision_loss(
    url: &str,
    label: &str,
    type_name: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-precision-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_precision_dst_{}", std::process::id());
    let job = format!("hoppin_precision_{label}_{}", std::process::id());
    sql(
        &input_url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00.123456789')",
        ],
    );
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {type_name} NOT NULL){engine}"
        )],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{input_url}'
table = 'source'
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
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("lose fractional precision"), "{label}: {err}");
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    assert_eq!(count(), "n\n0\n");
    sql(
        &input_url,
        &["UPDATE source SET stamp = '2026-12-21 12:00:00.123' WHERE id = 1"],
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{label}: {out}{err}");
    assert_eq!(count(), "n\n1\n");
    sql(url, &[&format!("DROP TABLE {target}")]);
    let zone_type = if label == "postgres" {
        "TIMESTAMP WITH TIME ZONE"
    } else {
        "TIMESTAMP(3)"
    };
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {zone_type} NOT NULL){engine}"
        )],
    );
    let zone_job = format!("{job}_zone");
    let zone_args = [
        "run",
        "--atomic-incremental",
        &zone_job,
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&zone_args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("timezone-independent"), "{label}: {err}");
    assert_eq!(count(), "n\n0\n");
    sql(url, &[&format!("DROP TABLE {target}")]);
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp VARCHAR(19) NOT NULL){engine}"
        )],
    );
    let text_job = format!("{job}_text");
    let text_args = [
        "run",
        "--atomic-incremental",
        &text_job,
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&text_args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("exceed its text length"), "{label}: {err}");
    assert_eq!(count(), "n\n0\n");
    cleanup_atomic_job(url, &job);
    cleanup_atomic_job(url, &zone_job);
    cleanup_atomic_job(url, &text_job);
    sql(url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_rejects_timestamp_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        live_atomic_lookback_rejects_timestamp_precision_loss(&url, "postgres", "TIMESTAMP(3)", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_atomic_lookback_rejects_timestamp_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        live_atomic_lookback_rejects_timestamp_precision_loss(
            &url,
            "mysql",
            "DATETIME(3)",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_checks_text_width_for_case_variant_column_names() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-column-case-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, STAMP VARCHAR(19) NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00.123')",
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
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "column-case",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("exceed its text length"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_preserves_distinct_text_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(id COLLATE BINARY))",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')",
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
    let args = [
        "run",
        "--atomic-incremental",
        "text-keys",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES ('A ','2026-12-21 12:00:00','space')",
            "UPDATE source SET payload = 'lower2' WHERE id = 'a'",
        ],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,payload FROM target ORDER BY id COLLATE BINARY",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,payload\nA,upper\nA ,space\na,lower2\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_colliding_text_primary_key() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-text-unsafe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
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
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-collation",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("types or collations"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_lookback_text_keys_work_between_supported_databases() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-text-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input_sqlite = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let output_sqlite = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mut mysql_url = None;
    let mut inputs = vec![("sqlite", input_sqlite.as_str(), "TEXT", "TEXT")];
    let mut outputs = vec![(
        "sqlite",
        output_sqlite.as_str(),
        "TEXT",
        "TEXT COLLATE NOCASE",
    )];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\""));
        outputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\""));
    }
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        // Retain the URL for the duration of the matrix below.
        mysql_url = Some(url);
    }
    if let Some(url) = mysql_url.as_deref() {
        inputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
        ));
        outputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
        ));
    }
    for (in_name, in_url, in_time, in_key) in &inputs {
        for (out_name, out_url, out_time, out_key) in &outputs {
            let label = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_txt_src_{label}");
            let target = format!("hoppin_txt_dst_{label}");
            let job = format!("hoppin_txt_job_{label}");
            let in_engine = if *in_name == "mysql" {
                " ENGINE=InnoDB"
            } else {
                ""
            };
            let out_engine = if *out_name == "mysql" {
                " ENGINE=InnoDB"
            } else {
                ""
            };
            let target_pk = if *out_name == "sqlite" {
                "PRIMARY KEY(id COLLATE BINARY)"
            } else {
                "PRIMARY KEY(id)"
            };
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id {in_key} NOT NULL PRIMARY KEY, stamp {in_time} NOT NULL, payload TEXT NOT NULL){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id {out_key} NOT NULL, stamp {out_time} NOT NULL, payload TEXT NOT NULL, {target_pk}){out_engine}"
                )],
            );
            let def = dir.join(format!("{label}.toml"));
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
            let args = [
                "run",
                "--atomic-incremental",
                &job,
                "--batch-size",
                "1",
                def.to_str().unwrap(),
            ];
            let run = || {
                let (code, out, err) = hoppin(&args);
                assert_eq!(code, Some(0), "{label}: {out}{err}");
            };
            run();
            sql(
                in_url,
                &[
                    &format!("INSERT INTO {source} VALUES ('A ','2026-12-21 12:00:00','space')"),
                    &format!("UPDATE {source} SET payload = 'lower2' WHERE id = 'a'"),
                ],
            );
            run();
            run();
            let order = match *out_name {
                "sqlite" => "id COLLATE BINARY",
                "postgres" => "id COLLATE \"C\"",
                _ => "BINARY id",
            };
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id,payload FROM {target} ORDER BY {order}"),
            ]);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id,payload\nA,upper\nA ,space\na,lower2\n",
                "{label}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_rejects_nondeterministic_text_primary_key() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-pg-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let target = format!("hoppin_txt_unsafe_{}", std::process::id());
    let collation = format!("hoppin_txt_ci_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE COLLATION {collation} (provider = icu, locale = 'und-u-ks-level1', deterministic = false)"
            ),
            &format!(
                "CREATE TABLE {target} (id TEXT COLLATE \"{collation}\" PRIMARY KEY, stamp TIMESTAMP NOT NULL)"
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
url = '{source_url}'
table = 'source'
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
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-pg-collation",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("types or collations"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP COLLATION {collation}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_lookback_rejects_colliding_text_primary_keys() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-mysql-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
        ],
    );
    for (label, collation) in [("case", "utf8mb4_0900_ai_ci"), ("space", "utf8mb4_bin")] {
        let target = format!("hoppin_txt_unsafe_{label}_{}", std::process::id());
        sql(
            &url,
            &[&format!(
                "CREATE TABLE {target} (id VARCHAR(128) CHARACTER SET utf8mb4 COLLATE {collation} PRIMARY KEY, stamp DATETIME NOT NULL) ENGINE=InnoDB"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{source_url}'
table = 'source'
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
        let (code, out, err) =
            hoppin(&["run", "--atomic-incremental", label, def.to_str().unwrap()]);
        assert_eq!(code, Some(1), "{label}: {out}{err}");
        assert!(err.contains("types or collations"), "{label}: {err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{label}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
        sql(&url, &[&format!("DROP TABLE {target}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_text_keys_resume_after_process_kill() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-text-kill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(id COLLATE BINARY))",
            "INSERT INTO source VALUES ('b','2026-12-21 12:00:00'),('d','2026-12-21 12:00:00')",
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
    let args = [
        "run",
        "--atomic-incremental",
        "text-kill",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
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
            "INSERT INTO source VALUES ('A','2026-12-21 11:00:00'),('a','2026-12-21 11:01:00'),('z','2026-12-21 12:30:00')",
        ],
    );
    let count = export("SELECT COUNT(*) AS n FROM hoppin_recovery_commits");
    let sequence = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_COMMITTED", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &["INSERT INTO source VALUES ('0','2026-12-21 11:00:00'),('Z','2026-12-21 13:00:00')"],
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\nA\na\nb\nd\nz\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\n0\nA\nZ\na\nb\nd\nz\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\n0\nA\nZ\na\nb\nd\nz\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_handles_mixed_composite_primary_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (code TEXT NOT NULL, seq INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(code,seq))",
            "CREATE TABLE target (code TEXT NOT NULL, seq INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(code,seq))",
            "INSERT INTO source VALUES ('A',2,'2026-12-21 12:00:00'),('a',1,'2026-12-21 12:00:00')",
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
keys = ['code','seq']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "mixed-keys",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES ('A',1,'2026-12-21 12:00:00'),('a',0,'2026-12-21 12:00:00')"],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT code,seq FROM target ORDER BY code COLLATE BINARY,seq",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "code,seq\nA,1\nA,2\na,0\na,1\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_lookback_uses_full_secondary_unique_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-unique-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_output = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    sql(
        &input,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')",
        ],
    );
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut outputs = vec![(
        "sqlite",
        sqlite_output.as_str(),
        "TEXT",
        "TEXT COLLATE NOCASE",
        "",
    )];
    if let Some(url) = postgres.as_deref() {
        outputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\"", ""));
    }
    if let Some(url) = mysql.as_deref() {
        outputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
            " ENGINE=InnoDB",
        ));
    }
    for (label, url, time_type, key_type, engine) in outputs {
        let target = format!("hoppin_unique_dst_{label}_{}", std::process::id());
        let index = format!("hoppin_unique_idx_{label}_{}", std::process::id());
        let job = format!("hoppin_unique_job_{label}_{}", std::process::id());
        sql(
            url,
            &[&format!(
                "CREATE TABLE {target} (code {key_type} NOT NULL, stamp {time_type} NOT NULL, payload TEXT NOT NULL){engine}"
            )],
        );
        let indexed = if label == "sqlite" {
            "code COLLATE BINARY"
        } else {
            "code"
        };
        sql(
            url,
            &[&format!(
                "CREATE UNIQUE INDEX {index} ON {target} ({indexed})"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{input}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
            ),
        )
        .unwrap();
        let args = [
            "run",
            "--atomic-incremental",
            &job,
            "--batch-size",
            "1",
            def.to_str().unwrap(),
        ];
        let run = || {
            let (code, out, err) = hoppin(&args);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
        };
        run();
        run();
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{label}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n2\n", "{label}");
        cleanup_atomic_job(url, &job);
        sql(url, &[&format!("DROP TABLE {target}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_partial_or_wrong_unique_indexes() {
    for scenario in ["partial", "wrong-columns", "unsafe-collation"] {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-window-index-{}-{scenario}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        sql(
            &url,
            &[
                "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
                "CREATE TABLE target (code TEXT NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
                "INSERT INTO source VALUES ('A','2026-12-21 12:00:00',1),('a','2026-12-21 12:00:00',1)",
            ],
        );
        let index = match scenario {
            "partial" => "CREATE UNIQUE INDEX unique_key ON target(code) WHERE active = 1",
            "wrong-columns" => "CREATE UNIQUE INDEX unique_key ON target(code,active)",
            _ => "CREATE UNIQUE INDEX unique_key ON target(code COLLATE NOCASE)",
        };
        sql(&url, &[index]);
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
keys = ['code']
"#
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "bad-index",
            def.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(1), "{scenario}: {out}{err}");
        assert!(err.contains("full unique index"), "{scenario}: {err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM target",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn postgres_atomic_lookback_rejects_partial_unique_index() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-partial-pg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_partial_dst_{}", std::process::id());
    let index = format!("hoppin_partial_idx_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00',1)",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {target} (code TEXT COLLATE \"C\" NOT NULL, stamp TIMESTAMP NOT NULL, active INTEGER NOT NULL)"
            ),
            &format!("CREATE UNIQUE INDEX {index} ON {target}(code) WHERE active = 1"),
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
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "partial-pg",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_lookback_rejects_prefix_unique_index() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
        return;
    };
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-prefix-mysql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_prefix_dst_{}", std::process::id());
    let index = format!("hoppin_prefix_idx_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A1','2026-12-21 12:00:00'),('A2','2026-12-21 12:00:00')",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {target} (code VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin NOT NULL, stamp DATETIME NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE UNIQUE INDEX {index} ON {target}(code(1))"),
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
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "prefix-mysql",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_does_not_confuse_case_variant_unique_columns() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-pg-case-index-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_case_src_{}", std::process::id());
    let target = format!("hoppin_case_dst_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (\"KEY\" TEXT COLLATE \"C\" PRIMARY KEY, \"key\" TEXT NOT NULL, stamp TIMESTAMP NOT NULL)"
            ),
            &format!(
                "CREATE TABLE {target} (\"KEY\" TEXT COLLATE \"C\" NOT NULL, \"key\" TEXT UNIQUE NOT NULL, stamp TIMESTAMP NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES ('A','x','2026-12-21 12:00:00'),('a','y','2026-12-21 12:00:00')"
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
keys = ['KEY']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "pg-case-index",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_uses_exact_case_for_timestamp_precision() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-pg-case-time-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_case_time_src_{}", std::process::id());
    let target = format!("hoppin_case_time_dst_{}", std::process::id());
    let job = format!("hoppin_case_time_job_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp TIMESTAMP(6) NOT NULL, \"STAMP\" TIMESTAMP(6) NOT NULL)"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, \"STAMP\" TIMESTAMP(6) NOT NULL, stamp TIMESTAMP(3) NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00.123456','2026-12-21 12:00:00')"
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
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def.to_str().unwrap()]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("lose fractional precision"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    cleanup_atomic_job(&url, &job);
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}
