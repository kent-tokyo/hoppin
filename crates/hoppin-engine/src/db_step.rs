//! `db-input` and `db-output` steps: the database driver is async, the
//! pipeline is not, so the database side runs on its own thread and rows
//! cross a bounded channel (memory stays bounded either way).

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use hoppin_core::data::{
    DataError, Item, Location, RecordSink, RecordSource, Rejected, Row, Schema, Value,
};
use hoppin_core::sql::{
    ColumnType, Dialect, LoadMeta, MergeMode, RunOptions, Step, Target, check_columns, coerce,
    plan_append, plan_append_direct, plan_merge, plan_merge_changed, run_plan, table_lock,
};
use hoppin_db::{Db, redact_url};

mod channel;
mod snowflake;
mod source;
mod writer;
use channel::{Msg, RecvSource, SendSink};
#[cfg(test)]
use hoppin_snowflake::exec::insert_sql as snowflake_insert_sql;
use snowflake::load_snowflake;
pub(crate) use snowflake::minimum_rows_error;
#[cfg(test)]
use snowflake::{snowflake_merge_sql, snowflake_output_types};
pub use source::open_source;
#[cfg(test)]
use source::validate_snowflake_checkpoint;
use source::{fixed_char_compatible, strict_input_compatible};
use writer::Gate;
#[cfg(test)]
use writer::integer_bounds;
pub use writer::{DbWriter, Write};

#[cfg(test)]
#[path = "snowflake_incremental_tests.rs"]
mod snowflake_incremental_tests;

/// Batches in flight between the threads.
const QUEUE: usize = 4;
/// Rows sent together: one hand-over per row made each row wake the other
/// thread.
const BATCH: usize = 256;

pub(crate) const CREATE_RECOVERY_LEDGER: &str = "CREATE TABLE IF NOT EXISTS hoppin_recovery_commits (marker TEXT PRIMARY KEY, identity TEXT NOT NULL)";

/// Create the ledger before opening a write transaction. MySQL DDL commits
/// implicitly, so it must never run between output writes and their marker.
pub(crate) async fn recovery_ledger(db: &mut Db) -> Result<(), String> {
    let sql = match db.dialect() {
        Dialect::Sqlite | Dialect::Postgres => CREATE_RECOVERY_LEDGER,
        Dialect::MySql => {
            "CREATE TABLE IF NOT EXISTS hoppin_recovery_commits (marker VARCHAR(191) CHARACTER SET ascii COLLATE ascii_bin PRIMARY KEY, identity LONGTEXT NOT NULL) ENGINE=InnoDB"
        }
        _ => return Err("recoverable output requires SQLite, PostgreSQL or MySQL".into()),
    };
    db.execute(sql)
        .await
        .map_err(|e| format!("cannot create recovery ledger: {e}"))?;
    if db.dialect() == Dialect::MySql {
        require_innodb(db, "hoppin_recovery_commits").await?;
        let pk = db
            .primary_key("hoppin_recovery_commits")
            .await
            .map_err(|e| e.to_string())?;
        if pk != ["marker"] {
            return Err("recovery ledger must have marker as its primary key".into());
        }
        // A pre-existing table may have the right name and engine but a
        // lossy marker or identity column. Reject it before writing rows.
        let columns = db
            .query_text(
                "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'hoppin_recovery_commits' \
             AND ((COLUMN_NAME = 'marker' AND DATA_TYPE = 'varchar' \
                   AND CHARACTER_MAXIMUM_LENGTH = 191 AND CHARACTER_SET_NAME = 'ascii' \
                   AND COLLATION_NAME = 'ascii_bin' AND IS_NULLABLE = 'NO') \
                  OR (COLUMN_NAME = 'identity' AND DATA_TYPE = 'longtext' \
                      AND IS_NULLABLE = 'NO')) ORDER BY COLUMN_NAME",
            )
            .await
            .map_err(|e| e.to_string())?;
        if columns
            != vec![
                vec![Some("identity".to_owned())],
                vec![Some("marker".to_owned())],
            ]
        {
            return Err("incompatible MySQL recovery ledger schema".into());
        }
    }
    Ok(())
}

async fn require_innodb(db: &mut Db, table: &str) -> Result<(), String> {
    let parts: Vec<_> = table.split('.').collect();
    let dialect = db.dialect();
    let (schema, name) = match parts.as_slice() {
        [name] if !name.is_empty() => ("DATABASE()".to_owned(), *name),
        [schema, name] if !schema.is_empty() && !name.is_empty() => {
            (dialect.quote_str(schema), *name)
        }
        _ => return Err("invalid MySQL table name".into()),
    };
    let sql = format!(
        "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {} AND TABLE_TYPE = 'BASE TABLE'",
        dialect.quote_str(name)
    );
    let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
    match rows.as_slice() {
        [row]
            if row
                .first()
                .and_then(|s| s.as_deref())
                .is_some_and(|s| s.eq_ignore_ascii_case("InnoDB")) =>
        {
            Ok(())
        }
        _ => Err(format!(
            "recoverable MySQL table `{table}` must exist and use InnoDB"
        )),
    }
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the database runtime: {e}"))
}

pub(crate) async fn connect(url: &str) -> Result<Db, String> {
    Db::connect(url)
        .await
        .map_err(|e| format!("cannot connect to {}: {e}", redact_url(url)))
}

/// `keys` left out: the target's primary key, named as the loaded columns
/// name it (Oracle stores unquoted names in upper case).
async fn primary_key(
    db: &mut Db,
    table: &str,
    columns: &[String],
    mode: MergeMode,
) -> Result<Vec<String>, String> {
    let pk = db
        .primary_key(table)
        .await
        .map_err(|e| format!("cannot read the primary key of {table}: {e}"))?;
    if pk.is_empty() {
        return Err(format!(
            "mode = \"{}\" without `keys` uses the primary key of {table}, but it has none; \
             list the columns that identify a row, for example keys = [\"伝票番号\"]",
            mode.name()
        ));
    }
    pk.iter()
        .map(|k| {
            columns
                .iter()
                .find(|c| *c == k)
                .or_else(|| columns.iter().find(|c| c.eq_ignore_ascii_case(k)))
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "mode = \"{}\" matches rows by the primary key of {table} ({}), \
                         but column {k:?} is not loaded; add it to the rows or set `keys`",
                        mode.name(),
                        pk.join(", ")
                    )
                })
        })
        .collect()
}

/// An id no other load has. The outputs of a run start at the same moment,
/// so the clock alone can give two of them the same id, and with it the same
/// stage table; the counter keeps ids of one process apart.
pub(crate) fn load_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "hoppin-run-{}-{:08x}-{:x}",
        now.as_secs(),
        now.subsec_nanos() ^ std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod load_id_tests {
    #[test]
    fn outputs_starting_together_get_different_ids() {
        let ids: Vec<String> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..8)
                .map(|_| s.spawn(|| (0..20_000).map(|_| super::load_id()).collect::<Vec<_>>()))
                .collect();
            threads
                .into_iter()
                .flat_map(|t| t.join().unwrap())
                .collect()
        });
        let unique: std::collections::HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
    }
}

#[cfg(test)]
mod snowflake_input_tests {
    use super::*;

    #[test]
    fn recovery_survives_process_killed_before_commit() {
        use hoppin_core::data::{DataType, Field};
        if let Ok(base) = std::env::var("HOPPIN_CRASH_TEST_DIR") {
            let dir = std::path::PathBuf::from(base);
            let url = std::env::var("HOPPIN_CRASH_TEST_URL").unwrap_or_else(|_| {
                format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display())
            });
            let table =
                std::env::var("HOPPIN_CRASH_TEST_TABLE").unwrap_or_else(|_| "output".into());
            let marker =
                std::env::var("HOPPIN_CRASH_TEST_MARKER").unwrap_or_else(|_| "crash-test".into());
            let mut writer =
                DbWriter::start_with_marker(&url, &table, Write::default(), "test", Some(marker));
            writer
                .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
                .unwrap();
            writer
                .write(Row {
                    row: 1,
                    values: vec![Value::Int(42)],
                })
                .unwrap();
            writer.prepare().unwrap();
            if std::env::var_os("HOPPIN_CRASH_TEST_AFTER_COMMIT").is_some() {
                writer.commit().unwrap();
            }
            std::fs::write(dir.join("prepared"), b"ready").unwrap();
            loop {
                std::thread::park();
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "hoppin-crash-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !dir.join("prepared").exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "worker exited before preparing"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "worker did not prepare"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let counts = rt.block_on(async {
            let mut db = connect(&url).await.unwrap();
            let rows = db.query_text("SELECT COUNT(*) FROM output").await.unwrap();
            let markers = db
                .query_text("SELECT COUNT(*) FROM hoppin_recovery_commits")
                .await
                .unwrap();
            (rows, markers)
        });
        assert_eq!(counts.0[0][0].as_deref(), Some("0"));
        assert_eq!(counts.1[0][0].as_deref(), Some("0"));
        let mut writer = DbWriter::start_with_marker(
            &url,
            "output",
            Write::default(),
            "test",
            Some("crash-test".into()),
        );
        writer
            .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
            .unwrap();
        writer
            .write(Row {
                row: 1,
                values: vec![Value::Int(42)],
            })
            .unwrap();
        assert_eq!(writer.commit().unwrap(), 1);
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn postgres_recovery_survives_process_kill() {
        use hoppin_core::data::{DataType, Field};
        let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
            return;
        };
        let suffix = fastrand::u64(..);
        let table = format!("hoppin_crash_{suffix}");
        let dir = std::env::temp_dir().join(format!("hoppin-pg-crash-{suffix}"));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("CREATE TABLE {table} (id INTEGER)"))
                .await
                .unwrap();
        });
        for after_commit in [false, true] {
            let marker = format!("crash-{suffix}-{after_commit}");
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .env("HOPPIN_CRASH_TEST_URL", &url)
            .env("HOPPIN_CRASH_TEST_TABLE", &table)
            .env("HOPPIN_CRASH_TEST_MARKER", &marker);
            if after_commit {
                cmd.env("HOPPIN_CRASH_TEST_AFTER_COMMIT", "1");
            }
            let mut child = cmd.spawn().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !dir.join("prepared").exists() {
                assert!(child.try_wait().unwrap().is_none(), "worker exited early");
                assert!(std::time::Instant::now() < deadline, "worker timed out");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            std::fs::remove_file(dir.join("prepared")).unwrap();
            let mut writer = DbWriter::start_with_marker(
                &url,
                &table,
                Write::default(),
                "test",
                Some(marker.clone()),
            );
            writer
                .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
                .unwrap();
            writer
                .write(Row {
                    row: 1,
                    values: vec![Value::Int(42)],
                })
                .unwrap();
            assert_eq!(writer.commit().is_ok(), !after_commit);
            let rows = rt.block_on(async {
                connect(&url)
                    .await
                    .unwrap()
                    .query_text(&format!("SELECT id FROM {table}"))
                    .await
                    .unwrap()
            });
            assert_eq!(rows, vec![vec![Some("42".into())]]);
            rt.block_on(async {
                let mut db = connect(&url).await.unwrap();
                db.execute(&format!("DELETE FROM {table}")).await.unwrap();
                db.execute(&format!(
                    "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
                    marker
                ))
                .await
                .unwrap();
            });
        }
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("DROP TABLE {table}"))
                .await
                .unwrap();
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_survives_process_killed_after_commit() {
        use hoppin_core::data::{DataType, Field};
        let dir = std::env::temp_dir().join(format!(
            "hoppin-after-{}-{}",
            std::process::id(),
            fastrand::u64(..)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "db_step::snowflake_input_tests::recovery_survives_process_killed_before_commit",
            ])
            .env("HOPPIN_CRASH_TEST_DIR", &dir)
            .env("HOPPIN_CRASH_TEST_AFTER_COMMIT", "1")
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !dir.join("prepared").exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "worker exited before committing"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "worker did not commit"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let mut writer = DbWriter::start_with_marker(
            &url,
            "output",
            Write::default(),
            "test",
            Some("crash-test".into()),
        );
        writer
            .begin(&Schema::new(vec![Field::new("id", DataType::Integer)]))
            .unwrap();
        writer
            .write(Row {
                row: 1,
                values: vec![Value::Int(42)],
            })
            .unwrap();
        assert!(writer.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recovery_marker_commits_with_postgres_output() {
        use hoppin_core::data::{DataType, Field};
        let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
            return;
        };
        let suffix = fastrand::u64(..);
        let table = format!("hoppin_marker_test_{suffix}");
        let marker = format!("test-{suffix}");
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute(&format!("CREATE TABLE {table} (id INTEGER)"))
                .await
                .unwrap();
        });
        let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
        let row = Row {
            row: 1,
            values: vec![Value::Int(42)],
        };
        let writer = || {
            DbWriter::start_with_marker(
                &url,
                &table,
                Write::default(),
                "test",
                Some(marker.clone()),
            )
        };
        let mut interrupted = writer();
        interrupted.begin(&schema).unwrap();
        interrupted.write(row.clone()).unwrap();
        interrupted.prepare().unwrap();
        interrupted.abort();
        let after_abort = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text(&format!("SELECT COUNT(*) FROM {table}"))
                .await
                .unwrap()
        });
        assert_eq!(after_abort[0][0].as_deref(), Some("0"));
        let mut first = writer();
        first.begin(&schema).unwrap();
        first.write(row.clone()).unwrap();
        first.commit().unwrap();
        let mut replay = writer();
        replay.begin(&schema).unwrap();
        replay.write(row).unwrap();
        assert!(replay.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text(&format!("SELECT id FROM {table}"))
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        rt.block_on(async {
            let mut db = connect(&url).await.unwrap();
            db.execute(&format!(
                "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
                marker
            ))
            .await
            .unwrap();
            db.execute(&format!("DROP TABLE {table}")).await.unwrap();
        });
    }

    #[test]
    fn recovery_marker_commits_with_sqlite_output() {
        use hoppin_core::data::{DataType, Field};
        let path = std::env::temp_dir().join(format!(
            "hoppin-marker-{}-{}.db",
            std::process::id(),
            fastrand::u64(..)
        ));
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let rt = runtime().unwrap();
        rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .execute("CREATE TABLE output (id INTEGER)")
                .await
                .unwrap();
        });
        let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
        let row = Row {
            row: 1,
            values: vec![Value::Int(42)],
        };
        let writer = || {
            DbWriter::start_with_marker(
                &url,
                "output",
                Write::default(),
                "test",
                Some("run-output".into()),
            )
        };
        let mut interrupted = writer();
        interrupted.begin(&schema).unwrap();
        interrupted.write(row.clone()).unwrap();
        interrupted.prepare().unwrap();
        interrupted.abort();
        let after_abort = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT COUNT(*) FROM output")
                .await
                .unwrap()
        });
        assert_eq!(after_abort[0][0].as_deref(), Some("0"));
        let mut first = writer();
        first.begin(&schema).unwrap();
        first.write(row.clone()).unwrap();
        first.commit().unwrap();
        let mut replay = writer();
        replay.begin(&schema).unwrap();
        replay.write(row).unwrap();
        assert!(replay.commit().is_err());
        let rows = rt.block_on(async {
            connect(&url)
                .await
                .unwrap()
                .query_text("SELECT id FROM output")
                .await
                .unwrap()
        });
        assert_eq!(rows, vec![vec![Some("42".into())]]);
        drop(rt);
        // SQLx closes dropped SQLite connections on background threads.
        // Windows may still deny removal while those handles are closing.
        #[cfg(windows)]
        for _ in 0..40 {
            match std::fs::remove_file(&path) {
                Ok(()) => return,
                Err(e) if e.raw_os_error() == Some(32) => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => panic!("could not remove test database: {e}"),
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn snowflake_merge_quotes_identifiers_and_checks_modes() {
        let columns = vec!["ID".to_string(), "会社\"名".to_string()];
        let keys = vec!["ID".to_string()];
        let (duplicate, target_duplicate, missing, sql) =
            snowflake_merge_sql("target", "stage", &columns, &keys, &[], MergeMode::Upsert)
                .unwrap();
        assert!(duplicate.contains("GROUP BY \"ID\" HAVING COUNT(*) > 1"));
        assert!(
            target_duplicate
                .contains("WHERE EXISTS (SELECT 1 FROM stage s WHERE t.\"ID\" = s.\"ID\")")
        );
        assert!(target_duplicate.contains("GROUP BY t.\"ID\" HAVING COUNT(*) > 1"));
        assert!(missing.is_none());
        let sql = sql.unwrap();
        assert!(sql.contains("\"会社\"\"名\" = s.\"会社\"\"名\""));
        assert!(sql.contains("WHEN NOT MATCHED THEN INSERT"));
        let (_, _, missing, _) =
            snowflake_merge_sql("target", "stage", &columns, &keys, &[], MergeMode::Update)
                .unwrap();
        assert!(missing.unwrap().contains("NOT EXISTS"));
        assert!(
            snowflake_merge_sql("target", "stage", &columns, &[], &[], MergeMode::Upsert).is_err()
        );
        assert!(
            snowflake_merge_sql(
                "target",
                "stage",
                &columns,
                &["missing".into()],
                &[],
                MergeMode::Upsert
            )
            .is_err()
        );
    }

    #[test]
    fn replace_by_deletes_only_matching_values() {
        let (nulls, delete) =
            snowflake::replace_by_sql("\"T\"", "\"S\"", &["月".into(), "店".into()]);
        assert_eq!(
            nulls,
            "SELECT COUNT(*) FROM \"S\" WHERE \"月\" IS NULL OR \"店\" IS NULL"
        );
        assert_eq!(
            delete,
            "DELETE FROM \"T\" t USING (SELECT DISTINCT \"月\", \"店\" FROM \"S\") s WHERE t.\"月\" = s.\"月\" AND t.\"店\" = s.\"店\""
        );
    }

    #[test]
    fn live_snowflake_staged_pipeline_output() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE").is_err() {
            return;
        }
        let stage = std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE").unwrap();
        let stage_url = std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL").unwrap();
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_BULK_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = runtime() {
                    rt.block_on(async {
                        if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                            let _ = s
                                .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                                .await;
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (ID NUMBER(38,0), TXT VARCHAR, AMOUNT NUMBER(38,2))"
        )))
        .unwrap();
        let schema = Schema::new(
            ["ID", "TXT", "AMOUNT"]
                .into_iter()
                .map(|c| Field::new(c, DataType::String))
                .collect(),
        );
        let row = |id: &str, text: Option<&str>, amount: &str| Row {
            row: 1,
            values: vec![
                Value::Text(id.into()),
                text.map_or(Value::Null, |v| Value::Text(v.into())),
                Value::Text(amount.into()),
            ],
        };
        let writer = |mode: Option<MergeMode>, url: String| {
            DbWriter::start(
                "snowflake://",
                &table,
                Write {
                    mode,
                    keys: if mode.is_some() {
                        vec!["ID".into()]
                    } else {
                        vec![]
                    },
                    stage: Some(stage.clone()),
                    stage_url: Some(url),
                    ..Write::default()
                },
                "test",
            )
        };
        let mut append = writer(None, stage_url.clone());
        append.begin(&schema).unwrap();
        append
            .write(row(
                "1",
                Some("日本語,\"quoted\"\nline"),
                "123456789012345678901234567890123456.78",
            ))
            .unwrap();
        append.write(row("2", Some(""), "0.00")).unwrap();
        append.write(row("3", None, "-1.25")).unwrap();
        assert_eq!(append.commit().unwrap(), 3);
        assert_eq!(rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE (ID=1 AND TXT='日本語,\"quoted\"\nline' AND AMOUNT=123456789012345678901234567890123456.78) OR (ID=2 AND TXT='' AND AMOUNT=0) OR (ID=3 AND TXT IS NULL AND AMOUNT=-1.25)"))).unwrap(), 3);
        let mut upsert = writer(Some(MergeMode::Upsert), stage_url.clone());
        upsert.begin(&schema).unwrap();
        upsert.write(row("1", Some("updated"), "42.00")).unwrap();
        upsert.write(row("4", Some("new"), "7.00")).unwrap();
        assert_eq!(upsert.commit().unwrap(), 2);
        assert_eq!(rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE (ID=1 AND TXT='updated' AND AMOUNT=42) OR (ID=4 AND TXT='new' AND AMOUNT=7)"))).unwrap(), 2);
        let mut aborted = writer(None, stage_url.clone());
        aborted.begin(&schema).unwrap();
        aborted.write(row("5", Some("abort"), "1")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=5")))
                .unwrap(),
            0
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["ID", "TXT", "AMOUNT"]
rows = [["7", "pipeline", "9.25"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
stage = "{stage}"
stage-url = "{stage_url}"
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=7 AND TXT='pipeline' AND AMOUNT=9.25"
            )))
            .unwrap(),
            1
        );
        let mut wrong_url = writer(None, format!("{stage_url}-wrong"));
        wrong_url.begin(&schema).unwrap();
        wrong_url.write(row("6", Some("wrong"), "1")).unwrap();
        assert!(wrong_url.commit().unwrap_err().contains("does not match"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            5
        );
    }

    #[test]
    fn live_snowflake_key_modes_check_and_commit() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_MERGE_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = runtime() {
                    rt.block_on(async {
                        if let Ok(mut session) = hoppin_snowflake::connect(&self.config).await {
                            let _ = session
                                .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                                .await;
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (ID NUMBER, PART VARCHAR, V VARCHAR, PRIMARY KEY (ID, PART))"
        )))
        .unwrap();
        rt.block_on(session.execute(&format!(
            "INSERT INTO {table} VALUES (1, 'a', 'old'), (2, 'b', 'stay')"
        )))
        .unwrap();
        let schema = Schema::new(
            ["ID", "PART", "V"]
                .into_iter()
                .map(|c| Field::new(c, DataType::String))
                .collect(),
        );
        let row = |id: &str, part: &str, v: &str| Row {
            row: 1,
            values: vec![
                Value::Text(id.into()),
                Value::Text(part.into()),
                Value::Text(v.into()),
            ],
        };
        let writer = |mode, keys: Vec<String>| {
            DbWriter::start(
                "snowflake://",
                &table,
                Write {
                    mode: Some(mode),
                    keys,
                    ..Write::default()
                },
                "test",
            )
        };
        let mut upsert = writer(MergeMode::Upsert, Vec::new());
        upsert.begin(&schema).unwrap();
        upsert.write(row("1", "a", "更新")).unwrap();
        upsert.write(row("3", "c", "new")).unwrap();
        assert_eq!(upsert.commit().unwrap(), 2);
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='更新') OR (ID=3 AND V='new')"
            )))
            .unwrap(),
            2
        );
        let keys = vec!["ID".into(), "PART".into()];
        let mut duplicate = writer(MergeMode::Upsert, keys.clone());
        duplicate.begin(&schema).unwrap();
        duplicate.write(row("4", "d", "first")).unwrap();
        duplicate.write(row("4", "d", "second")).unwrap();
        assert!(duplicate.commit().unwrap_err().contains("duplicate keys"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=4")))
                .unwrap(),
            0
        );
        rt.block_on(session.execute(&format!(
            "INSERT INTO {table} VALUES (1, 'a', 'duplicate target')"
        )))
        .unwrap();
        for mode in [
            MergeMode::Upsert,
            MergeMode::Update,
            MergeMode::Delete,
            MergeMode::InsertNew,
        ] {
            let mut output = writer(mode, keys.clone());
            output.begin(&schema).unwrap();
            output.write(row("1", "a", "must not change")).unwrap();
            assert!(
                output
                    .commit()
                    .unwrap_err()
                    .contains("target has duplicate matching keys")
            );
        }
        assert_eq!(rt.block_on(session.query_i64(&format!(
            "SELECT COUNT(*) FROM {table} WHERE ID=1 AND PART='a' AND V IN ('更新', 'duplicate target')"
        ))).unwrap(), 2);
        rt.block_on(session.execute(&format!(
            "DELETE FROM {table} WHERE ID=1 AND PART='a' AND V='duplicate target'"
        )))
        .unwrap();
        let mut missing = writer(MergeMode::Update, keys.clone());
        missing.begin(&schema).unwrap();
        missing.write(row("1", "a", "bad")).unwrap();
        missing.write(row("9", "z", "missing")).unwrap();
        assert!(missing.commit().unwrap_err().contains("no matching key"));
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=1 AND V='更新'"
            )))
            .unwrap(),
            1
        );
        let mut insert = writer(MergeMode::InsertNew, keys.clone());
        insert.begin(&schema).unwrap();
        insert.write(row("1", "a", "not updated")).unwrap();
        insert.write(row("4", "d", "added")).unwrap();
        insert.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='更新') OR (ID=4 AND V='added')"
            )))
            .unwrap(),
            2
        );
        let mut aborted = writer(MergeMode::Upsert, keys.clone());
        aborted.begin(&schema).unwrap();
        aborted.write(row("1", "a", "cancelled")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE ID=1 AND V='更新'"
            )))
            .unwrap(),
            1
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["ID", "PART", "V"]
rows = [["1", "a", "pipeline"], ["5", "e", "新規"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
mode = "upsert"
keys = ["ID", "PART"]
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE (ID=1 AND V='pipeline') OR (ID=5 AND V='新規')"
            )))
            .unwrap(),
            2
        );
        let mut delete = writer(MergeMode::Delete, keys);
        delete.begin(&schema).unwrap();
        delete.write(row("2", "b", "ignored")).unwrap();
        delete.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE ID=2")))
                .unwrap(),
            0
        );
        // NULL key components use SQL equality and therefore do not match.
        let null_table = format!("{table}_NULLS");
        let _null_cleanup = Cleanup {
            config: config.clone(),
            table: null_table.clone(),
        };
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {null_table} (ID NUMBER, PART VARCHAR, V VARCHAR)"
        )))
        .unwrap();
        rt.block_on(session.execute(&format!(
            "INSERT INTO {null_table} VALUES (NULL, 'a', 'before')"
        )))
        .unwrap();
        let mut null_upsert = DbWriter::start(
            "snowflake://",
            &null_table,
            Write {
                mode: Some(MergeMode::Upsert),
                keys: vec!["ID".into(), "PART".into()],
                ..Write::default()
            },
            "test",
        );
        null_upsert.begin(&schema).unwrap();
        null_upsert
            .write(Row {
                row: 1,
                values: vec![
                    Value::Null,
                    Value::Text("a".into()),
                    Value::Text("after".into()),
                ],
            })
            .unwrap();
        null_upsert.commit().unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {null_table} WHERE ID IS NULL"
            )))
            .unwrap(),
            2
        );
    }

    #[test]
    fn live_snowflake_output_commits_and_rolls_back() {
        use hoppin_core::data::{DataType, Field};
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_OUTPUT_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let rt = runtime().unwrap();
                rt.block_on(async {
                    if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                        let _ = s
                            .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                            .await;
                    }
                });
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!(
            "CREATE TABLE {table} (\"NAME\" VARCHAR, \"AMOUNT\" NUMBER(10,2))"
        )))
        .unwrap();
        let schema = Schema::new(vec![
            Field::new("NAME", DataType::String),
            Field::new("AMOUNT", DataType::String),
        ]);
        let row = |name: &str, amount: &str| Row {
            row: 1,
            values: vec![Value::Text(name.into()), Value::Text(amount.into())],
        };
        let mut writer = DbWriter::start("snowflake://", &table, Write::default(), "test");
        writer.begin(&schema).unwrap();
        writer.write(row("東京", "12.30")).unwrap();
        assert_eq!(writer.commit().unwrap(), 1);
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            1
        );
        let mut aborted = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        aborted.begin(&schema).unwrap();
        aborted.write(row("大阪", "7.50")).unwrap();
        aborted.prepare().unwrap();
        aborted.abort();
        assert_eq!(
            rt.block_on(
                session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE NAME = '東京'"))
            )
            .unwrap(),
            1
        );
        let mut invalid = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        invalid.begin(&schema).unwrap();
        invalid.write(row("invalid", "not a number")).unwrap();
        assert!(invalid.commit().is_err());
        assert_eq!(
            rt.block_on(
                session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE NAME = '東京'"))
            )
            .unwrap(),
            1
        );
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["NAME", "AMOUNT"]
rows = [["名古屋", "8.20"]]
[[steps]]
name = "output"
type = "db-output"
url = "snowflake://"
table = "{table}"
"#
        );
        let definition = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&definition, &crate::runner::RunOptions::default()).unwrap();
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE NAME = '名古屋' AND AMOUNT = 8.20"
            )))
            .unwrap(),
            1
        );
        let mut replaced = DbWriter::start(
            "snowflake://",
            &table,
            Write {
                truncate: true,
                ..Write::default()
            },
            "test",
        );
        replaced.begin(&schema).unwrap();
        replaced.write(row("大阪", "7.50")).unwrap();
        assert_eq!(replaced.commit().unwrap(), 1);
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {table} WHERE NAME = '大阪' AND AMOUNT = 7.50"
            )))
            .unwrap(),
            1
        );
    }

    #[test]
    fn live_snowflake_pipeline_writes_csv() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let path =
            std::env::temp_dir().join(format!("hoppin-snowflake-query-{}.csv", std::process::id()));
        let input = format!(
            r#"
format = 1
[[steps]]
name = "source"
type = "db-input"
url = "snowflake://"
query = "SELECT '東京' AS CITY, 12.30::NUMBER(10,2) AS AMOUNT"
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
            path.to_string_lossy()
        );
        let pipeline = crate::definition::parse(&input).unwrap();
        crate::runner::run(&pipeline, &crate::runner::RunOptions::default()).unwrap();
        let csv = std::fs::read_to_string(&path).unwrap();
        assert!(csv.contains("東京,12.30"), "{csv:?}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn snowflake_column_metadata_is_ordered_and_required() {
        struct Metadata(Option<Vec<String>>);
        impl hoppin_snowflake::Executor for Metadata {
            async fn execute(&mut self, _: &str) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn execute_bound(
                &mut self,
                _: &str,
                _: Vec<Option<String>>,
            ) -> Result<(), hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_i64(
                &mut self,
                _: &str,
            ) -> Result<i64, hoppin_snowflake::exec::ExecError> {
                unreachable!()
            }
            async fn query_strings(
                &mut self,
                _: &str,
            ) -> Result<Option<Vec<String>>, hoppin_snowflake::exec::ExecError> {
                Ok(self.0.clone())
            }
        }
        let rt = runtime().unwrap();
        let names = vec!["JSON".into(), "名\"前".into()];
        let mut metadata = Metadata(Some(vec![
            r#"["名\"前","BINARY"]"#.into(),
            r#"["JSON","VARIANT"]"#.into(),
        ]));
        assert_eq!(
            rt.block_on(snowflake_output_types(&mut metadata, "T", &names))
                .unwrap(),
            ["VARIANT", "BINARY"]
        );
        assert!(
            rt.block_on(snowflake_output_types(&mut Metadata(None), "T", &names))
                .is_err()
        );
        assert!(
            rt.block_on(snowflake_output_types(
                &mut Metadata(Some(vec![])),
                "T",
                &names
            ))
            .is_err()
        );
        assert!(
            rt.block_on(snowflake_output_types(
                &mut Metadata(Some(vec!["bad".into()])),
                "T",
                &names
            ))
            .is_err()
        );
    }

    #[test]
    fn snowflake_insert_parses_complex_types_and_preserves_nulls() {
        let types = vec![
            "TEXT".into(),
            "VARIANT".into(),
            "OBJECT".into(),
            "ARRAY".into(),
            "BINARY".into(),
        ];
        let sql = snowflake_insert_sql("T", "C1,C2,C3,C4,C5", "(?,?,?,?,?)", 2, Some(&types));
        assert_eq!(
            sql,
            "INSERT INTO T (C1,C2,C3,C4,C5) SELECT column1, PARSE_JSON(column2), PARSE_JSON(column3)::OBJECT, PARSE_JSON(column4)::ARRAY, TO_BINARY(column5, 'HEX') FROM VALUES (?,?,?,?,?), (?,?,?,?,?)"
        );
        assert_eq!(
            snowflake_insert_sql("T", "C", "(?)", 1, None),
            "INSERT INTO T (C) VALUES (?)"
        );
    }

    #[test]
    fn live_snowflake_type_round_trip() {
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_TYPES_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = runtime() {
                    rt.block_on(async {
                        if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                            let _ = s
                                .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                                .await;
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!("CREATE TABLE {table} (N NUMBER(38,0), D NUMBER(38,9), DAY DATE, TM TIME(9), NTZ TIMESTAMP_NTZ(9), LTZ TIMESTAMP_LTZ(9), TZ TIMESTAMP_TZ(9), FLAG BOOLEAN, BIN BINARY, V VARIANT, O OBJECT, A ARRAY, TXT VARCHAR, EMPTY_TEXT VARCHAR, MISSING VARCHAR)"))).unwrap();
        let query = r#"SELECT 12345678901234567890123456789012345678::NUMBER(38,0) N,
            12345678901234567890123456789.123456789::NUMBER(38,9) D,
            TO_DATE('2026-12-19') DAY, TO_TIME('12:34:56.123456789') TM,
            TO_TIMESTAMP_NTZ('2026-12-19 12:34:56.123456789') NTZ,
            TO_TIMESTAMP_LTZ('2026-12-19 12:34:56.123456789 +09:00') LTZ,
            TO_TIMESTAMP_TZ('2026-12-19 12:34:56.123456789 +09:00') TZ,
            TRUE FLAG, TO_BINARY('00ABFF', 'HEX') BIN,
            PARSE_JSON('{"x":"日本語","n":123456789012345678901234567890}') V,
            OBJECT_CONSTRUCT('k', '中文') O, PARSE_JSON('["한글",7,null]')::ARRAY A,
            '日本語中文한글' TXT, '' EMPTY_TEXT, NULL::VARCHAR MISSING"#;
        let mut source = open_source("snowflake://", Some(query), None, None).unwrap();
        let row = match source.next_item().unwrap() {
            Some(Item::Row(row)) => row,
            other => panic!("expected one row, got {other:?}"),
        };
        assert!(source.next_item().unwrap().is_none());
        let mut modes = vec![Write::default()];
        if let (Ok(stage), Ok(stage_url)) = (
            std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
            std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
        ) {
            modes.push(Write {
                stage: Some(stage),
                stage_url: Some(stage_url),
                ..Write::default()
            });
        }
        for mode in &modes {
            let mut output =
                DbWriter::start("snowflake://", &table, mode.clone(), "round-trip test");
            output.begin(source.schema()).unwrap();
            output.write(row.clone()).unwrap();
            output.commit().unwrap();
            for (index, value) in [(9, "not json"), (10, "[1]"), (11, "{}"), (8, "not hex")] {
                let mut bad = row.clone();
                bad.values[index] = Value::Text(value.into());
                let mut output =
                    DbWriter::start("snowflake://", &table, mode.clone(), "bad type test");
                output.begin(source.schema()).unwrap();
                output.write(bad).unwrap();
                assert!(
                    output.commit().is_err(),
                    "invalid value accepted for column {index}"
                );
            }
        }
        let verify = format!(
            r#"SELECT COUNT(*) FROM {table} WHERE
            N=12345678901234567890123456789012345678 AND D=12345678901234567890123456789.123456789
            AND DAY='2026-12-19'::DATE AND TM='12:34:56.123456789'::TIME
            AND NTZ='2026-12-19 12:34:56.123456789'::TIMESTAMP_NTZ
            AND LTZ='2026-12-19 12:34:56.123456789 +09:00'::TIMESTAMP_LTZ
            AND TZ='2026-12-19 12:34:56.123456789 +09:00'::TIMESTAMP_TZ
            AND FLAG AND BIN=TO_BINARY('00ABFF','HEX') AND V:x::STRING='日本語'
            AND V:n::NUMBER(30,0)=123456789012345678901234567890
            AND O:k::STRING='中文' AND A[0]::STRING='한글' AND A[1]::NUMBER=7
            AND IS_NULL_VALUE(A[2]) AND TXT='日本語中文한글' AND EMPTY_TEXT='' AND MISSING IS NULL"#
        );
        assert_eq!(
            rt.block_on(session.query_i64(&verify)).unwrap(),
            modes.len() as i64
        );
        assert_eq!(
            rt.block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table}")))
                .unwrap(),
            modes.len() as i64
        );
    }

    #[test]
    fn live_snowflake_query_preserves_values_and_empty_results() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let query = "SELECT 123456789012345678901234567890::NUMBER(30,0) AS N, \
            12.30::NUMBER(10,2) AS D, '日本語'::VARCHAR AS T, \
            ''::VARCHAR AS EMPTY_TEXT, NULL::VARCHAR AS MISSING, \
            TRUE AS FLAG, TO_DATE('2026-12-19') AS DAY";
        let mut source = open_source("snowflake://", Some(query), None, None).unwrap();
        assert_eq!(
            source.schema().names().collect::<Vec<_>>(),
            ["N", "D", "T", "EMPTY_TEXT", "MISSING", "FLAG", "DAY"]
        );
        let Some(Item::Row(row)) = source.next_item().unwrap() else {
            panic!("missing row")
        };
        assert_eq!(
            row.values,
            vec![
                Value::Decimal("123456789012345678901234567890".into()),
                Value::Decimal("12.30".into()),
                Value::Text("日本語".into()),
                Value::Text("".into()),
                Value::Null,
                Value::Bool(true),
                Value::Text("2026-12-19".into()),
            ]
        );
        assert!(source.next_item().unwrap().is_none());
        let mut empty = open_source(
            "snowflake://",
            Some("SELECT 1 AS N WHERE FALSE"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(empty.schema().names().collect::<Vec<_>>(), ["N"]);
        assert!(empty.next_item().unwrap().is_none());
    }
}

#[cfg(test)]
mod integer_bound_tests {
    use super::{fixed_char_compatible, integer_bounds, strict_input_compatible};
    use hoppin_core::data::Value;
    use hoppin_core::date::Date;
    use hoppin_core::sql::{ColumnType, Dialect};

    #[test]
    fn atomic_fixed_char_requires_exact_width_without_trailing_space() {
        assert!(fixed_char_compatible(&Value::Null, 2));
        assert!(fixed_char_compatible(&Value::Text("東京".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東 ".into()), 2));
        assert!(!fixed_char_compatible(&Value::Text("東京都".into()), 2));
        assert!(!fixed_char_compatible(&Value::Int(12), 2));
    }

    #[test]
    fn atomic_typed_values_require_compatible_families() {
        let date = Value::Date(Date::new(2026, 12, 20).unwrap());
        for numeric in [
            ColumnType::Integer,
            ColumnType::Decimal {
                precision: None,
                scale: None,
            },
            ColumnType::Float,
        ] {
            assert!(!strict_input_compatible(numeric, &date));
            assert!(!strict_input_compatible(numeric, &Value::Bool(true)));
            assert!(strict_input_compatible(numeric, &Value::Int(1)));
            assert!(strict_input_compatible(numeric, &Value::Text("1".into())));
            assert!(strict_input_compatible(numeric, &Value::Null));
        }
        for temporal in [ColumnType::Date, ColumnType::Timestamp] {
            assert!(!strict_input_compatible(temporal, &Value::Int(20261220)));
            assert!(!strict_input_compatible(temporal, &Value::Bool(true)));
            assert!(strict_input_compatible(temporal, &date));
            assert!(strict_input_compatible(
                temporal,
                &Value::Text("2026-12-20".into())
            ));
            assert!(strict_input_compatible(temporal, &Value::Null));
        }
    }

    #[test]
    fn atomic_integer_bounds_cover_signed_unsigned_and_sqlite_affinity() {
        assert_eq!(
            integer_bounds(Dialect::Postgres, "smallint"),
            Some((-32768, 32767))
        );
        assert_eq!(
            integer_bounds(Dialect::Postgres, "integer"),
            Some((i32::MIN as i128, i32::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::Postgres, "bigint"),
            Some((i64::MIN as i128, i64::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "tinyint unsigned"),
            Some((0, 255))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "mediumint(8) unsigned"),
            Some((0, 16_777_215))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "int unsigned"),
            Some((0, u32::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::MySql, "bigint unsigned"),
            Some((0, u64::MAX as i128))
        );
        assert_eq!(
            integer_bounds(Dialect::Sqlite, "SMALLINT"),
            Some((i64::MIN as i128, i64::MAX as i128))
        );
        assert_eq!(integer_bounds(Dialect::MySql, "unknown"), None);
    }
}
