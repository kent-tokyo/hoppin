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

use hoppin_core::data::DataType;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use sqlx::sqlite::SqliteConnectOptions;

use crate::DbError;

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

    /// Calls `row` for every row of `sql` with each value's text (as
    /// `sqlite3_column_text` gives it) and storage class: INTEGER is
    /// [`DataType::Integer`], REAL [`DataType::Decimal`], anything else
    /// [`DataType::String`]. `Ok(false)`: the statement can't be run this
    /// way (several statements, a column count other than `columns`) and
    /// nothing was read.
    pub(crate) fn for_each_row(
        &self,
        sql: &str,
        columns: usize,
        mut row: impl FnMut(Vec<Option<Vec<u8>>>, Vec<DataType>) -> Result<(), DbError>,
    ) -> Result<bool, DbError> {
        let Ok(mut stmt) = self.conn.prepare(sql) else {
            return Ok(false);
        };
        if stmt.column_count() != columns || !stmt.readonly() {
            return Ok(false);
        }
        // SQLite's text of a REAL (`%!.17g` with its round-trip rules).
        let mut real_text = self.conn.prepare("SELECT CAST(?1 AS TEXT)").map_err(err)?;
        let mut rows = stmt.raw_query();
        while let Some(r) = rows.next().map_err(err)? {
            let mut texts = Vec::with_capacity(columns);
            let mut seen = Vec::with_capacity(columns);
            for i in 0..columns {
                let (text, ty) = match r.get_ref(i).map_err(err)? {
                    ValueRef::Null => (None, DataType::String),
                    ValueRef::Integer(n) => (Some(n.to_string().into_bytes()), DataType::Integer),
                    ValueRef::Real(f) => {
                        let t: String = real_text.query_row([f], |r| r.get(0)).map_err(err)?;
                        (
                            Some(t.into_bytes()),
                            DataType::Decimal {
                                precision: 38,
                                scale: 0,
                            },
                        )
                    }
                    ValueRef::Text(b) | ValueRef::Blob(b) => (Some(b.to_vec()), DataType::String),
                };
                texts.push(text);
                seen.push(ty);
            }
            row(texts, seen)?;
        }
        Ok(true)
    }
}

fn err(e: rusqlite::Error) -> DbError {
    DbError(e.to_string())
}
