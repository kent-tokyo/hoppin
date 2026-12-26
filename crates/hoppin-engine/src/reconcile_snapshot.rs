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
#[path = "../tests/unit/reconcile_snapshot_tests.rs"]
mod tests;

/// Disk-backed membership test for composite source and destination keys.
/// Callers must independently validate that key types and database collations
/// are lossless and compatible. Only exact integer and text keys are accepted.
/// No data is deleted from the destination by this index.
pub struct KeyIndex {
    // Keep the connection before the directory so it closes first on Windows.
    connection: rusqlite::Connection,
    _directory: tempfile::TempDir,
    target_phase: bool,
}

impl KeyIndex {
    pub fn create(temp_dir: &Path) -> Result<Self, String> {
        let directory = tempfile::Builder::new()
            .prefix("hoppin-reconcile-keys-")
            .tempdir_in(temp_dir)
            .map_err(|e| format!("cannot create reconciliation key directory: {e}"))?;
        let connection = rusqlite::Connection::open(directory.path().join("keys.sqlite"))
            .map_err(|e| format!("cannot open reconciliation key index: {e}"))?;
        connection.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE; PRAGMA cache_size=-8192; CREATE TABLE source_keys (key BLOB PRIMARY KEY) WITHOUT ROWID; CREATE TABLE target_keys (key BLOB PRIMARY KEY) WITHOUT ROWID; BEGIN;")
            .map_err(|e| format!("cannot initialize reconciliation key index: {e}"))?;
        Ok(Self {
            connection,
            _directory: directory,
            target_phase: false,
        })
    }

    /// Record one transformed source key. Duplicate keys abort reconciliation.
    pub fn source_key(&mut self, values: &[hoppin_core::data::Value]) -> Result<(), String> {
        if self.target_phase {
            return Err("source key recorded after target scan began".into());
        }
        let key = key_bytes(values)?;
        self.connection
            .prepare("INSERT INTO source_keys VALUES (?1)")
            .and_then(|mut statement| statement.execute([&key]))
            .map_err(|error| key_error(error, "source"))?;
        Ok(())
    }

    /// End source insertion before scanning the destination snapshot.
    pub fn begin_target(&mut self) -> Result<(), String> {
        if self.target_phase {
            return Err("target scan already began".into());
        }
        self.connection
            .execute_batch("COMMIT; BEGIN;")
            .map_err(|e| format!("cannot finish source key index: {e}"))?;
        self.target_phase = true;
        Ok(())
    }

    /// Return true if this target key is absent from the captured source.
    /// Duplicate target keys abort rather than being counted twice.
    pub fn target_missing(&mut self, values: &[hoppin_core::data::Value]) -> Result<bool, String> {
        if !self.target_phase {
            return Err("target scan has not begun".into());
        }
        let key = key_bytes(values)?;
        self.connection
            .prepare("INSERT INTO target_keys VALUES (?1)")
            .and_then(|mut statement| statement.execute([&key]))
            .map_err(|error| key_error(error, "target"))?;
        self.connection
            .prepare("SELECT NOT EXISTS(SELECT 1 FROM source_keys WHERE key = ?1)")
            .and_then(|mut statement| statement.query_row([&key], |row| row.get(0)))
            .map_err(|e| format!("cannot compare reconciliation keys: {e}"))
    }
}

fn key_error(error: rusqlite::Error, side: &str) -> String {
    if matches!(&error, rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation)
    {
        format!("duplicate {side} reconciliation key")
    } else {
        format!("cannot store {side} reconciliation key: {error}")
    }
}

fn key_bytes(values: &[hoppin_core::data::Value]) -> Result<Vec<u8>, String> {
    use hoppin_core::data::Value;
    if values.is_empty()
        || values
            .iter()
            .any(|v| !matches!(v, Value::Int(_) | Value::Text(_)))
    {
        return Err(
            "reconciliation keys must be nonempty tuples of non-NULL integer or text values".into(),
        );
    }
    if u32::try_from(values.len()).is_err()
        || values
            .iter()
            .any(|v| matches!(v, Value::Text(text) if u32::try_from(text.len()).is_err()))
    {
        return Err("reconciliation key exceeds the supported size".into());
    }
    let mut out = Vec::new();
    crate::spill::encode(
        &Row {
            row: 0,
            values: values.to_vec(),
        },
        &mut out,
    );
    Ok(out)
}

#[cfg(test)]
#[path = "../tests/unit/reconcile_snapshot_key_tests.rs"]
mod key_tests;
