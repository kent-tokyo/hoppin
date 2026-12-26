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
        // Also how text with an offset is read back into a zoned column.
        "ALTER SESSION SET NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM'",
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
        let zoned = self.zoned_query(sql);
        let (sql, zones) = match &zoned {
            Some((q, z)) => (q.as_str(), z.as_slice()),
            None => (sql.trim(), [].as_slice()),
        };
        let cursor = self.conn.query(sql, &[])?;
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
                .map(|i| {
                    let zone = zones.get(i).copied().flatten();
                    text(&row, i, dates[i]).map(|t| {
                        t.map(|t| match zone {
                            Some(zone) => zone.tidy(&t),
                            None => pad_scale(t, scales[i]),
                        })
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            f(texts)?;
        }
        Ok(())
    }

    /// The names of the result columns of `sql` that carry a time zone.
    pub(crate) fn zoned_columns(&mut self, sql: &str) -> Result<Vec<String>, DbError> {
        Ok(self
            .describe(sql)?
            .into_iter()
            .filter(|(_, ty)| Zone::of(ty).is_some())
            .map(|(name, _)| name)
            .collect())
    }

    /// `sql` rewritten to return its zoned timestamps as text with their
    /// offset, when it has any (the driver converts them to UTC and drops
    /// the offset); `None` to run `sql` as it is.
    fn zoned_query(&mut self, sql: &str) -> Option<(String, Vec<Option<Zone>>)> {
        // A query that cannot be described fails when it runs, with the
        // database's own message.
        let zones: Vec<Option<Zone>> = self
            .describe(sql)
            .ok()?
            .iter()
            .map(|(_, ty)| Zone::of(ty))
            .collect();
        if zones.iter().all(Option::is_none) {
            return None;
        }
        Some((zoned_sql(sql, &zones), zones))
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
        // A `WITH LOCAL TIME ZONE` column reads text with the format for
        // plain timestamps, which has no offset; say what the text is.
        let local: Vec<bool> = self
            .describe(&format!("SELECT {cols} FROM {table}"))?
            .iter()
            .map(|(_, ty)| Zone::of(ty) == Some(Zone::Local))
            .collect();
        let binds: Vec<String> = (1..=columns)
            .map(|i| {
                if local.get(i - 1) == Some(&true) {
                    format!("TO_TIMESTAMP_TZ(:{i}, 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM')")
                } else {
                    format!(":{i}")
                }
            })
            .collect();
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

/// A column type that carries a time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// `TIMESTAMP WITH TIME ZONE`: every value has its own offset.
    Stored,
    /// `TIMESTAMP WITH LOCAL TIME ZONE`: stored without one; read as UTC.
    Local,
}

impl Zone {
    fn of(data_type: &str) -> Option<Zone> {
        if data_type.ends_with("WITH LOCAL TIME ZONE") {
            Some(Zone::Local)
        } else if data_type.ends_with("WITH TIME ZONE") {
            Some(Zone::Stored)
        } else {
            None
        }
    }

    /// `2026-12-26 17:00:00.500000000+09:00` as `2026-12-26 17:00:00.5+09:00`.
    fn tidy(self, t: &str) -> String {
        let end = match self {
            Zone::Stored => t.len().saturating_sub(6),
            Zone::Local => t.len(),
        };
        let (time, offset) = t.split_at_checked(end).unwrap_or((t, ""));
        let time = if time.contains('.') {
            time.trim_end_matches('0').trim_end_matches('.')
        } else {
            time
        };
        match self {
            Zone::Stored => format!("{time}{offset}"),
            Zone::Local => format!("{time}+00:00"),
        }
    }
}

/// `sql` with each zoned column turned into text; the columns get names of
/// their own, so repeated or quoted names do not matter.
fn zoned_sql(sql: &str, zones: &[Option<Zone>]) -> String {
    let names: Vec<String> = (0..zones.len()).map(|i| format!("\"c{i}\"")).collect();
    let columns: Vec<String> = names
        .iter()
        .zip(zones)
        .map(|(c, zone)| match zone {
            Some(Zone::Stored) => format!("TO_CHAR({c}, 'YYYY-MM-DD HH24:MI:SS.FF9TZH:TZM')"),
            Some(Zone::Local) => {
                format!("TO_CHAR(SYS_EXTRACT_UTC({c}), 'YYYY-MM-DD HH24:MI:SS.FF9')")
            }
            None => c.clone(),
        })
        .collect();
    format!(
        "WITH \"hoppin_zoned\" ({}) AS ({}\n) SELECT {} FROM \"hoppin_zoned\"",
        names.join(", "),
        sql.trim(),
        columns.join(", ")
    )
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
    fn zoned_values_keep_their_offset() {
        let tidy = |z: Zone, t: &str| z.tidy(t);
        assert_eq!(
            tidy(Zone::Stored, "2026-12-26 17:00:00.500000000+09:00"),
            "2026-12-26 17:00:00.5+09:00"
        );
        assert_eq!(
            tidy(Zone::Stored, "2026-12-26 10:00:00.000000000-05:30"),
            "2026-12-26 10:00:00-05:30"
        );
        assert_eq!(
            tidy(Zone::Local, "2026-12-26 08:00:00.000000000"),
            "2026-12-26 08:00:00+00:00"
        );
        assert_eq!(
            Zone::of("TIMESTAMP(6) WITH LOCAL TIME ZONE"),
            Some(Zone::Local)
        );
        assert_eq!(Zone::of("TIMESTAMP(9) WITH TIME ZONE"), Some(Zone::Stored));
        assert_eq!(Zone::of("TIMESTAMP(6)"), None);
        assert_eq!(
            zoned_sql("SELECT a, b FROM t -- x", &[None, Some(Zone::Stored)]),
            "WITH \"hoppin_zoned\" (\"c0\", \"c1\") AS (SELECT a, b FROM t -- x\n) \
             SELECT \"c0\", TO_CHAR(\"c1\", 'YYYY-MM-DD HH24:MI:SS.FF9TZH:TZM') FROM \"hoppin_zoned\""
        );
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
