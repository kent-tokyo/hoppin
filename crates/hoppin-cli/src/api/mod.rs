//! The library: a small, deliberate selection of what the component crates
//! offer. Everything reachable from here is a promise to users, so add single
//! items, never a whole crate.

mod error;
pub use error::Error;

/// Values, columns and rows, shared by every reader and writer.
pub mod data {
    pub use hoppin_core::data::{
        DataError, DataType, Field, Item, Location, RecordSink, RecordSource, Rejected, Row,
        Schema, Value,
    };
    pub use hoppin_core::date::{Date, Timestamp};
}

/// CSV and TSV files in Unicode and legacy encodings (feature `csv`).
///
/// The encoding, the delimiter and the header are detected unless
/// [`CsvOptions`](csv::CsvOptions) gives them. A row that cannot be read
/// comes back as [`Row::Bad`](csv::Row::Bad) and does not stop the file.
///
/// ```no_run
/// use hoppin::csv::{CsvOptions, CsvReader, Row};
///
/// for row in CsvReader::open("sales.csv", CsvOptions::default())? {
///     match row? {
///         Row::Good(record) => println!("{:?}", record.fields),
///         Row::Bad(bad) => eprintln!("line {}: {}", bad.line, bad.reason),
///     }
/// }
/// # Ok::<(), std::io::Error>(())
/// ```
#[cfg(feature = "csv")]
pub mod csv {
    pub use hoppin_core::locale::ValueFormat;
    pub use hoppin_csv::write::ConvertOptions;
    pub use hoppin_csv::{
        BadReason, BadRow, CsvOptions, CsvReader, CsvSink, CsvSource, HeaderMode, Inspection,
        Record, Row, inspect,
    };
    pub use hoppin_encoding::{LangHint, TextEncoding};
}

/// Excel workbooks, including old, encrypted and disguised ones (feature
/// `excel`).
///
/// ```no_run
/// use hoppin::excel::{ExcelOptions, ExcelReader, SheetRef};
///
/// let options = ExcelOptions {
///     sheet: Some(SheetRef::Name("Detail".into())),
///     ..ExcelOptions::default()
/// };
/// let reader = ExcelReader::open("report.xlsx", options)?;
/// println!("{:?}", reader.headers());
/// for row in reader {
///     println!("{:?}", row?.cells);
/// }
/// # Ok::<(), hoppin::excel::ExcelError>(())
/// ```
#[cfg(feature = "excel")]
pub mod excel {
    pub use hoppin_encoding::LangHint;
    pub use hoppin_excel::{
        Cell, CellRange, ExcelError, ExcelInspection, ExcelOptions, ExcelReader, ExcelSource,
        FileFormat, HeaderRow, MergedCells, Password, Row, SheetInfo, SheetRef, SheetSelection,
        XlsxOptions, XlsxSink, inspect,
    };
}

/// PostgreSQL, MySQL, MariaDB, SQL Server, Oracle and SQLite (feature `db`).
///
/// [`Db`](db::Db) is asynchronous and needs a Tokio runtime.
/// [`Db::copy_query`](db::Db::copy_query) streams a query into any
/// [`RecordSink`](data::RecordSink), such as `csv::CsvSink`.
///
/// ```no_run
/// # async fn example() -> Result<(), hoppin::db::DbError> {
/// let mut db = hoppin::db::Db::connect("sqlite:shop.db").await?;
/// let rows = db.query_text("SELECT code, name FROM items").await?;
/// println!("{} items", rows.len());
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "db")]
pub mod db {
    pub use hoppin_core::sql::Dialect;
    pub use hoppin_db::{CopyReport, Db, DbError, redact_url};
}

#[cfg(feature = "hop")]
pub mod hop;
#[cfg(feature = "pipeline")]
pub mod pipeline;
#[cfg(feature = "pipeline")]
pub mod workflow;
