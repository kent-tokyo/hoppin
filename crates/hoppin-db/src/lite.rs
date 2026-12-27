//! Reading a SQLite file without the async driver.
//!
//! sqlx runs SQLite on a worker thread and hands every row over a channel,
//! which costs a thread wake-up per row (1M rows: ~800,000 context
//! switches, 11 s). Reading the file directly on the caller's thread takes
//! a fraction of that. Values come out as the same text the driver gives
//! (SQLite's own conversion), so results don't change.

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use hoppin_core::data::{DataType, Value};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{AssertSqlSafe, Row as _};

use crate::{DbError, value};

/// For each of `columns`, whether `table` declares it with a type affinity, so
/// that a whole number and its text are stored as the same value. All `false`
/// when the table's columns cannot be read.
pub(crate) async fn takes_numbers(
    c: &mut SqliteConnection,
    table: &str,
    columns: &[String],
) -> Vec<bool> {
    let sql = format!("PRAGMA table_info({table})");
    let rows = sqlx::query(AssertSqlSafe(sql))
        .fetch_all(c)
        .await
        .unwrap_or_default();
    let declared: Vec<(String, String)> = rows
        .iter()
        .filter_map(|r| Some((r.try_get("name").ok()?, r.try_get("type").ok()?)))
        .collect();
    columns
        .iter()
        .map(|column| {
            declared
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(column))
                .is_some_and(|(_, ty)| has_affinity(ty))
        })
        .collect()
}

/// SQLite's rule for a declared type: everything but no type and `BLOB` has
/// an affinity that reads `5` and `'5'` alike.
pub(crate) fn has_affinity(declared: &str) -> bool {
    let t = declared.to_ascii_uppercase();
    ["INT", "CHAR", "CLOB", "TEXT"]
        .iter()
        .any(|k| t.contains(k))
        || !(t.is_empty() || t.contains("BLOB"))
}

/// The file a `sqlite:` URL opens; `None` for an in-memory database (a
/// second connection would see another one) or a URL sqlx can't read.
pub(crate) fn file_of(url: &str) -> Option<PathBuf> {
    let lower = url.to_ascii_lowercase();
    if lower.contains(":memory:") || lower.contains("mode=memory") {
        return None;
    }
    let options = SqliteConnectOptions::from_str(url).ok()?;
    let path = options.get_filename().to_path_buf();
    path.is_file().then_some(path)
}

/// A query on its own read-only connection.
pub(crate) struct Reader {
    conn: Connection,
}

impl Reader {
    /// `None` when the file can't be opened this way; the caller then reads
    /// through sqlx.
    pub(crate) fn open(path: &PathBuf) -> Option<Reader> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags).ok()?;
        // As sqlx: wait for a writer instead of failing at once.
        conn.busy_timeout(Duration::from_secs(5)).ok()?;
        Some(Reader { conn })
    }

    /// Calls `row` for every row of `sql` with its values, converted as the
    /// text the driver gives (`sqlite3_column_text`) would be to the column's
    /// type in `types`; a column typed [`DataType::String`] takes each
    /// value's storage class instead (INTEGER, REAL as a decimal).
    /// `Ok(false)`: the statement can't be run this way (several statements,
    /// a column count other than `types`) and nothing was read.
    pub(crate) fn for_each_row(
        &self,
        sql: &str,
        types: &[DataType],
        mut row: impl FnMut(Vec<Value>) -> Result<(), DbError>,
    ) -> Result<bool, DbError> {
        let Ok(mut stmt) = self.conn.prepare(sql) else {
            return Ok(false);
        };
        if stmt.column_count() != types.len() || !stmt.readonly() {
            return Ok(false);
        }
        // SQLite's text of a REAL (`%!.17g` with its round-trip rules).
        let mut real_text = self.conn.prepare("SELECT CAST(?1 AS TEXT)").map_err(err)?;
        let mut rows = stmt.raw_query();
        while let Some(r) = rows.next().map_err(err)? {
            let mut values = Vec::with_capacity(types.len());
            for (i, &declared) in types.iter().enumerate() {
                let column = |seen: DataType| match declared {
                    DataType::String => seen,
                    ty => ty,
                };
                values.push(match r.get_ref(i).map_err(err)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => match column(DataType::Integer) {
                        // No need to write the number and read it back.
                        DataType::Integer => Value::Int(n),
                        ty => value::from_text(ty, Some(n.to_string().into_bytes())),
                    },
                    ValueRef::Real(f) => {
                        let t: String = real_text.query_row([f], |r| r.get(0)).map_err(err)?;
                        let ty = column(DataType::Decimal {
                            precision: 38,
                            scale: 0,
                        });
                        value::from_text(ty, Some(t.into_bytes()))
                    }
                    ValueRef::Blob(b) => value::hex_text(b),
                    ValueRef::Text(b) => value::from_text(declared, Some(b.to_vec())),
                });
            }
            row(values)?;
        }
        Ok(true)
    }
}

fn err(e: rusqlite::Error) -> DbError {
    DbError(e.to_string())
}
