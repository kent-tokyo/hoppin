//! Atomic incremental loads: the checkpoint commits with the rows.

#[cfg(feature = "fault-injection")]
use std::process::Command;

use crate::common::hoppin;
use crate::support::sql;

#[cfg(feature = "fault-injection")]
fn atomic_incremental_crash(url: &str, dir: &std::path::Path, before: bool, sequence: u64) {
    let scenario = if before { "before" } else { "after" };
    let stamp_type = if before { "TEXT" } else { "INTEGER" };
    let suffix = format!("{}_{scenario}_{sequence}", std::process::id());
    let input = format!("hoppin_atomic_input_{suffix}");
    let output = format!("hoppin_atomic_output_{suffix}");
    let job = format!("hoppin_atomic_job_{suffix}");
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp {stamp_type} NOT NULL, payload TEXT NOT NULL)"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp {stamp_type}, payload TEXT)"),
            &format!(
                "INSERT INTO {input} VALUES (4,'20','d'),(2,'10','b'),(1,'10','a'),(3,'10','c'),(5,'30','e')"
            ),
        ],
    );
    let def = dir.join(format!("{scenario}.toml"));
    std::fs::write(
        &def,
        format!(
            r#"
name = "atomic checkpoint"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "select"
type = "select"
columns = ["id", "stamp", "payload"]
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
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
    let barrier = dir.join(format!("{scenario}-{sequence}.barrier"));
    let variable = if before {
        "HOPPIN_TEST_INCREMENTAL_PREPARED"
    } else {
        "HOPPIN_TEST_INCREMENTAL_COMMITTED"
    };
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
            "incremental child stopped before {scenario} barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("incremental child did not reach {scenario} barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    let query = format!("SELECT id, stamp, payload FROM {output} ORDER BY id");
    let prefix = "id,stamp,payload\n";
    assert_eq!(
        export(&query),
        match (sequence, before) {
            (1, true) => prefix.to_owned(),
            (1, false) | (2, true) => format!("{prefix}1,10,a\n2,10,b\n"),
            (2, false) => format!("{prefix}1,10,a\n2,10,b\n3,10,c\n4,20,d\n"),
            _ => unreachable!(),
        }
    );
    use sha2::{Digest, Sha256};
    let prefix_hash = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let ledger = format!(
        "SELECT COUNT(*) AS n FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{prefix_hash}:%'"
    );
    assert_eq!(
        export(&ledger),
        format!("n\n{}\n", sequence - u64::from(before))
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let expected = format!("{prefix}1,10,a\n2,10,b\n3,10,c\n4,20,d\n5,30,e\n");
    assert_eq!(export(&query), expected);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("committed 0 rows"), "{out}");
    assert_eq!(export(&query), expected);
    assert_eq!(export(&ledger), "n\n3\n");
    sql(url, &[&format!("INSERT INTO {input} VALUES (6,'30','f')")]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(&query), format!("{expected}6,30,f\n"));
    assert_eq!(export(&ledger), "n\n4\n");
    sql(
        url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_incremental_survives_process_kill() {
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_incremental_survives_process_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-postgres-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_incremental_survives_process_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-mysql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_incremental_between_mysql_and_other_databases() {
    let Ok(mysql) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-mysql-cross-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite = format!("sqlite://{}?mode=rwc", dir.join("cross.db").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mut pairs = vec![
        ("sqlite_mysql", &sqlite, &mysql),
        ("mysql_sqlite", &mysql, &sqlite),
    ];
    if let Some(ref pg) = postgres {
        pairs.push(("postgres_mysql", pg, &mysql));
        pairs.push(("mysql_postgres", &mysql, pg));
    }
    for (label, input_url, output_url) in pairs {
        let input = format!("cross_input_{}_{}", label, std::process::id());
        let output = format!("cross_output_{}_{}", label, std::process::id());
        let job = format!("cross_job_{}_{}", label, std::process::id());
        sql(
            input_url,
            &[
                &format!(
                    "CREATE TABLE {input} (id BIGINT PRIMARY KEY, stamp INTEGER NOT NULL, payload TEXT NOT NULL)"
                ),
                &format!(
                    "INSERT INTO {input} VALUES (9007199254740992,10,'a'),(9007199254740993,10,'b'),(9007199254740994,10,'c')"
                ),
            ],
        );
        sql(
            output_url,
            &[&format!(
                "CREATE TABLE {output} (id BIGINT, stamp INTEGER, payload TEXT)"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
name = "cross database"
[[steps]]
name = "input"
type = "db-input"
url = '{input_url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{output_url}'
table = '{output}'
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
        for _ in 0..2 {
            let (code, out, err) = hoppin(&args);
            assert_eq!(code, Some(0), "{out}{err}");
        }
        let query = format!("SELECT id, stamp, payload FROM {output} ORDER BY id");
        let (code, out, err) = hoppin(&["db", "export", "--url", output_url, "--query", &query]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            out.replace("\r\n", "\n"),
            "id,stamp,payload\n9007199254740992,10,a\n9007199254740993,10,b\n9007199254740994,10,c\n"
        );
        sql(input_url, &[&format!("DROP TABLE {input}")]);
        sql(output_url, &[&format!("DROP TABLE {output}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_incompatible_ledger() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let database = format!("hoppin_bad_ledger_{}", std::process::id());
    sql(&url, &[&format!("CREATE DATABASE {database}")]);
    let (base, old_database) = url.rsplit_once('/').expect("MySQL URL with database");
    let query = old_database
        .find('?')
        .map(|offset| &old_database[offset..])
        .unwrap_or("");
    let isolated = format!("{base}/{database}{query}");
    sql(
        &isolated,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL) ENGINE=InnoDB",
            "INSERT INTO source VALUES (1,1)",
            "CREATE TABLE destination (id INTEGER, stamp INTEGER) ENGINE=InnoDB",
            "CREATE TABLE hoppin_recovery_commits (marker VARCHAR(191) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin PRIMARY KEY, identity LONGTEXT NOT NULL) ENGINE=InnoDB",
        ],
    );
    let dir = std::env::temp_dir().join(format!("hoppin-bad-ledger-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pipeline.toml");
    std::fs::write(
        &path,
        format!(
            r#"
name = "bad ledger"
[[steps]]
name = "source"
type = "db-input"
url = '{isolated}'
table = 'source'
incremental = 'stamp'
[[steps]]
name = "destination"
type = "db-output"
url = '{isolated}'
table = 'destination'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-ledger",
        path.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("incompatible MySQL recovery ledger schema"),
        "{out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &isolated,
        "--query",
        "SELECT COUNT(*) AS n FROM destination",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP DATABASE {database}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_binary_cursor_before_writing() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let suffix = std::process::id();
    let input = format!("binary_input_{suffix}");
    let output = format!("binary_output_{suffix}");
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp VARBINARY(10) NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp VARBINARY(10)) ENGINE=InnoDB"),
            &format!("INSERT INTO {input} VALUES (1, X'FF')"),
        ],
    );
    let dir = std::env::temp_dir().join(format!("hoppin-binary-cursor-{suffix}"));
    std::fs::create_dir_all(&dir).unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "binary cursor"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "binary-cursor",
        def.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("unsupported MySQL incremental cursor column `stamp`"),
        "{out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {output}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_nontransactional_output() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-mysql-myisam-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = format!("hoppin_myisam_input_{}", std::process::id());
    let output = format!("hoppin_myisam_output_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp INTEGER) ENGINE=MyISAM"),
            &format!("INSERT INTO {input} VALUES (1, 1)"),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject nontransactional output"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "myisam-test",
        def.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(err.contains("InnoDB"), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {output}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}
