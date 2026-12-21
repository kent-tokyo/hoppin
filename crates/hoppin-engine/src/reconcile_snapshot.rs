//! Capture a fixed row stream before reconciling it with an output database.
//!
//! The caller must provide a source whose rows represent a single consistent
//! database snapshot. Capturing a paginated sequence of unrelated queries here
//! does not make it consistent. This module only freezes and verifies the
//! supplied stream; it does not choose a snapshot or reconcile any output.

use std::io;
use std::path::Path;

use hoppin_core::data::{Item, RecordSource, Row, Schema};

use crate::spill::{DurableRowsInfo, DurableRowsWriter, read_durable_rows};

/// A private on-disk copy whose complete contents were validated on capture.
/// It is deleted when dropped. An unclean process termination may leave the
/// private temporary directory behind.
pub struct Snapshot {
    directory: tempfile::TempDir,
    info: DurableRowsInfo,
}

impl Snapshot {
    /// Read the entire source before returning. A rejected row or source error
    /// fails the capture; no partially captured snapshot is returned.
    pub fn capture(source: &mut dyn RecordSource, temp_dir: &Path) -> Result<Self, String> {
        let directory = tempfile::Builder::new()
            .prefix("hoppin-reconcile-")
            .tempdir_in(temp_dir)
            .map_err(|e| format!("cannot create reconciliation directory: {e}"))?;
        let path = directory.path().join("rows");
        let mut writer = DurableRowsWriter::create(&path, source.schema())
            .map_err(|e| format!("cannot create reconciliation snapshot: {e}"))?;
        while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
            match item {
                Item::Row(row) => writer
                    .write_row(&row)
                    .map_err(|e| format!("cannot write reconciliation snapshot: {e}"))?,
                Item::Rejected(rejected) => {
                    return Err(format!(
                        "reconciliation input rejected a row: {}",
                        rejected.reason
                    ));
                }
            }
        }
        writer
            .finish()
            .map_err(|e| format!("cannot finish reconciliation snapshot: {e}"))?;
        let info = read_durable_rows(&path, |_| Ok(()))
            .map_err(|e| format!("cannot validate reconciliation snapshot: {e}"))?;
        Ok(Self { directory, info })
    }

    pub fn schema(&self) -> &Schema {
        &self.info.schema
    }

    pub fn rows(&self) -> u64 {
        self.info.rows
    }

    /// Validate and visit every row. A caller writing an output must keep all
    /// callback writes inside one uncommitted transaction and roll it back if
    /// this method returns an error, including file changes during the visit.
    pub fn visit(&self, accept: impl FnMut(Row) -> io::Result<()>) -> io::Result<()> {
        let info = read_durable_rows(&self.directory.path().join("rows"), accept)?;
        if info != self.info {
            return Err(io::Error::other("reconciliation snapshot changed"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::{DataError, DataType, Field, Location, Rejected, Value};

    struct Source {
        schema: Schema,
        items: std::vec::IntoIter<Item>,
    }

    impl RecordSource for Source {
        fn schema(&self) -> &Schema {
            &self.schema
        }
        fn next_item(&mut self) -> Result<Option<Item>, DataError> {
            Ok(self.items.next())
        }
        fn name(&self) -> String {
            "test".into()
        }
    }

    fn source(items: Vec<Item>) -> Source {
        Source {
            schema: Schema::new(vec![Field::new("value", DataType::String)]),
            items: items.into_iter(),
        }
    }

    #[test]
    fn preserves_types_and_detects_corruption_before_visiting() {
        let dir = tempfile::tempdir().unwrap();
        let items = vec![
            Item::Row(Row {
                row: 1,
                values: vec![Value::Null],
            }),
            Item::Row(Row {
                row: 2,
                values: vec![Value::Text("東京\n,\"".into())],
            }),
        ];
        let snapshot = Snapshot::capture(&mut source(items.clone()), dir.path()).unwrap();
        assert_eq!(snapshot.rows(), 2);
        let mut found = Vec::new();
        snapshot
            .visit(|row| {
                found.push(Item::Row(row));
                Ok(())
            })
            .unwrap();
        assert_eq!(found, items);
        let path = snapshot.directory.path().join("rows");
        let mut data = std::fs::read(&path).unwrap();
        *data.last_mut().unwrap() ^= 1;
        std::fs::write(path, data).unwrap();
        let mut visited = 0;
        assert!(
            snapshot
                .visit(|_| {
                    visited += 1;
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(visited, 0);
        drop(snapshot);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    struct UpdateOnFirst {
        source: Box<dyn RecordSource>,
        url: String,
        updated: bool,
        update: String,
    }
    impl RecordSource for UpdateOnFirst {
        fn schema(&self) -> &Schema {
            self.source.schema()
        }
        fn name(&self) -> String {
            self.source.name()
        }
        fn next_item(&mut self) -> Result<Option<Item>, DataError> {
            let item = self.source.next_item()?;
            if item.is_some() && !self.updated {
                crate::db_step::runtime().unwrap().block_on(async {
                    let mut db = crate::db_step::connect(&self.url).await.unwrap();
                    db.execute(&self.update).await.unwrap();
                });
                self.updated = true;
            }
            Ok(item)
        }
    }

    #[test]
    fn sqlite_statement_snapshot_does_not_mix_concurrent_updates() {
        let dir = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("source.sqlite").display()
        );
        let sql = |statement: &str| {
            crate::db_step::runtime().unwrap().block_on(async {
                let mut db = crate::db_step::connect(&url).await.unwrap();
                db.execute(statement).await.unwrap();
            });
        };
        sql("PRAGMA journal_mode=WAL");
        sql("CREATE TABLE source (id INTEGER PRIMARY KEY, value TEXT NOT NULL)");
        sql(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x < 5000) INSERT INTO source SELECT x, 'old' FROM n",
        );
        let source = crate::db_step::open_source(
            &url,
            Some("SELECT id, value FROM source ORDER BY id"),
            None,
            None,
        )
        .unwrap();
        let mut source = UpdateOnFirst {
            source,
            url: url.clone(),
            updated: false,
            update: "UPDATE source SET value = 'new'".into(),
        };
        let snapshot = Snapshot::capture(&mut source, dir.path()).unwrap();
        assert!(source.updated);
        assert_eq!(snapshot.rows(), 5000);
        let mut count = 0;
        snapshot
            .visit(|row| {
                assert_eq!(row.values[1], Value::Text("old".into()));
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 5000);
        let mut fresh = crate::db_step::open_source(
            &url,
            Some("SELECT value FROM source WHERE id = 5000"),
            None,
            None,
        )
        .unwrap();
        let Some(Item::Row(row)) = fresh.next_item().unwrap() else {
            panic!("missing updated row")
        };
        assert_eq!(row.values[0], Value::Text("new".into()));
    }

    #[test]
    fn postgres_statement_snapshot_does_not_mix_concurrent_updates() {
        let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
            eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let table = format!("hoppin_snap_{}_{:x}", std::process::id(), fastrand::u32(..));
        let sql = |statement: &str| {
            crate::db_step::runtime().unwrap().block_on(async {
                let mut db = crate::db_step::connect(&url).await.unwrap();
                db.execute(statement).await.unwrap();
            });
        };
        sql(&format!(
            "CREATE TABLE {table} (id INTEGER PRIMARY KEY, value TEXT NOT NULL)"
        ));
        sql(&format!(
            "INSERT INTO {table} SELECT generate_series(1, 5000), 'old'"
        ));
        let source = crate::db_step::open_source(
            &url,
            Some(&format!("SELECT id, value FROM {table} ORDER BY id")),
            None,
            None,
        )
        .unwrap();
        let mut source = UpdateOnFirst {
            source,
            url: url.clone(),
            updated: false,
            update: format!("UPDATE {table} SET value = 'new'"),
        };
        let snapshot = Snapshot::capture(&mut source, dir.path()).unwrap();
        assert!(source.updated);
        assert_eq!(snapshot.rows(), 5000);
        let mut count = 0;
        snapshot
            .visit(|row| {
                assert_eq!(row.values[1], Value::Text("old".into()));
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 5000);
        let mut fresh = crate::db_step::open_source(
            &url,
            Some(&format!("SELECT value FROM {table} WHERE id = 5000")),
            None,
            None,
        )
        .unwrap();
        let Some(Item::Row(row)) = fresh.next_item().unwrap() else {
            panic!("missing updated row")
        };
        assert_eq!(row.values[0], Value::Text("new".into()));
        drop(fresh);
        drop(source);
        sql(&format!("DROP TABLE {table}"));
    }

    #[test]
    fn mysql_statement_snapshot_does_not_mix_concurrent_updates() {
        let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
            eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let table = format!("hoppin_snap_{}_{:x}", std::process::id(), fastrand::u32(..));
        let sql = |statement: &str| {
            crate::db_step::runtime().unwrap().block_on(async {
                let mut db = crate::db_step::connect(&url).await.unwrap();
                db.execute(statement).await.unwrap();
            });
        };
        sql(&format!(
            "CREATE TABLE {table} (id INTEGER PRIMARY KEY, value TEXT NOT NULL) ENGINE=InnoDB"
        ));
        for begin in (1..=5000).step_by(500) {
            let values = (begin..begin + 500)
                .map(|id| format!("({id}, 'old')"))
                .collect::<Vec<_>>()
                .join(",");
            sql(&format!("INSERT INTO {table} VALUES {values}"));
        }
        let source = crate::db_step::open_source(
            &url,
            Some(&format!("SELECT id, value FROM {table} ORDER BY id")),
            None,
            None,
        )
        .unwrap();
        let mut source = UpdateOnFirst {
            source,
            url: url.clone(),
            updated: false,
            update: format!("UPDATE {table} SET value = 'new'"),
        };
        let snapshot = Snapshot::capture(&mut source, dir.path()).unwrap();
        assert!(source.updated);
        assert_eq!(snapshot.rows(), 5000);
        let mut count = 0;
        snapshot
            .visit(|row| {
                assert_eq!(row.values[1], Value::Text("old".into()));
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, 5000);
        let mut fresh = crate::db_step::open_source(
            &url,
            Some(&format!("SELECT value FROM {table} WHERE id = 5000")),
            None,
            None,
        )
        .unwrap();
        let Some(Item::Row(row)) = fresh.next_item().unwrap() else {
            panic!("missing updated row")
        };
        assert_eq!(row.values[0], Value::Text("new".into()));
        drop(fresh);
        drop(source);
        sql(&format!("DROP TABLE {table}"));
    }

    #[test]
    fn rejected_input_removes_partial_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let items = vec![
            Item::Row(Row {
                row: 1,
                values: vec![Value::Text("ok".into())],
            }),
            Item::Rejected(Rejected {
                location: Location::default(),
                reason: "bad row".into(),
                raw: vec![],
            }),
        ];
        assert!(
            Snapshot::capture(&mut source(items), dir.path())
                .err()
                .unwrap()
                .contains("bad row")
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
