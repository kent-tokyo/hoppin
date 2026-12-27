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
mod totals;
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
#[path = "../tests/unit/snowflake_incremental_tests.rs"]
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
#[path = "../tests/unit/db_step_load_id_tests.rs"]
mod load_id_tests;

#[cfg(test)]
#[path = "../tests/unit/db_step_snowflake_input_tests.rs"]
mod snowflake_input_tests;

#[cfg(test)]
#[path = "../tests/unit/db_step_integer_bound_tests.rs"]
mod integer_bound_tests;
