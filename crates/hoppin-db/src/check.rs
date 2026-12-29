//! `hoppin db check`: settings that lose or confuse CJK text.

use std::fmt;

use hoppin_core::sql::Dialect;

use crate::{Db, DbError};

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    Info,
    Warn,
    /// Loads would fail or lose data.
    Error,
}

/// One result of [`Db::check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub message: String,
}

impl Finding {
    fn new(level: Level, message: impl Into<String>) -> Finding {
        Finding {
            level,
            message: message.into(),
        }
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tag = match self.level {
            Level::Ok => "ok   ",
            Level::Info => "info ",
            Level::Warn => "warn ",
            Level::Error => "ERROR",
        };
        write!(f, "{tag} {}", self.message)
    }
}

pub async fn run(db: &mut Db, table: Option<&str>) -> Result<Vec<Finding>, DbError> {
    let mut out = vec![Finding::new(
        Level::Ok,
        format!("connected: {} {}", db.dialect(), db.version()),
    )];
    if db.dialect() == Dialect::Sqlite {
        sqlite(db, table, &mut out).await?;
    } else if db.dialect() == Dialect::Postgres {
        postgres(db, table, &mut out).await?;
    } else if db.dialect() == Dialect::SqlServer {
        sqlserver(db, table, &mut out).await?;
    } else if db.dialect() == Dialect::Oracle {
        oracle(db, table, &mut out).await?;
    } else {
        mysql(db, table, &mut out).await?;
    }
    Ok(out)
}

fn one(rows: &[Vec<Option<String>>]) -> Vec<String> {
    rows.first()
        .map(|r| r.iter().map(|v| v.clone().unwrap_or_default()).collect())
        .unwrap_or_default()
}

async fn sqlite(db: &mut Db, table: Option<&str>, out: &mut Vec<Finding>) -> Result<(), DbError> {
    let r = db.query_text("PRAGMA encoding").await?;
    let enc = one(&r).first().cloned().unwrap_or_default();
    out.push(if enc == "UTF-8" {
        Finding::new(Level::Ok, "database encoding UTF-8")
    } else {
        Finding::new(
            Level::Info,
            format!("database encoding {enc}: CJK text is kept, but other tools may expect UTF-8"),
        )
    });
    out.push(Finding::new(
        Level::Info,
        "SQLite stores DECIMAL / NUMERIC as 64-bit floating point: amounts beyond 15 \
         significant digits lose precision; totals are compared to 6 decimal places",
    ));
    if let Some(t) = table {
        let name = Dialect::Sqlite.quote_str(t.rsplit('.').next().unwrap_or(t));
        let n = db
            .first_i64(&format!("SELECT COUNT(*) FROM pragma_table_info({name})"))
            .await?;
        out.push(if n == 0 {
            Finding::new(Level::Error, format!("table {t} not found"))
        } else {
            Finding::new(Level::Ok, format!("table {t}: {n} columns"))
        });
        sqlite_types(db, t, out).await?;
    }
    Ok(())
}

/// SQLite lets one column hold numbers and text side by side, which then
/// sort and compare as different values.
async fn sqlite_types(db: &mut Db, t: &str, out: &mut Vec<Finding>) -> Result<(), DbError> {
    let d = Dialect::Sqlite;
    let table = d.quote_name(t);
    let name = d.quote_str(t.rsplit('.').next().unwrap_or(t));
    let columns = db
        .query_text(&format!("SELECT name FROM pragma_table_info({name})"))
        .await?;
    let mut mixed = Vec::new();
    for column in columns.iter().filter_map(|r| r.first().cloned().flatten()) {
        let c = d.quote_ident(&column);
        // Integers and reals are both numbers.
        let r = db
            .query_text(&format!(
                "SELECT group_concat(kind, ', ') FROM (SELECT DISTINCT \
                 CASE typeof({c}) WHEN 'integer' THEN 'number' WHEN 'real' THEN 'number' \
                 ELSE typeof({c}) END AS kind FROM {table} WHERE {c} IS NOT NULL ORDER BY 1)"
            ))
            .await?;
        let kinds = one(&r).first().cloned().unwrap_or_default();
        if kinds.contains(", ") {
            mixed.push(format!("{column} ({kinds})"));
        }
    }
    if !mixed.is_empty() {
        out.push(Finding::new(
            Level::Warn,
            format!(
                "table {t}: columns holding more than one type of value: {}; 1 and '1' \
                 compare as different, so lookups, keys and sorting can give surprising results",
                mixed.join(", ")
            ),
        ));
    }
    Ok(())
}

async fn postgres(db: &mut Db, table: Option<&str>, out: &mut Vec<Finding>) -> Result<(), DbError> {
    let r = db
        .query_text(
            "SELECT pg_encoding_to_char(encoding), datcollate, datctype \
             FROM pg_database WHERE datname = current_database()",
        )
        .await?;
    let r = one(&r);
    let (enc, collate) = (r[0].as_str(), r[1].as_str());
    out.push(match enc {
        "UTF8" => Finding::new(Level::Ok, "database encoding UTF8"),
        "SQL_ASCII" => Finding::new(
            Level::Warn,
            "database encoding SQL_ASCII: bytes are stored without checking, so \
             mixed Shift_JIS / UTF-8 data (mojibake) goes in unnoticed; use UTF8",
        ),
        other => Finding::new(
            Level::Warn,
            format!(
                "database encoding {other}: characters outside {other} cannot be stored \
                 (e.g. 𠮷 or Korean in EUC_JP, Japanese kana in EUC_KR); use UTF8"
            ),
        ),
    });
    out.push(Finding::new(
        Level::Info,
        format!(
            "collation {collate}: equality on CJK text is exact; ORDER BY on kanji / hanzi \
             does not follow reading order (sort by a furigana / pinyin column for that)"
        ),
    ));
    if let Some(t) = table {
        let (schema, name) = match t.rsplit_once('.') {
            Some((s, n)) => (
                Dialect::Postgres.quote_str(s),
                Dialect::Postgres.quote_str(n),
            ),
            None => ("current_schema()".into(), Dialect::Postgres.quote_str(t)),
        };
        let n = db
            .first_i64(&format!(
                "SELECT COUNT(*) FROM information_schema.columns \
                 WHERE table_schema = {schema} AND table_name = {name}"
            ))
            .await?;
        out.push(if n == 0 {
            Finding::new(
                Level::Error,
                format!("table {t} not found (names are case-sensitive when quoted)"),
            )
        } else {
            Finding::new(Level::Ok, format!("table {t}: {n} columns"))
        });
    }
    Ok(())
}

/// `varchar` / `char` / `text` keep text in the collation's code page
/// (932 for Japanese_*, 936 Chinese_PRC_*, 949 Korean_*, 1252 Latin1 ...):
/// a character outside it is stored as `?`. `nvarchar` and the `_UTF8`
/// collations (code page 65001) keep every character.
fn code_page_note(cp: &str) -> &'static str {
    match cp {
        "65001" => "UTF-8",
        "932" => "Japanese Shift_JIS",
        "936" => "Simplified Chinese GBK",
        "949" => "Korean",
        "950" => "Traditional Chinese Big5",
        "1252" => "Western European",
        _ => "a single-language code page",
    }
}

async fn sqlserver(
    db: &mut Db,
    table: Option<&str>,
    out: &mut Vec<Finding>,
) -> Result<(), DbError> {
    let d = Dialect::SqlServer;
    let r = db
        .query_text(
            "SELECT CAST(DATABASEPROPERTYEX(DB_NAME(), 'Collation') AS NVARCHAR(128)), \
             CAST(COLLATIONPROPERTY(CAST(DATABASEPROPERTYEX(DB_NAME(), 'Collation') AS NVARCHAR(128)), 'CodePage') AS NVARCHAR(10)), DB_NAME()",
        )
        .await?;
    let r = one(&r);
    let (coll, cp) = (r[0].clone(), r[1].clone());
    out.push(Finding::new(
        Level::Ok,
        "text is sent as Unicode (nvarchar parameters, N'...' literals)",
    ));
    out.push(if cp == "65001" {
        Finding::new(
            Level::Ok,
            format!("database collation {coll} (UTF-8): varchar columns hold any CJK text"),
        )
    } else {
        Finding::new(
            Level::Info,
            format!(
                "database collation {coll} uses code page {cp} ({}): varchar / char columns \
                 store characters outside it as '?'; use nvarchar columns (or a _UTF8 collation) \
                 for Japanese, Chinese and Korean text",
                code_page_note(&cp)
            ),
        )
    });
    let upper = coll.to_ascii_uppercase();
    if upper.starts_with("JAPANESE") && (!upper.contains("_KS") || !upper.contains("_WS")) {
        out.push(Finding::new(
            Level::Info,
            format!(
                "collation {coll} compares {} as equal, so keys such as カブ / かぶ / ｶﾌﾞ match \
                 each other (a _KS_WS collation tells them apart)",
                match (upper.contains("_KS"), upper.contains("_WS")) {
                    (false, false) => "hiragana and katakana, and half- and full-width forms,",
                    (false, true) => "hiragana and katakana",
                    _ => "half- and full-width forms",
                }
            ),
        ));
    }
    let Some(t) = table else {
        return Ok(());
    };
    let id = format!("OBJECT_ID({})", d.quote_str(&d.quote_name(t)));
    let n = db
        .first_i64(&format!(
            "SELECT COUNT(*) FROM sys.columns WHERE object_id = {id}"
        ))
        .await?;
    if n == 0 {
        out.push(Finding::new(
            Level::Error,
            format!("table {t} not found (write schema.table, for example dbo.{t})"),
        ));
        return Ok(());
    }
    out.push(Finding::new(Level::Ok, format!("table {t}: {n} columns")));
    let rows = db
        .query_text(&format!(
            "SELECT c.name, ty.name, CAST(COLLATIONPROPERTY(c.collation_name, 'CodePage') AS NVARCHAR(10)) \
             FROM sys.columns c JOIN sys.types ty ON c.user_type_id = ty.user_type_id \
             WHERE c.object_id = {id} AND ty.name IN ('varchar', 'char', 'text') \
             AND COLLATIONPROPERTY(c.collation_name, 'CodePage') <> 65001 \
             ORDER BY c.column_id"
        ))
        .await?;
    if !rows.is_empty() {
        let cols: Vec<String> = rows
            .iter()
            .map(|r| {
                let g = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
                format!("{} {} (code page {})", g(0), g(1), g(2))
            })
            .collect();
        out.push(Finding::new(
            Level::Warn,
            format!(
                "columns that store characters outside their code page as '?': {}; \
                 change them to nvarchar to keep any CJK text",
                cols.join(", ")
            ),
        ));
    }
    Ok(())
}

async fn oracle(db: &mut Db, table: Option<&str>, out: &mut Vec<Finding>) -> Result<(), DbError> {
    let r = db
        .query_text(
            "SELECT \
             (SELECT value FROM nls_database_parameters WHERE parameter = 'NLS_CHARACTERSET'), \
             (SELECT value FROM nls_database_parameters WHERE parameter = 'NLS_NCHAR_CHARACTERSET'), \
             (SELECT value FROM nls_session_parameters WHERE parameter = 'NLS_LENGTH_SEMANTICS') \
             FROM DUAL",
        )
        .await?;
    let r = one(&r);
    let (cs, ncs, sem) = (r[0].clone(), r[1].clone(), r[2].clone());
    out.push(if cs == "AL32UTF8" {
        Finding::new(Level::Ok, "database character set AL32UTF8: VARCHAR2 holds any CJK text")
    } else if cs == "UTF8" {
        Finding::new(
            Level::Warn,
            "database character set UTF8 (CESU-8): 4-byte characters such as 𠮷 and emoji take 6 bytes; AL32UTF8 is the standard choice",
        )
    } else {
        Finding::new(
            Level::Warn,
            format!(
                "database character set {cs}: VARCHAR2 / CLOB columns cannot hold every Japanese, Chinese and Korean character \
                 (they become '?' or ¿); use NVARCHAR2 ({ncs}) columns for that text"
            ),
        )
    });
    if sem != "CHAR" {
        out.push(Finding::new(
            Level::Info,
            format!(
                "length semantics {sem}: VARCHAR2(20) means 20 bytes, about 6 Japanese characters in AL32UTF8; \
                 declare lengths as VARCHAR2(20 CHAR)"
            ),
        ));
    }
    out.push(Finding::new(
        Level::Info,
        "Oracle stores an empty text as NULL: an empty cell arrives as NULL, and a NOT NULL text column rejects it",
    ));
    let Some(t) = table else {
        return Ok(());
    };
    let d = Dialect::Oracle;
    let (owner, name) = match t.rsplit_once('.') {
        Some((s, n)) => (d.quote_str(&crate::oracle::stored_name(s)), n),
        None => (crate::oracle::CURRENT_SCHEMA.to_string(), t),
    };
    let rows = db
        .query_text(&format!(
            "SELECT column_name, data_type, data_length, char_used FROM all_tab_columns \
             WHERE owner = {owner} AND table_name = {} ORDER BY column_id",
            d.quote_str(&crate::oracle::stored_name(name))
        ))
        .await?;
    if rows.is_empty() {
        out.push(Finding::new(
            Level::Error,
            format!(
                "table {t} not found (unquoted names are stored in upper case: {})",
                crate::oracle::stored_name(name).to_uppercase()
            ),
        ));
        return Ok(());
    }
    out.push(Finding::new(
        Level::Ok,
        format!("table {t}: {} columns", rows.len()),
    ));
    let g = |r: &Vec<Option<String>>, i: usize| r.get(i).cloned().flatten().unwrap_or_default();
    let bytes: Vec<String> = rows
        .iter()
        .filter(|r| matches!(g(r, 1).as_str(), "VARCHAR2" | "CHAR") && g(r, 3) == "B")
        .map(|r| format!("{} {}({} BYTE)", g(r, 0), g(r, 1), g(r, 2)))
        .collect();
    if !bytes.is_empty() {
        out.push(Finding::new(
            Level::Warn,
            format!(
                "columns sized in bytes: {}; a Japanese character takes 3 bytes, so values may not fit \
                 (ORA-12899); declare them in CHAR",
                bytes.join(", ")
            ),
        ));
    }
    Ok(())
}

async fn mysql(db: &mut Db, table: Option<&str>, out: &mut Vec<Finding>) -> Result<(), DbError> {
    let d = db.dialect();
    let r = db
        .query_text(
            "SELECT @@character_set_database, @@collation_database, \
             @@character_set_connection, DATABASE()",
        )
        .await?;
    let r = one(&r);
    let (cs, coll, conn_cs) = (r[0].clone(), r[1].clone(), r[2].clone());
    let (cs, coll, conn_cs) = (cs.as_str(), coll.as_str(), conn_cs.as_str());
    out.push(if conn_cs == "utf8mb4" {
        Finding::new(Level::Ok, "connection character set utf8mb4")
    } else {
        Finding::new(
            Level::Error,
            format!("connection character set {conn_cs}: expected utf8mb4"),
        )
    });
    out.push(if cs == "utf8mb4" {
        Finding::new(
            Level::Ok,
            format!("database character set utf8mb4 ({coll})"),
        )
    } else {
        Finding::new(
            Level::Warn,
            format!(
                "database character set {cs}: new tables cannot hold 4-byte characters \
                 such as 𠮷, 𩸽 or emoji; use utf8mb4"
            ),
        )
    });
    collation_note(&mut *out, coll, "database default");
    let Some(t) = table else {
        return Ok(());
    };
    let (schema, name) = match t.rsplit_once('.') {
        Some((s, n)) => (d.quote_str(s), d.quote_str(n)),
        None => ("DATABASE()".into(), d.quote_str(t)),
    };
    let r = db
        .query_text(&format!(
            "SELECT ENGINE, TABLE_COLLATION FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {name}"
        ))
        .await?;
    let Some(row) = r.first() else {
        out.push(Finding::new(Level::Error, format!("table {t} not found")));
        return Ok(());
    };
    let engine = row[0].clone().unwrap_or_default();
    let tcoll = row[1].clone().unwrap_or_default();
    out.push(if engine == "InnoDB" {
        Finding::new(Level::Ok, format!("table {t}: InnoDB ({tcoll})"))
    } else {
        Finding::new(
            Level::Error,
            format!(
                "table {t}: engine {engine} has no transactions, so a failed period replace \
                 could not be rolled back (Hoppin refuses to load it); \
                 ALTER TABLE ... ENGINE=InnoDB"
            ),
        )
    });
    let cols = db
        .query_text(&format!(
            "SELECT COLUMN_NAME, CHARACTER_SET_NAME, COLLATION_NAME \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {name} \
             AND CHARACTER_SET_NAME IS NOT NULL ORDER BY ORDINAL_POSITION"
        ))
        .await?;
    let narrow: Vec<String> = cols
        .iter()
        .filter(|c| c[1].as_deref() != Some("utf8mb4") && c[1].as_deref() != Some("binary"))
        .map(|c| {
            format!(
                "{} ({})",
                c[0].clone().unwrap_or_default(),
                c[1].clone().unwrap_or_default()
            )
        })
        .collect();
    if narrow.is_empty() {
        out.push(Finding::new(
            Level::Ok,
            format!("table {t}: all {} text columns are utf8mb4", cols.len()),
        ));
    } else {
        out.push(Finding::new(
            Level::Warn,
            format!(
                "table {t}: columns not in utf8mb4: {}. They cannot hold 𠮷, 𩸽 or emoji \
                 (the load stops with an error in strict mode); \
                 ALTER TABLE ... CONVERT TO CHARACTER SET utf8mb4",
                narrow.join(", ")
            ),
        ));
    }
    let mut colls: Vec<String> = cols.iter().filter_map(|c| c[2].clone()).collect();
    colls.sort();
    colls.dedup();
    for c in colls.iter().filter(|c| c.as_str() != coll) {
        collation_note(out, c, &format!("table {t}"));
    }
    Ok(())
}

/// Collations that treat different CJK characters as equal (checked on
/// MySQL 8.4 and MariaDB 11.8): `_ai_ci` and `unicode_ci` make ハ = パ,
/// あ = ア and ｱ = ア; `general_ci` / `unicode_ci` on MySQL also make
/// 🍣 = 🍺. Period replace compares `YYYYMM` digits and is not affected.
fn collation_note(out: &mut Vec<Finding>, coll: &str, what: &str) {
    if coll.ends_with("_bin") || coll.contains("_as_cs") {
        return;
    }
    if coll.ends_with("_ci") {
        out.push(Finding::new(
            Level::Info,
            format!(
                "{what} collation {coll} compares loosely: ハ = パ, あ = ア, ｱ = ア \
                 (and 🍣 = 🍺 with general_ci / unicode_ci), so UNIQUE keys and \
                 WHERE lookups on Japanese text can match other values; use utf8mb4_bin \
                 (or utf8mb4_ja_0900_as_cs_ks on MySQL) where exact matches matter"
            ),
        ));
    }
}
