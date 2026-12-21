//! `db-query` steps: a query (or a statement) run once per row, with `?`
//! filled in from the row's columns, as Apache Hop's Database join and
//! Execute SQL script (for each row).
//!
//! The values are written into the SQL as quoted literals in the
//! database's own syntax (`'O''Brien'`), so they cannot change the
//! statement. One connection is kept open for the whole run.

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_db::Db;

use crate::transform::{Outcome, Transform};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DbQueryOptions {
    pub url: String,
    /// SQL with `?` for the values of `params`, in order.
    pub query: String,
    /// With `execute`: the SQL is this column's text in each row (`query`
    /// is not used).
    pub query_column: Option<String>,
    /// Columns for the `?`s; `["*"]` = every input column, in order.
    pub params: Vec<String>,
    /// Keep a row the query returns nothing for (its new columns NULL).
    pub outer: bool,
    /// Run the SQL for its effect only: the rows go on unchanged. The SQL
    /// may hold several statements split by `;`; each gets the values from
    /// the first one on.
    pub execute: bool,
    /// Send the script verbatim as a single Snowflake statement.
    pub single_statement: bool,
    /// Keep Hoppin parameter syntax in the SQL as literal text.
    pub literal_sql: bool,
    /// Output only the query's columns (Hop Table input fed by a step).
    pub drop_input: bool,
    /// With `execute`: columns for the number of rows the statements
    /// inserted, updated (MERGE counts here), deleted and read.
    pub inserted: Option<String>,
    pub updated: Option<String>,
    pub deleted: Option<String>,
    pub read: Option<String>,
}

impl DbQueryOptions {
    /// Whether running it can change the database: `execute`, SQL taken
    /// from the rows, or any statement that is not a plain `SELECT` /
    /// `VALUES` (`WITH` included).
    pub fn may_write(&self) -> bool {
        self.execute
            || self.query_column.is_some()
            || statements(&self.query)
                .iter()
                .any(|q| statement_kind(q) != Some(3))
    }

    /// The count columns that are set, in order inserted, updated,
    /// deleted, read (with their slot 0..4).
    pub fn counts(&self) -> Vec<(usize, &str)> {
        [&self.inserted, &self.updated, &self.deleted, &self.read]
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.as_deref().map(|c| (i, c)))
            .collect()
    }
}

/// Each character of `sql` with whether it is SQL code (`false` inside
/// quotes and `--` / `/* */` comments, quote marks included).
fn code_chars(sql: &str) -> Vec<(usize, char, bool)> {
    scan_sql(sql, false).0
}

fn scan_sql(sql: &str, snowflake: bool) -> (Vec<(usize, char, bool)>, bool) {
    #[derive(PartialEq)]
    enum S {
        Code,
        Quote(char),
        Line,
        Block,
        DollarQuote,
    }
    let mut out = Vec::with_capacity(sql.len());
    let mut st = S::Code;
    let mut it = sql.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let next = it.peek().map(|(_, n)| *n);
        let code = match st {
            S::Code => match (c, next) {
                ('$', Some('$')) if snowflake => {
                    st = S::DollarQuote;
                    out.push((i, c, false));
                    let (j, n) = it.next().expect("peeked");
                    out.push((j, n, false));
                    continue;
                }
                ('\'' | '"', _) => {
                    st = S::Quote(c);
                    false
                }
                ('-', Some('-')) => {
                    st = S::Line;
                    false
                }
                ('/', Some('*')) => {
                    st = S::Block;
                    out.push((i, c, false));
                    let (j, n) = it.next().expect("peeked");
                    out.push((j, n, false));
                    continue;
                }
                _ => true,
            },
            S::Quote(q) => {
                if snowflake && q == '\'' && c == '\\' && next.is_some() {
                    out.push((i, c, false));
                    let (j, n) = it.next().expect("peeked");
                    out.push((j, n, false));
                    continue;
                }
                if c == q {
                    st = S::Code;
                }
                false
            }
            S::DollarQuote => {
                if c == '$' && next == Some('$') {
                    st = S::Code;
                    out.push((i, c, false));
                    let (j, n) = it.next().expect("peeked");
                    out.push((j, n, false));
                    continue;
                }
                false
            }
            S::Line => {
                if c == '\n' {
                    st = S::Code;
                }
                false
            }
            S::Block => {
                if c == '*' && next == Some('/') {
                    st = S::Code;
                    out.push((i, c, false));
                    let (j, n) = it.next().expect("peeked");
                    out.push((j, n, false));
                    continue;
                }
                false
            }
        };
        out.push((i, c, code));
    }
    (out, matches!(st, S::Code | S::Line))
}

/// Which count a statement adds to: 0 insert, 1 update / merge, 2 delete,
/// 3 select; `None` for anything else (DDL, …). Comments and a leading
/// `WITH …` are skipped.
fn statement_kind(sql: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut word = String::new();
    let mut words = Vec::new();
    for (_, c, code) in code_chars(sql) {
        if code {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                c if (c.is_alphanumeric() || c == '_') && depth == 0 => {
                    word.push(c);
                    continue;
                }
                _ => {}
            }
        }
        if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    let mut first = true;
    for w in words {
        let kind = match w.to_ascii_lowercase().as_str() {
            "insert" => Some(0),
            "update" | "merge" => Some(1),
            "delete" => Some(2),
            "select" | "values" => Some(3),
            "with" if first => {
                first = false;
                continue;
            }
            _ if first => None,
            _ => continue,
        };
        return kind;
    }
    None
}

pub struct DbQuery {
    step: String,
    o: DbQueryOptions,
    rt: Option<tokio::runtime::Runtime>,
    db: Option<Db>,
    snowflake: Option<hoppin_snowflake::SnowflakeSession>,
    pi: Vec<usize>,
    types: Vec<DataType>,
    qi: Option<usize>,
}

impl DbQuery {
    pub fn new(step: &str, o: DbQueryOptions) -> DbQuery {
        DbQuery {
            step: step.to_string(),
            o,
            rt: None,
            db: None,
            snowflake: None,
            pi: Vec::new(),
            types: Vec::new(),
            qi: None,
        }
    }

    fn err(&self, row: Option<u64>, m: String) -> DataError {
        let loc = match row {
            Some(r) => Location::default().with_row(r),
            None => Location::default(),
        };
        DataError::new(loc, format!("step `{}` (db-query): {m}", self.step))
    }

    /// The SQL with each `?` replaced by a literal (outside quotes).
    fn fill(&self, values: &[Value]) -> Result<String, String> {
        self.fill_sql(&self.o.query, values, false)
    }

    /// `sql` with `?`s filled; `lenient` allows fewer `?` than values.
    fn fill_sql(&self, sql: &str, values: &[Value], lenient: bool) -> Result<String, String> {
        let d = self
            .db
            .as_ref()
            .map(|d| d.dialect())
            .ok_or("not connected")?;
        let mut out = String::with_capacity(sql.len() + 16);
        let mut next = values.iter();
        for (_, c, code) in code_chars(sql) {
            if !(code && c == '?') {
                out.push(c);
                continue;
            }
            let v = next.next().ok_or_else(|| {
                format!(
                    "the query has more `?` than `params` ({})",
                    self.o.params.len()
                )
            })?;
            out.push_str(&match v {
                Value::Null => "NULL".to_string(),
                Value::Int(n) => n.to_string(),
                Value::Float(f) if f.is_finite() => f.to_string(),
                Value::Decimal(_) => v.to_string(),
                Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
                other => d.quote_str(&other.to_string()),
            });
        }
        if !lenient && next.next().is_some() {
            return Err(format!(
                "`params` has {} columns but the query has fewer `?`",
                self.o.params.len()
            ));
        }
        Ok(out)
    }
}

impl Transform for DbQuery {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if self.o.single_statement
            && (self.o.url != "snowflake://" || !self.o.execute || !self.o.params.is_empty())
        {
            return Err(self.err(
                None,
                "single-statement requires a Snowflake execute step without params".into(),
            ));
        }
        if self.o.params.len() == 1 && self.o.params[0] == "*" {
            self.o.params = input.fields.iter().map(|f| f.name.clone()).collect();
        }
        self.pi = self
            .o
            .params
            .iter()
            .map(|c| {
                input.index_of(c).ok_or_else(|| {
                    self.err(
                        None,
                        format!("params: {}", crate::suggest::unknown_column(c, input)),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        let rt = crate::db_step::runtime().map_err(|e| self.err(None, e))?;
        if self.o.url == "snowflake://" {
            if !self.o.execute {
                return Err(self.err(None, "Snowflake db-query currently supports execute = true; use db-input for a query".into()));
            }
            if !self.o.counts().is_empty() {
                return Err(self.err(
                    None,
                    "Snowflake db-query does not yet support row count columns".into(),
                ));
            }
            let config = hoppin_snowflake::SnowflakeConfig::from_env()
                .map_err(|e| self.err(None, e.to_string()))?;
            self.snowflake = Some(
                rt.block_on(hoppin_snowflake::connect(&config))
                    .map_err(|e| self.err(None, e.to_string()))?,
            );
        } else {
            let db = rt
                .block_on(crate::db_step::connect(&self.o.url))
                .map_err(|e| self.err(None, e))?;
            self.db = Some(db);
        }
        self.rt = Some(rt);
        if let Some(c) = &self.o.query_column {
            self.qi = Some(input.index_of(c).ok_or_else(|| {
                self.err(
                    None,
                    format!("query-column: {}", crate::suggest::unknown_column(c, input)),
                )
            })?);
        }
        if self.o.execute {
            let mut fields = if self.o.drop_input {
                Vec::new()
            } else {
                input.fields.clone()
            };
            for (_, c) in self.o.counts() {
                if fields.iter().any(|f| f.name == c) {
                    return Err(self.err(
                        None,
                        format!(
                            "the rows already have a column `{c}`; pick another name for the count"
                        ),
                    ));
                }
                fields.push(Field::new(c, DataType::Integer));
            }
            return Ok(Schema::new(fields));
        }
        // The result's columns: the query with NULL for every value.
        let nulls = vec![Value::Null; self.pi.len()];
        let sql = self.fill(&nulls).map_err(|e| self.err(None, e))?;
        let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
            unreachable!("connected above")
        };
        let described = rt.block_on(db.describe(&sql)).map_err(|e| {
            DataError::new(
                Location::default(),
                format!(
                    "step `{}` (db-query): cannot read the columns of the query: {e}",
                    self.step
                ),
            )
        })?;
        let mut fields = if self.o.drop_input {
            Vec::new()
        } else {
            input.fields.clone()
        };
        self.types.clear();
        for f in described.fields {
            if fields.iter().any(|x| x.name == f.name) {
                return Err(self.err(
                    None,
                    format!(
                        "the query returns a column `{}` the rows already have; rename it in the query (AS)",
                        f.name
                    ),
                ));
            }
            self.types.push(f.ty);
            fields.push(Field::new(f.name, f.ty));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let values: Vec<Value> = self.pi.iter().map(|&i| row.values[i].clone()).collect();
        if self.o.execute && self.snowflake.is_some() {
            use hoppin_snowflake::Executor;
            let script = match self.qi {
                Some(i) => match &row.values[i] {
                    Value::Null => String::new(),
                    value => value.to_string(),
                },
                None => self.o.query.clone(),
            };
            if self.o.single_statement {
                let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
                    return Err(self.err(Some(row.row), "not connected".into()));
                };
                rt.block_on(session.execute(&script)).map_err(|e| {
                    DataError::new(
                        Location::default().with_row(row.row),
                        format!("step `{}` (db-query): {e}", self.step),
                    )
                })?;
                let mut result = row;
                if self.o.drop_input {
                    result.values.clear();
                }
                return Ok(Outcome::Keep(result));
            }
            let parts = snowflake_statements(&script).map_err(|e| self.err(Some(row.row), e))?;
            if parts.iter().any(|(_, count)| *count > values.len()) {
                return Err(self.err(
                    Some(row.row),
                    format!("the query has more `?` than `params` ({})", values.len()),
                ));
            }
            for (sql, count) in parts {
                let binds = values
                    .iter()
                    .take(count)
                    .map(|v| match v {
                        Value::Null => None,
                        value => Some(value.to_string()),
                    })
                    .collect();
                let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
                    return Err(self.err(Some(row.row), "not connected".into()));
                };
                let result = if count == 0 {
                    rt.block_on(session.execute(sql))
                } else {
                    rt.block_on(session.execute_bound(sql, binds))
                };
                if let Err(error) = result {
                    let rollback = rt.block_on(session.execute("ROLLBACK"));
                    let reason = match rollback {
                        Ok(()) => error.to_string(),
                        Err(rollback) => format!("{error}; rollback failed: {rollback}"),
                    };
                    return Err(self.err(Some(row.row), reason));
                }
            }
            let mut result = row;
            if self.o.drop_input {
                result.values.clear();
            }
            return Ok(Outcome::Keep(result));
        }
        if self.o.execute {
            let mut sqls = Vec::new();
            let from_row;
            let script = match self.qi {
                Some(i) => {
                    from_row = match &row.values[i] {
                        Value::Null => String::new(),
                        v => v.to_string(),
                    };
                    &from_row
                }
                None => &self.o.query,
            };
            for part in statements(script) {
                sqls.push(
                    self.fill_sql(part, &values, true)
                        .map_err(|e| self.err(Some(row.row), e))?,
                );
            }
            let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
                return Err(self.err(Some(row.row), "not connected".into()));
            };
            let counted = !self.o.counts().is_empty();
            let mut n = [0i64; 4];
            for sql in sqls {
                let res = if counted {
                    rt.block_on(db.execute_count(&sql))
                } else {
                    rt.block_on(db.execute(&sql)).map(|_| 0)
                };
                let changed = res.map_err(|e| {
                    DataError::new(
                        Location::default().with_row(row.row),
                        format!("step `{}` (db-query): {e}", self.step),
                    )
                })?;
                if let Some(k) = statement_kind(&sql) {
                    n[k] += changed as i64;
                }
            }
            let mut r = row;
            if self.o.drop_input {
                r.values.clear();
            }
            for (k, _) in self.o.counts() {
                r.values.push(Value::Int(n[k]));
            }
            return Ok(Outcome::Keep(r));
        }
        let sql = self.fill(&values).map_err(|e| self.err(Some(row.row), e))?;
        let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
            return Err(self.err(Some(row.row), "not connected".into()));
        };
        let found = rt.block_on(db.query_text(&sql)).map_err(|e| {
            DataError::new(
                Location::default().with_row(row.row),
                format!("step `{}` (db-query): {e}", self.step),
            )
        })?;
        if found.is_empty() {
            if !self.o.outer {
                return Ok(Outcome::Skip);
            }
            let mut r = row;
            if self.o.drop_input {
                r.values.clear();
            }
            r.values
                .extend(std::iter::repeat_n(Value::Null, self.types.len()));
            return Ok(Outcome::Keep(r));
        }
        let mut out = Vec::with_capacity(found.len());
        for texts in found {
            let mut r = row.clone();
            if self.o.drop_input {
                r.values.clear();
            }
            for (t, ty) in texts.into_iter().zip(&self.types) {
                r.values.push(match t {
                    None => Value::Null,
                    Some(t) => crate::transform::cast(&Value::Text(t), *ty)
                        .map_err(|e| self.err(Some(row.row), e))?,
                });
            }
            out.push(r);
        }
        Ok(if out.len() == 1 {
            Outcome::Keep(out.pop().unwrap_or(row))
        } else {
            Outcome::Many(out)
        })
    }
}

/// The statements of a script: split on `;` outside quotes and comments,
/// blanks left out.
fn statements(sql: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c, code) in code_chars(sql) {
        if code && c == ';' {
            out.push(&sql[start..i]);
            start = i + 1;
        }
    }
    out.push(&sql[start..]);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// Split Snowflake statements and count their positional placeholders
/// before any SQL is sent to the session.
fn snowflake_statements(sql: &str) -> Result<Vec<(&str, usize)>, String> {
    let (chars, complete) = scan_sql(sql, true);
    if !complete {
        return Err("unterminated quote or comment in Snowflake SQL".into());
    }
    let mut parts = Vec::new();
    let (mut start, mut count, mut has_sql) = (0, 0, false);
    for (i, ch, code) in chars {
        if !code {
            continue;
        }
        match ch {
            ';' => {
                if has_sql {
                    parts.push((sql[start..i].trim(), count));
                }
                (start, count, has_sql) = (i + 1, 0, false);
            }
            '?' => {
                count += 1;
                has_sql = true;
            }
            ch if !ch.is_whitespace() => has_sql = true,
            _ => {}
        }
    }
    if has_sql {
        parts.push((sql[start..].trim(), count));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowflake_script_splits_between_statements_only() {
        let sql = r#"BEGIN TRANSACTION;
 EXECUTE IMMEDIATE $$ BEGIN RETURN 'one;two?'; END; $$;
 SELECT $1, 'escaped\';quote?', ?;
 COMMIT; -- comment only"#;
        let parts = snowflake_statements(sql).unwrap();
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts[1],
            ("EXECUTE IMMEDIATE $$ BEGIN RETURN 'one;two?'; END; $$", 0)
        );
        assert_eq!(parts[2].1, 1);
        assert_eq!(parts[3], ("COMMIT", 0));
        assert!(snowflake_statements("BEGIN; EXECUTE IMMEDIATE $$ BEGIN RETURN 1;").is_err());
    }

    #[test]
    fn live_snowflake_bound_execute_preserves_input() {
        use hoppin_snowflake::Executor;
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let table = format!("HOPPIN_SQL_TEST_{:016X}", fastrand::u64(..));
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            table: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let rt = crate::db_step::runtime().unwrap();
                rt.block_on(async {
                    if let Ok(mut session) = hoppin_snowflake::connect(&self.config).await {
                        let _ = session
                            .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                            .await;
                    }
                });
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            table: table.clone(),
        };
        let rt = crate::db_step::runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        rt.block_on(session.execute(&format!("CREATE TABLE {table} (V VARCHAR)")))
            .unwrap();
        let mut query = DbQuery::new(
            "insert",
            DbQueryOptions {
                url: "snowflake://".into(),
                query: format!("INSERT INTO {table}(V) VALUES (?)"),
                params: vec!["value".into()],
                execute: true,
                ..DbQueryOptions::default()
            },
        );
        query
            .output_schema(&Schema::new(vec![Field::new("value", DataType::String)]))
            .unwrap();
        let value = "日本語 ' ); DROP TABLE t; -- ?";
        query
            .apply(Row {
                row: 1,
                values: vec![Value::Text(value.into())],
            })
            .unwrap();
        let rows = rt
            .block_on(session.query_strings(&format!("SELECT V FROM {table}")))
            .unwrap()
            .unwrap();
        assert_eq!(rows, vec![value]);
        let pipeline = format!(
            r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["value"]
rows = [["京都"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
query = "INSERT INTO {table} (V) VALUES (?)"
params = ["value"]
execute = true
"#
        );
        let def = crate::definition::parse(&pipeline).unwrap();
        crate::runner::run(&def, &crate::runner::RunOptions::default()).unwrap();
        let count = rt
            .block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE V = '京都'")))
            .unwrap();
        assert_eq!(count, 1);
        query.o.query = "SELECT $$semi;colon$$".into();
        assert!(
            query
                .apply(Row {
                    row: 2,
                    values: vec![Value::Null]
                })
                .is_err()
        );
    }

    #[test]
    fn fills_question_marks_outside_quotes() {
        let rt = crate::db_step::runtime().unwrap();
        let db = rt
            .block_on(crate::db_step::connect("sqlite::memory:"))
            .unwrap();
        let mut q = DbQuery::new(
            "q",
            DbQueryOptions {
                url: String::new(),
                query: "SELECT '?' AS a, ? AS b, ? AS c WHERE x = ?".into(),
                params: vec!["b".into(), "c".into(), "d".into()],
                ..Default::default()
            },
        );
        q.db = Some(db);
        assert_eq!(
            q.fill(&[Value::Text("O'Brien".into()), Value::Int(3), Value::Null])
                .unwrap(),
            "SELECT '?' AS a, 'O''Brien' AS b, 3 AS c WHERE x = NULL"
        );
        assert!(q.fill(&[Value::Int(1)]).unwrap_err().contains("more `?`"));
        assert_eq!(
            statement_kind("-- MERGE\n insert into t values (1)"),
            Some(0)
        );
        assert_eq!(
            statement_kind("WITH s AS (SELECT 1) UPDATE t SET a = 1 FROM s"),
            Some(1)
        );
        assert_eq!(statement_kind("merge into t using s on (1=1)"), Some(1));
        assert_eq!(statement_kind("CREATE TABLE t (a int)"), None);
        assert_eq!(
            statements("insert into t values ('a;b', ?);\n delete from t;\n"),
            vec!["insert into t values ('a;b', ?)", "\n delete from t"]
        );
        assert_eq!(
            statements("-- it's; done\nselect 1;/* a;\n\"b */ delete from t"),
            vec!["-- it's; done\nselect 1", "/* a;\n\"b */ delete from t"]
        );
        assert_eq!(statement_kind("/* \"License\" */ insert into t"), Some(0));
    }
}
