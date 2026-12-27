//! `hoppin db`: PostgreSQL / MySQL / MariaDB.

use std::io::{self, BufWriter, Write};

use hoppin_core::data::{DataError, Location, RecordSink, Row, Schema};
use hoppin_core::output::OutputFile;
use hoppin_db::{Db, Level, redact_url};

pub const HELP: &str = "\
hoppin db: PostgreSQL / MySQL / MariaDB / SQL Server / Oracle / SQLite

Usage:
  hoppin db check  [--url URL] [--table NAME]
  hoppin db export [--url URL] (--table NAME | --query SQL) [-o FILE] [--bom]
  hoppin db load   [--url URL] [--mode replace|append] ... <files...>
                   (see `hoppin db load --help`)
  hoppin db copy   --from URL (--table NAME | --query SQL) --to URL ...
                   (see `hoppin db copy --help`)

URL (or the HOPPIN_DB_URL environment variable, which keeps the password
out of your shell history):
  postgres://user:password@host:5432/database
  sqlserver://user:password@host:1433/database[?trust_server_certificate=true]
  oracle://user:password@host:1521/service_name
  mysql://user:password@host:3306/database
  mariadb://user:password@host:3306/database
  sqlite://file.db
  snowflake:// or snowflake://NAME   (export only; the account and the
                                     credentials come from HOPPIN_SNOWFLAKE_*)

check   connects and reports settings that lose or confuse Japanese, Chinese
        and Korean text: non-UTF-8 database encodings, MySQL utf8mb3 columns
        (no 𠮷 or emoji), loose collations (ハ = パ), non-InnoDB tables.
        Exits with 1 if anything would make a load fail or lose data.
export  writes a table or query as UTF-8 CSV (standard output by default).
        --bom adds a byte order mark so Excel opens it as UTF-8.
load    loads CSV files: period replace (same options as `hoppin replace`)
        or append, in one transaction with checks and load history.
copy    copies a table or query to another database (--create makes the
        table), optionally by key (--mode upsert) and incrementally.
";

#[derive(Default)]
struct Args {
    url: Option<String>,
    table: Option<String>,
    query: Option<String>,
    output: Option<String>,
    bom: bool,
}

fn parse(raw: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--url" => a.url = Some(val(arg)?),
            "--table" => a.table = Some(val(arg)?),
            "--query" => a.query = Some(val(arg)?),
            "-o" | "--output" => a.output = Some(val(arg)?),
            "--bom" => a.bom = true,
            s => return Err(format!("unknown argument {s}")),
        }
    }
    Ok(Some(a))
}

fn url(a: &Args) -> Result<String, String> {
    a.url
        .clone()
        .or_else(|| {
            std::env::var("HOPPIN_DB_URL")
                .ok()
                .filter(|u| !u.is_empty())
        })
        .ok_or_else(|| "give --url or set HOPPIN_DB_URL".to_string())
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

/// Runs `hoppin db ...`; returns the exit code.
pub fn run(raw: &[String]) -> Result<u8, String> {
    let (cmd, rest) = match raw.split_first() {
        Some((c, rest)) => (c.as_str(), rest),
        None => {
            print!("{HELP}");
            return Ok(0);
        }
    };
    if cmd == "load" {
        return crate::db_load::run(rest);
    }
    if cmd == "copy" {
        return crate::db_copy::run(rest);
    }
    let Some(a) = parse(rest)? else {
        print!("{HELP}");
        return Ok(0);
    };
    match cmd {
        "check" => check(&a),
        "export" => export(&a),
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            Ok(0)
        }
        other => Err(format!(
            "unknown db command {other} (check, export, load, copy)"
        )),
    }
}

async fn connect(url: &str) -> Result<Db, String> {
    Db::connect(url)
        .await
        .map_err(|e| format!("cannot connect to {}: {e}", redact_url(url)))
}

fn check(a: &Args) -> Result<u8, String> {
    let url = url(a)?;
    runtime()?.block_on(async {
        let mut db = connect(&url).await?;
        let findings = db
            .check(a.table.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        for f in &findings {
            println!("{f}");
        }
        Ok(u8::from(findings.iter().any(|f| f.level == Level::Error)))
    })
}

fn export(a: &Args) -> Result<u8, String> {
    let url = url(a)?;
    // A file output replaces its target only after the whole export worked.
    let mut out = match &a.output {
        Some(p) => Out::File(OutputFile::create(p).map_err(|e| format!("{p}: {e}"))?),
        None => Out::Stdout(io::stdout().lock()),
    };
    if a.bom {
        out.write_all(b"\xEF\xBB\xBF").map_err(|e| e.to_string())?;
    }
    let mut sink = CsvSink {
        out: csv::Writer::from_writer(BufWriter::new(out)),
    };
    if a.table.is_some() == a.query.is_some() {
        return Err("give one of --table or --query".to_string());
    }
    runtime()?
        .block_on(async {
            if hoppin_snowflake::is_url(&url) {
                return export_snowflake(&url, a, &mut sink).await;
            }
            let mut db = connect(&url).await?;
            let sql = match (&a.table, &a.query) {
                (Some(t), _) => db.select_all(t),
                (None, q) => q.clone().unwrap_or_default(),
            };
            let report = db
                .copy_query(&sql, &mut sink)
                .await
                .map_err(|e| e.to_string())?;
            Ok(report.rows)
        })
        .and_then(|rows| {
            let out = sink
                .out
                .into_inner()
                .map_err(|e| e.to_string())?
                .into_inner()
                .map_err(|e| e.to_string())?;
            if let (Out::File(f), Some(p)) = (out, &a.output) {
                f.commit().map_err(|e| format!("{p}: {e}"))?;
                eprintln!("{rows} rows");
            }
            Ok(0)
        })
}

/// The SQL that reads what `--table` or `--query` names.
fn snowflake_select(a: &Args) -> String {
    match &a.table {
        Some(t) => format!("SELECT * FROM {}", hoppin_snowflake::replace::quote_name(t)),
        None => a.query.clone().unwrap_or_default(),
    }
}

async fn export_snowflake(url: &str, a: &Args, sink: &mut CsvSink) -> Result<u64, String> {
    let config = hoppin_snowflake::SnowflakeConfig::from_url(url).map_err(|e| e.to_string())?;
    let mut session = hoppin_snowflake::connect(&config)
        .await
        .map_err(|e| e.to_string())?;
    session
        .copy_query(&snowflake_select(a), sink)
        .await
        .map_err(|e| e.to_string())
}

enum Out {
    File(OutputFile),
    Stdout(io::StdoutLock<'static>),
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Out::File(f) => f.write(buf),
            Out::Stdout(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Out::File(f) => f.flush(),
            Out::Stdout(s) => s.flush(),
        }
    }
}

/// UTF-8 CSV with a header row; NULL is an empty field.
struct CsvSink {
    out: csv::Writer<BufWriter<Out>>,
}

fn io_err(e: impl std::fmt::Display) -> DataError {
    DataError::new(Location::default(), e.to_string())
}

impl RecordSink for CsvSink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.out.write_record(schema.names()).map_err(io_err)
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.out
            .write_record(row.values.iter().map(|v| v.to_string()))
            .map_err(io_err)?;
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.out.flush().map_err(io_err)
    }
}
