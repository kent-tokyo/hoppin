//! Oracle Database (12.2 or later) through Oracle's pure Rust driver
//! `oracledb` (no Oracle Client libraries needed).
//!
//! URL: `oracle://user:password@host:1521/service_name`.
//!
//! Oracle commits nothing on its own and has no `BEGIN`: outside a
//! transaction opened with [`ORACLE_BEGIN`] each statement is committed
//! (as on the other databases); inside one, only `COMMIT` / `ROLLBACK`
//! end it. Sessions use ISO date formats and `.` as the decimal point, so
//! text values convert the same way as elsewhere.

use hoppin_core::data::Value;
use hoppin_core::sql::ORACLE_BEGIN;
use oracledb::{Config, Connection, OracleTimestamp, Row};

use crate::DbError;

pub(crate) struct OraConn {
    conn: Connection,
    in_tx: bool,
}

impl From<oracledb::Error> for DbError {
    fn from(e: oracledb::Error) -> Self {
        DbError(e.to_string())
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// (user, password, `host:port/service`) of an `oracle://` URL.
pub(crate) fn parts(url: &str) -> Result<(String, String, String), DbError> {
    let rest = url.split_once("://").map(|x| x.1).ok_or_else(|| {
        DbError("expected oracle://user:password@host:1521/service_name".to_string())
    })?;
    let (auth, target) = rest.rsplit_once('@').ok_or_else(|| {
        DbError(
            "no user; for example oracle://scott:${ORACLE_PASSWORD}@db.example:1521/ORCLPDB1"
                .to_string(),
        )
    })?;
    let (user, pass) = auth.split_once(':').unwrap_or((auth, ""));
    let (hostport, service) = target.split_once('/').ok_or_else(|| {
        DbError(format!(
            "no service name; for example oracle://{user}:PASSWORD@{target}/FREEPDB1"
        ))
    })?;
    if service.is_empty() || service.contains('?') {
        return Err(DbError(
            "the service name goes after the host, with no options: oracle://user:password@host:1521/ORCLPDB1"
                .into(),
        ));
    }
    let hostport = if hostport.contains(':') {
        hostport.to_string()
    } else {
        format!("{hostport}:1521")
    };
    Ok((
        decode(user),
        decode(pass),
        format!("{hostport}/{}", decode(service)),
    ))
}

pub(crate) fn connect(url: &str) -> Result<OraConn, DbError> {
    let (user, pass, target) = parts(url)?;
    let config = Config::default()
        .set_credentials(&user, &pass)
        .set_driver_name("hoppin")
        .set_connect_string(&target)?;
    let conn = oracledb::connect(config)?;
    let mut c = OraConn { conn, in_tx: false };
    for s in [
        "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'",
        "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF'",
        "ALTER SESSION SET NLS_NUMERIC_CHARACTERS = '.,'",
    ] {
        c.run(s)?;
    }
    Ok(c)
}

/// The name Oracle stores for `name` (unquoted lower-case names are kept
/// in upper case), as [`hoppin_core::sql::Dialect::quote_ident`] writes it.
pub(crate) fn stored_name(name: &str) -> String {
    let q = hoppin_core::sql::Dialect::Oracle.quote_ident(name);
    q[1..q.len() - 1].replace("\"\"", "\"")
}

impl OraConn {
    pub(crate) fn run(&mut self, sql: &str) -> Result<u64, DbError> {
        let s = sql.trim();
        if s == ORACLE_BEGIN {
            self.conn.commit()?;
            self.in_tx = true;
            return Ok(0);
        }
        match s.to_ascii_uppercase().as_str() {
            "COMMIT" => {
                self.in_tx = false;
                self.conn.commit()?;
                return Ok(0);
            }
            "ROLLBACK" => {
                self.in_tx = false;
                self.conn.rollback()?;
                return Ok(0);
            }
            _ => {}
        }
        let n = self.conn.execute(s, &[])?.rows_affected();
        if !self.in_tx {
            self.conn.commit()?;
        }
        Ok(n)
    }

    /// Every row of `sql`, as text.
    pub(crate) fn query_texts(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, DbError> {
        let mut out = Vec::new();
        self.for_each_row(sql, |r| {
            out.push(r);
            Ok(())
        })?;
        Ok(out)
    }

    pub(crate) fn for_each_row(
        &mut self,
        sql: &str,
        mut f: impl FnMut(Vec<Option<String>>) -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        let cursor = self.conn.query(sql.trim(), &[])?;
        let dates: Vec<bool> = cursor
            .columns()
            .iter()
            .map(|m| m.data_type() == "DATE")
            .collect();
        // NUMBER(14,2) comes back as `1234.5`; other databases (and the
        // source) write `1234.50`, so pad to the declared scale.
        let scales: Vec<usize> = cursor
            .columns()
            .iter()
            .map(|m| {
                if m.data_type().starts_with("NUMBER(") && m.scale() > 0 {
                    m.scale() as usize
                } else {
                    0
                }
            })
            .collect();
        for row in cursor {
            let row = row?;
            let texts = (0..dates.len())
                .map(|i| text(&row, i, dates[i]).map(|t| t.map(|t| pad_scale(t, scales[i]))))
                .collect::<Result<Vec<_>, _>>()?;
            f(texts)?;
        }
        Ok(())
    }

    /// Name and type (`NUMBER(14,2)`, `VARCHAR2`, `DATE`) of each column
    /// of a query's result, without fetching rows.
    pub(crate) fn describe(&mut self, sql: &str) -> Result<Vec<(String, String)>, DbError> {
        let cursor = self
            .conn
            .query(&format!("SELECT * FROM ({}) WHERE 1 = 0", sql.trim()), &[])?;
        Ok(cursor
            .columns()
            .iter()
            .map(|m| (m.name().to_string(), m.data_type()))
            .collect())
    }

    /// Adds `rows` with one array `INSERT` per batch; values go as text and
    /// Oracle converts them to each column's type.
    pub(crate) fn insert_rows(
        &mut self,
        table: &str,
        cols: &str,
        columns: usize,
        rows: &[Vec<Value>],
    ) -> Result<(), DbError> {
        let binds: Vec<String> = (1..=columns).map(|i| format!(":{i}")).collect();
        let sql = format!("INSERT INTO {table} ({cols}) VALUES ({})", binds.join(", "));
        for chunk in rows.chunks(ROWS_PER_INSERT) {
            let texts: Vec<Vec<Option<String>>> = chunk
                .iter()
                .map(|r| r.iter().map(crate::value::to_mysql_text).collect())
                .collect();
            let refs: Vec<Vec<&dyn oracledb::ToDbValue>> = texts
                .iter()
                .map(|r| r.iter().map(|v| v as &dyn oracledb::ToDbValue).collect())
                .collect();
            let slices: Vec<&[&dyn oracledb::ToDbValue]> = refs.iter().map(Vec::as_slice).collect();
            self.conn.execute_batch(&sql, slices.as_slice())?;
        }
        if !self.in_tx {
            self.conn.commit()?;
        }
        Ok(())
    }

    pub(crate) fn version(&self) -> String {
        self.conn
            .version()
            .map(|v| v.to_string())
            .unwrap_or_default()
    }
}

/// `owner = ...` for the session's schema in `all_tab_columns`.
pub(crate) const CURRENT_SCHEMA: &str = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')";

/// A column's declared type from `all_tab_columns`, as other databases
/// spell it: `NUMBER(14,2)`, `VARCHAR2`, `DATE`, `TIMESTAMP(6)`, `FLOAT`.
pub(crate) const DECLARED: &str = "CASE \
    WHEN data_type = 'NUMBER' AND data_precision IS NOT NULL \
      THEN 'NUMBER(' || data_precision || ',' || NVL(data_scale, 0) || ')' \
    WHEN data_type = 'NUMBER' AND data_scale = 0 THEN 'NUMBER(38,0)' \
    WHEN data_type IN ('BINARY_DOUBLE', 'BINARY_FLOAT') THEN 'FLOAT' \
    ELSE data_type END";

/// Rows per array `INSERT`.
pub(crate) const ROWS_PER_INSERT: usize = 10_000;

fn timestamp(t: &OracleTimestamp, date: bool) -> String {
    let day = format!("{:04}-{:02}-{:02}", t.year(), t.month(), t.day());
    if date && t.hour() == 0 && t.minute() == 0 && t.second() == 0 {
        return day;
    }
    let mut s = format!("{day} {:02}:{:02}:{:02}", t.hour(), t.minute(), t.second());
    if t.nanoseconds() != 0 {
        s.push_str(format!(".{:09}", t.nanoseconds()).trim_end_matches('0'));
    }
    s
}

/// `1234.5` with scale 2 is `1234.50`; `.5` is `0.50`.
fn pad_scale(t: String, scale: usize) -> String {
    if scale == 0 || t.contains(['e', 'E']) || t.parse::<f64>().is_err() {
        return t;
    }
    let (sign, digits) = match t.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", t.as_str()),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if frac.len() >= scale {
        return t;
    }
    let int = if int.is_empty() { "0" } else { int };
    format!("{sign}{int}.{frac:0<scale$}")
}

/// A value's text: numbers with their exact digits, `DATE`s as
/// `YYYY-MM-DD` (with the time when there is one), timestamps ISO.
fn text(row: &Row, i: usize, date: bool) -> Result<Option<String>, DbError> {
    if let Ok(v) = row.get::<Option<String>>(i) {
        return Ok(v);
    }
    if let Ok(v) = row.get::<Option<OracleTimestamp>>(i) {
        return Ok(v.map(|t| timestamp(&t, date)));
    }
    if let Ok(v) = row.get::<Option<f64>>(i) {
        return Ok(v.map(|f| f.to_string()));
    }
    if let Ok(v) = row.get::<Option<bool>>(i) {
        return Ok(v.map(|b| b.to_string()));
    }
    if let Ok(v) = row.get::<Option<Vec<u8>>>(i) {
        return Ok(v.map(|b| {
            format!(
                "0x{}",
                b.iter().map(|x| format!("{x:02X}")).collect::<String>()
            )
        }));
    }
    Err(DbError(format!(
        "column {} has a type Hoppin cannot read yet; convert it in the query (TO_CHAR(...))",
        row.columns().get(i).map_or("?", |m| m.name())
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_scale() {
        assert_eq!(pad_scale("1234.5".into(), 2), "1234.50");
        assert_eq!(pad_scale("-5".into(), 2), "-5.00");
        assert_eq!(pad_scale("-.5".into(), 2), "-0.50");
        assert_eq!(pad_scale("0.01".into(), 2), "0.01");
        assert_eq!(pad_scale("7".into(), 0), "7");
        assert_eq!(pad_scale("abc".into(), 2), "abc");
    }

    #[test]
    fn urls() {
        assert_eq!(
            parts("oracle://scott:p%40ss@db.example/ORCLPDB1").unwrap(),
            (
                "scott".into(),
                "p@ss".into(),
                "db.example:1521/ORCLPDB1".into()
            )
        );
        assert!(
            parts("oracle://db.example:1521/X")
                .unwrap_err()
                .0
                .contains("no user")
        );
        assert!(
            parts("oracle://u:p@db.example:1521")
                .unwrap_err()
                .0
                .contains("service")
        );
        assert_eq!(stored_name("sales"), "SALES");
        assert_eq!(stored_name("売上"), "売上");
        assert_eq!(stored_name("Sales"), "Sales");
    }
}
