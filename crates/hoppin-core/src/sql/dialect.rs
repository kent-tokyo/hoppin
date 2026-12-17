//! Per-database spelling of names, literals and a few statements.

use std::fmt;

/// A SQL database family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialect {
    Snowflake,
    Postgres,
    MySql,
    MariaDb,
    /// SQLite 3 (local files; fast regression tests without a server).
    Sqlite,
    /// Microsoft SQL Server 2016 or later (and Azure SQL).
    SqlServer,
    /// Oracle Database 12.2 or later.
    Oracle,
}

/// What [`Dialect::begin`] gives for Oracle, which has no `BEGIN`
/// statement: the Oracle session commits what came before (stage rows) and
/// then stops committing after each statement until `COMMIT` / `ROLLBACK`.
pub const ORACLE_BEGIN: &str = "/* hoppin: begin transaction */ COMMIT";

impl Dialect {
    /// Parse a name: `snowflake`, `postgres` / `postgresql`, `mysql`,
    /// `mariadb` (case-insensitive).
    pub fn from_name(name: &str) -> Option<Dialect> {
        match name.to_ascii_lowercase().as_str() {
            "snowflake" => Some(Dialect::Snowflake),
            "postgres" | "postgresql" | "pg" => Some(Dialect::Postgres),
            "mysql" => Some(Dialect::MySql),
            "mariadb" => Some(Dialect::MariaDb),
            "sqlite" | "sqlite3" => Some(Dialect::Sqlite),
            "sqlserver" | "mssql" | "sql-server" => Some(Dialect::SqlServer),
            "oracle" => Some(Dialect::Oracle),
            _ => None,
        }
    }

    /// MySQL or MariaDB.
    pub fn is_mysql_family(self) -> bool {
        matches!(self, Dialect::MySql | Dialect::MariaDb)
    }

    /// Quote one identifier: `"売上明細"` (Snowflake, PostgreSQL) or
    /// `` `売上明細` `` (MySQL, MariaDB).
    pub fn quote_ident(self, name: &str) -> String {
        if self.is_mysql_family() {
            format!("`{}`", name.replace('`', "``"))
        } else if self == Dialect::SqlServer {
            format!("[{}]", name.replace(']', "]]"))
        } else if self == Dialect::Oracle
            && name.starts_with(char::is_alphabetic)
            && !name.chars().any(|c| c.is_ascii_uppercase())
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '#'))
        {
            // `sales` or `sales_注文` means the table Oracle made from the
            // unquoted name: SALES, SALES_注文. Mixed-case names stay exact.
            format!("\"{}\"", name.to_ascii_uppercase())
        } else {
            format!("\"{}\"", name.replace('"', "\"\""))
        }
    }

    /// Quote a possibly qualified name (`db.schema.table`), part by part.
    pub fn quote_name(self, name: &str) -> String {
        name.split('.')
            .map(|p| self.quote_ident(p))
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Quote a string literal.
    ///
    /// PostgreSQL literals follow the standard (only `'` is doubled; the
    /// connector turns `standard_conforming_strings` on). Snowflake and
    /// MySQL / MariaDB also treat `\` as an escape, so it is doubled too (the
    /// connector turns MySQL's `NO_BACKSLASH_ESCAPES` off).
    pub fn quote_str(self, s: &str) -> String {
        match self {
            Dialect::Postgres | Dialect::Sqlite | Dialect::Oracle => {
                format!("'{}'", s.replace('\'', "''"))
            }
            // N'...': Unicode, so 日本語 survives whatever the collation.
            Dialect::SqlServer => format!("N'{}'", s.replace('\'', "''")),
            _ => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''")),
        }
    }

    /// `expr` (a text column or literal) as a value that compares in
    /// binary order whatever the column's collation: by code point (UTF-8
    /// bytes), or by UTF-16 code unit on SQL Server (see
    /// [`Dialect::text_order_utf16`]). Case-insensitive, width-insensitive
    /// or accent-insensitive collations would otherwise put `a` and `Z`,
    /// `A` and `Ａ`, or `e` and `é` in another order than Hoppin does.
    pub fn binary_text(self, expr: &str) -> String {
        match self {
            Dialect::Postgres => format!("convert_to(CAST({expr} AS TEXT), 'UTF8')"),
            Dialect::MySql | Dialect::MariaDb => {
                format!("CAST(CONVERT({expr} USING utf8mb4) AS BINARY)")
            }
            Dialect::Sqlite => format!("{expr} COLLATE BINARY"),
            Dialect::SqlServer => {
                format!("CAST({expr} AS NVARCHAR(4000)) COLLATE Latin1_General_BIN2")
            }
            Dialect::Oracle => format!("UTL_RAW.CAST_TO_RAW(CONVERT({expr}, 'AL32UTF8'))"),
            Dialect::Snowflake => format!("COLLATE({expr}, 'utf8')"),
        }
    }

    /// Whether [`Dialect::binary_text`] orders by UTF-16 code units (which
    /// differs from code points only between U+E000–U+FFFF and characters
    /// above U+FFFF).
    pub fn text_order_utf16(self) -> bool {
        self == Dialect::SqlServer
    }

    /// Expression giving the `YYYYMM` text of a date column.
    pub fn year_month_of_date(self, col: &str) -> String {
        match self {
            Dialect::Snowflake => format!("TO_CHAR({col}, 'YYYYMM')"),
            Dialect::Postgres => format!("to_char({col}, 'YYYYMM')"),
            Dialect::MySql | Dialect::MariaDb => format!("DATE_FORMAT({col}, '%Y%m')"),
            Dialect::Sqlite => format!("strftime('%Y%m', {col})"),
            Dialect::SqlServer => format!("CONVERT(CHAR(6), {col}, 112)"),
            Dialect::Oracle => format!("TO_CHAR({col}, 'YYYYMM')"),
        }
    }

    /// Expression giving the `YYYYMMDD` text of a date column.
    pub fn date_text_of_date(self, col: &str) -> String {
        match self {
            Dialect::Snowflake => format!("TO_CHAR({col}, 'YYYYMMDD')"),
            Dialect::Postgres => format!("to_char({col}, 'YYYYMMDD')"),
            Dialect::MySql | Dialect::MariaDb => format!("DATE_FORMAT({col}, '%Y%m%d')"),
            Dialect::Sqlite => format!("strftime('%Y%m%d', {col})"),
            Dialect::SqlServer => format!("CONVERT(CHAR(8), {col}, 112)"),
            Dialect::Oracle => format!("TO_CHAR({col}, 'YYYYMMDD')"),
        }
    }

    /// Expression giving the text of a `YYYYMM` column (which may be stored
    /// as a number, e.g. `INTEGER 202611`).
    pub fn year_month_of_text(self, col: &str) -> String {
        match self {
            Dialect::Snowflake => col.to_string(),
            Dialect::Postgres | Dialect::Sqlite => format!("CAST({col} AS TEXT)"),
            Dialect::MySql | Dialect::MariaDb => format!("CAST({col} AS CHAR)"),
            Dialect::SqlServer => format!("CAST({col} AS NVARCHAR(20))"),
            Dialect::Oracle => format!("TO_CHAR({col})"),
        }
    }

    /// A one-column derived table `m(ym)` holding the given texts.
    pub fn text_list_table(self, values: &[String]) -> String {
        if self.is_mysql_family() || self == Dialect::Sqlite || self == Dialect::Oracle {
            // Portable across MySQL 5.7 / 8.x and MariaDB, which spell
            // table value constructors differently.
            let dual = self.from_dual();
            let rows = values
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    if i == 0 {
                        format!("SELECT {} AS ym{dual}", self.quote_str(v))
                    } else {
                        format!("SELECT {}{dual}", self.quote_str(v))
                    }
                })
                .collect::<Vec<_>>()
                .join(" UNION ALL ");
            format!("({rows}) m")
        } else {
            let rows = values
                .iter()
                .map(|v| format!("({})", self.quote_str(v)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("(VALUES {rows}) m(ym)")
        }
    }

    /// Statement creating the (empty) temporary stage table like `table`.
    /// Both names are already quoted.
    pub fn create_stage(self, stage: &str, table: &str) -> String {
        match self {
            Dialect::Snowflake => format!("CREATE OR REPLACE TEMPORARY TABLE {stage} LIKE {table}"),
            Dialect::Postgres => format!("CREATE TEMPORARY TABLE {stage} (LIKE {table})"),
            Dialect::MySql | Dialect::MariaDb => {
                format!("CREATE TEMPORARY TABLE {stage} LIKE {table}")
            }
            // No LIKE: copies column names and types, not constraints.
            Dialect::Sqlite => {
                format!("CREATE TEMP TABLE {stage} AS SELECT * FROM {table} WHERE 0")
            }
            // `#` names are temporary tables (see the stage name).
            Dialect::SqlServer => format!("SELECT * INTO {stage} FROM {table} WHERE 1 = 0"),
            // Rows stay until the session ends or the table is truncated.
            Dialect::Oracle => format!(
                "CREATE GLOBAL TEMPORARY TABLE {stage} ON COMMIT PRESERVE ROWS \
                 AS SELECT * FROM {table} WHERE 1 = 0"
            ),
        }
    }

    /// Statement dropping the temporary stage table.
    pub fn drop_stage(self, stage: &str) -> String {
        if self == Dialect::Oracle {
            // A temporary table with rows in this session must be emptied
            // before it can be dropped; ORA-00942: it does not exist.
            return oracle_ignore(
                &[
                    format!("TRUNCATE TABLE {stage}"),
                    format!("DROP TABLE {stage} PURGE"),
                ],
                -942,
            );
        }
        if self.is_mysql_family() {
            format!("DROP TEMPORARY TABLE IF EXISTS {stage}")
        } else {
            format!("DROP TABLE IF EXISTS {stage}")
        }
    }

    /// Statement opening a transaction.
    pub fn begin(self) -> &'static str {
        match self {
            Dialect::Snowflake | Dialect::SqlServer => "BEGIN TRANSACTION",
            Dialect::Postgres | Dialect::Sqlite => "BEGIN",
            Dialect::MySql | Dialect::MariaDb => "START TRANSACTION",
            Dialect::Oracle => ORACLE_BEGIN,
        }
    }

    /// Statement rolling back the open transaction. SQL Server (with
    /// `XACT_ABORT ON`) may already have rolled it back after an error.
    pub fn rollback(self) -> &'static str {
        if self == Dialect::SqlServer {
            "IF @@TRANCOUNT > 0 ROLLBACK"
        } else {
            "ROLLBACK"
        }
    }

    /// `SELECT TOP 1 ...` / `SELECT ... LIMIT 1`: `cols`, `rest` (from
    /// `FROM` on, ending with any `ORDER BY`).
    pub fn select_first(self, cols: &str, rest: &str) -> String {
        if self == Dialect::SqlServer {
            format!("SELECT TOP 1 {cols} {rest}")
        } else if self == Dialect::Oracle {
            format!("SELECT {cols} {rest} FETCH FIRST 1 ROWS ONLY")
        } else {
            format!("SELECT {cols} {rest} LIMIT 1")
        }
    }

    /// ` FROM DUAL` where a `SELECT` needs a table (Oracle), else nothing.
    pub fn from_dual(self) -> &'static str {
        if self == Dialect::Oracle {
            " FROM DUAL"
        } else {
            ""
        }
    }

    /// `SELECT` returning 0 when two expressions are equal (NULL equals
    /// NULL), otherwise 1.
    pub fn zero_if_equal(self, a: &str, b: &str) -> String {
        match self {
            Dialect::Snowflake => format!("SELECT IFF(EQUAL_NULL({a},\n  {b}), 0, 1)"),
            Dialect::Postgres => {
                format!("SELECT CASE WHEN {a}\n  IS NOT DISTINCT FROM {b} THEN 0 ELSE 1 END")
            }
            Dialect::MySql | Dialect::MariaDb => {
                format!("SELECT CASE WHEN {a}\n  <=> {b} THEN 0 ELSE 1 END")
            }
            // SQLite keeps DECIMAL as floating point, so sums of the same
            // values in another order can differ in the last bits.
            Dialect::Sqlite => {
                format!("SELECT CASE WHEN ROUND({a}, 6)\n  IS ROUND({b}, 6) THEN 0 ELSE 1 END")
            }
            // Both sides as DECIMAL(38,10): comparing decimals of different
            // scales directly can round the finer one (1.005 = 1.01).
            // DECODE treats two NULLs as equal.
            Dialect::Oracle => format!("SELECT DECODE({a},\n  {b}, 0, 1) FROM DUAL"),
            Dialect::SqlServer => format!(
                "SELECT CASE WHEN {a} IS NULL AND {b} IS NULL THEN 0\n  \
                 WHEN CAST({a} AS DECIMAL(38,10)) = CAST({b} AS DECIMAL(38,10)) THEN 0 ELSE 1 END"
            ),
        }
    }

    /// `CREATE TABLE IF NOT EXISTS` for the load history table (quoted name).
    pub fn create_history(self, history: &str) -> String {
        if self == Dialect::Oracle {
            // ORA-00955: the table already exists. Lists and errors can be
            // longer than a VARCHAR2.
            return oracle_ignore(
                &[format!(
                    "CREATE TABLE {history} (\n  \
                     load_id VARCHAR2(255 CHAR) NOT NULL,\n  \
                     target_table VARCHAR2(1000 CHAR) NOT NULL,\n  \
                     periods VARCHAR2(4000 CHAR) NOT NULL,\n  \
                     skipped_periods VARCHAR2(4000 CHAR),\n  \
                     cleared_periods VARCHAR2(4000 CHAR),\n  \
                     source_files CLOB,\n  \
                     source_hashes CLOB,\n  \
                     fingerprint VARCHAR2(255 CHAR),\n  \
                     row_count NUMBER(19) NOT NULL,\n  \
                     status VARCHAR2(255 CHAR) DEFAULT 'success' NOT NULL,\n  \
                     error CLOB,\n  \
                     loaded_at TIMESTAMP WITH TIME ZONE DEFAULT SYSTIMESTAMP NOT NULL\n)"
                )],
                -955,
            );
        }
        let (text, short, count, at, tail) = match self {
            Dialect::Snowflake => (
                "VARCHAR",
                "VARCHAR",
                "NUMBER",
                "TIMESTAMP_TZ NOT NULL DEFAULT CURRENT_TIMESTAMP()",
                "",
            ),
            Dialect::Postgres => (
                "TEXT",
                "TEXT",
                "BIGINT",
                "TIMESTAMPTZ NOT NULL DEFAULT now()",
                "",
            ),
            // utf8mb4 so Japanese / Chinese / Korean file names (and 𠮷)
            // fit; InnoDB so the history row is part of the transaction.
            Dialect::MySql | Dialect::MariaDb => (
                "LONGTEXT",
                "VARCHAR(255)",
                "BIGINT",
                "TIMESTAMP(6) NOT NULL DEFAULT CURRENT_TIMESTAMP(6)",
                " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            ),
            Dialect::Sqlite => (
                "TEXT",
                "TEXT",
                "INTEGER",
                "TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f', 'now'))",
                "",
            ),
            Dialect::Oracle => unreachable!("handled above"),
            Dialect::SqlServer => (
                "NVARCHAR(MAX)",
                "NVARCHAR(255)",
                "BIGINT",
                "DATETIMEOFFSET NOT NULL DEFAULT SYSDATETIMEOFFSET()",
                "",
            ),
        };
        let create = if self == Dialect::SqlServer {
            format!(
                "IF OBJECT_ID({}, N'U') IS NULL CREATE TABLE",
                self.quote_str(history)
            )
        } else {
            "CREATE TABLE IF NOT EXISTS".to_string()
        };
        format!(
            "{create} {history} (\n  \
             load_id {short} NOT NULL,\n  \
             target_table {text} NOT NULL,\n  \
             periods {text} NOT NULL,\n  \
             skipped_periods {text},\n  \
             cleared_periods {text},\n  \
             source_files {text},\n  \
             source_hashes {text},\n  \
             fingerprint {short},\n  \
             row_count {count} NOT NULL,\n  \
             status {short} NOT NULL DEFAULT 'success',\n  \
             error {text},\n  \
             loaded_at {at}\n){tail}"
        )
    }

    /// Longest identifier the database accepts, in bytes (PostgreSQL) or
    /// characters (MySQL / MariaDB).
    pub fn max_ident_len(self) -> usize {
        match self {
            Dialect::Snowflake => 255,
            Dialect::Postgres => 63,
            Dialect::MySql | Dialect::MariaDb => 64,
            Dialect::Sqlite => 255,
            Dialect::SqlServer | Dialect::Oracle => 128,
        }
    }
}

/// A PL/SQL block running `statements` that ignores Oracle error `code`
/// (such as -942, the table does not exist).
fn oracle_ignore(statements: &[String], code: i32) -> String {
    let body: String = statements
        .iter()
        .map(|s| format!("EXECUTE IMMEDIATE '{}'; ", s.replace('\'', "''")))
        .collect();
    format!("BEGIN {body}EXCEPTION WHEN OTHERS THEN IF SQLCODE != {code} THEN RAISE; END IF; END;")
}

impl fmt::Display for Dialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Dialect::Snowflake => "Snowflake",
            Dialect::Postgres => "PostgreSQL",
            Dialect::MySql => "MySQL",
            Dialect::MariaDb => "MariaDB",
            Dialect::Sqlite => "SQLite",
            Dialect::SqlServer => "SQL Server",
            Dialect::Oracle => "Oracle",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(
            Dialect::Postgres.quote_name("会計.売上明細"),
            r#""会計"."売上明細""#
        );
        assert_eq!(
            Dialect::MySql.quote_name("会計.売上明細"),
            "`会計`.`売上明細`"
        );
        assert_eq!(Dialect::MariaDb.quote_ident("a`b"), "`a``b`");
        assert_eq!(Dialect::Postgres.quote_ident(r#"a"b"#), r#""a""b""#);
        assert_eq!(
            Dialect::SqlServer.quote_name("dbo.売上]明細"),
            "[dbo].[売上]]明細]"
        );
        assert_eq!(
            Dialect::SqlServer.quote_str("O'Brien 東京"),
            "N'O''Brien 東京'"
        );
        assert_eq!(
            Dialect::Oracle.quote_name("sales.売上明細"),
            r#""SALES"."売上明細""#
        );
        assert_eq!(Dialect::Oracle.quote_ident("Sales"), r#""Sales""#);
        assert_eq!(
            Dialect::Oracle.quote_ident("hoppin_copy_注文"),
            r#""HOPPIN_COPY_注文""#
        );
        assert_eq!(Dialect::Oracle.quote_ident("a b"), r#""a b""#);
        assert_eq!(Dialect::Oracle.quote_str(r"C:\x'y"), r"'C:\x''y'");
        // Windows paths keep their backslashes in each dialect's own way.
        let path = r"C:\売上\O'Brien.csv";
        assert_eq!(Dialect::Postgres.quote_str(path), r"'C:\売上\O''Brien.csv'");
        assert_eq!(Dialect::MySql.quote_str(path), r"'C:\\売上\\O''Brien.csv'");
        assert_eq!(
            Dialect::Snowflake.quote_str(path),
            r"'C:\\売上\\O''Brien.csv'"
        );
    }

    #[test]
    fn names() {
        assert_eq!(Dialect::from_name("PostgreSQL"), Some(Dialect::Postgres));
        assert_eq!(Dialect::from_name("mariadb"), Some(Dialect::MariaDb));
        assert_eq!(Dialect::from_name("oracle"), Some(Dialect::Oracle));
        assert_eq!(Dialect::from_name("db2"), None);
        assert_eq!(Dialect::MariaDb.to_string(), "MariaDB");
    }

    #[test]
    fn month_lists() {
        let v = vec!["202611".to_string(), "202612".to_string()];
        assert_eq!(
            Dialect::Postgres.text_list_table(&v),
            "(VALUES ('202611'), ('202612')) m(ym)"
        );
        assert_eq!(
            Dialect::MySql.text_list_table(&v),
            "(SELECT '202611' AS ym UNION ALL SELECT '202612') m"
        );
    }

    #[test]
    fn history_is_utf8mb4_innodb_on_mysql() {
        let sql = Dialect::MariaDb.create_history("`h`");
        assert!(sql.ends_with(") ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"));
        assert!(
            Dialect::Postgres
                .create_history("\"h\"")
                .contains("TIMESTAMPTZ")
        );
    }
}
