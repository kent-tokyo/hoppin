//! `db-query` steps: a query (or a statement) run once per row, with `?`
//! filled in from the row's columns, as Apache Hop's Database join and
//! Execute SQL script (for each row).
//!
//! The values are written into the SQL as quoted literals in the
//! database's own syntax (`'O''Brien'`), so they cannot change the
//! statement. One connection is kept open for the whole run.

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_db::Db;

use crate::transform::{Commit, Outcome, Rows, Transform};

mod copy;
mod sql;
use copy::checked_snowflake_copy;
#[cfg(test)]
use copy::{CheckedCopySession, validate_copy_report};
pub use copy::{checked_copy_source, protect_copy_no_purge};
use sql::{
    code_chars, joins, mysql_commits, mysql_written, scan_sql, snowflake_statements,
    statement_kind, statements, view_names,
};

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
    /// Use only the first row the query returns.
    pub first_row: bool,
    /// Run the SQL for its effect only: the rows go on unchanged. The SQL
    /// may hold several statements split by `;`; each gets the values from
    /// the first one on.
    pub execute: bool,
    /// Send the script verbatim as a single Snowflake statement.
    pub single_statement: bool,
    /// With `execute`: every row's statements in one transaction, committed
    /// when the run succeeds (PostgreSQL, SQLite, MySQL and MariaDB).
    pub transaction: bool,
    /// With `transaction` on PostgreSQL: send the statements of this many
    /// rows in one round trip (0 = each statement on its own). Rows go on
    /// before their statements run; an error still names its row.
    pub batch_size: usize,
    /// Keep Hoppin parameter syntax in the SQL as literal text.
    pub literal_sql: bool,
    /// If present, require a positive expected row count for a guarded Snowflake COPY.
    pub copy_expected_rows: Option<String>,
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
            // Taking a value moves a sequence on.
            || self.query.to_ascii_lowercase().contains("nextval")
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

pub struct DbQuery {
    step: String,
    o: DbQueryOptions,
    rt: Option<tokio::runtime::Runtime>,
    db: Option<Db>,
    snowflake: Option<hoppin_snowflake::SnowflakeSession>,
    pi: Vec<usize>,
    types: Vec<DataType>,
    qi: Option<usize>,
    /// A transaction is open on `db`.
    open: bool,
    /// Tables a MySQL transaction writes that were found able to roll back.
    checked: std::collections::HashSet<(Option<String>, String)>,
    /// With `batch_size`: the rows not yet sent and their statements.
    batch: Vec<(u64, Vec<String>)>,
    batch_bytes: usize,
}

/// A batch is also sent once its SQL is this long.
const BATCH_BYTES: usize = 4 << 20;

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
            open: false,
            checked: Default::default(),
            batch: Vec::new(),
            batch_bytes: 0,
        }
    }

    /// Refuses, before anything is written, what MySQL or MariaDB would keep
    /// although the transaction is rolled back: a statement that commits, or
    /// a write to a table without transactions.
    fn stays_in_transaction(&mut self, sqls: &[String]) -> Result<(), String> {
        if let Some(why) = sqls.iter().find_map(|s| mysql_commits(s)) {
            return Err(format!("with `transaction = true`: {why}"));
        }
        let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
            return Err("not connected".into());
        };
        for table in sqls.iter().flat_map(|s| mysql_written(s)) {
            if !self.checked.contains(&table) {
                rt.block_on(rolls_back(db, &table))?;
                self.checked.insert(table);
            }
        }
        Ok(())
    }

    /// Sends the waiting statements. When one fails, they are run again one
    /// by one from a savepoint to find its row and report it as if each had
    /// been sent alone.
    fn flush(&mut self) -> Result<(), DataError> {
        let batch = std::mem::take(&mut self.batch);
        self.batch_bytes = 0;
        let Some(first) = batch.first().map(|b| b.0) else {
            return Ok(());
        };
        let step = self.step.clone();
        let fail = |row: u64, e: hoppin_db::DbError| {
            DataError::new(
                Location::default().with_row(row),
                format!("step `{step}` (db-query): {e}"),
            )
        };
        let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
            return Err(self.err(Some(first), "not connected".into()));
        };
        let all: Vec<&str> = batch
            .iter()
            .flat_map(|b| b.1.iter().map(String::as_str))
            .collect();
        rt.block_on(db.execute("SAVEPOINT hoppin_batch"))
            .map_err(|e| fail(first, e))?;
        if let Err(e) = rt.block_on(db.execute(&all.join("\n;\n"))) {
            rt.block_on(db.execute("ROLLBACK TO SAVEPOINT hoppin_batch"))
                .map_err(|_| fail(first, e))?;
            for (row, sqls) in &batch {
                for sql in sqls {
                    rt.block_on(db.execute(sql)).map_err(|e| fail(*row, e))?;
                }
            }
        }
        rt.block_on(db.execute("RELEASE SAVEPOINT hoppin_batch"))
            .map_err(|e| fail(first, e))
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

impl DbQuery {
    /// The input's columns (unless dropped), then the query's.
    fn lookup_schema(&mut self, input: &Schema, described: Schema) -> Result<Schema, DataError> {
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

    /// The input row joined with each row found, or with NULLs (`outer`).
    fn join_found(&self, row: Row, mut found: Vec<Vec<Value>>) -> Outcome {
        if self.o.first_row {
            found.truncate(1);
        }
        let base = |mut r: Row| {
            if self.o.drop_input {
                r.values.clear();
            }
            r
        };
        if found.is_empty() {
            if !self.o.outer {
                return Outcome::Skip;
            }
            let mut r = base(row);
            r.values
                .extend(std::iter::repeat_n(Value::Null, self.types.len()));
            return Outcome::Keep(r);
        }
        let mut out = Vec::with_capacity(found.len());
        for values in found {
            let mut r = base(row.clone());
            r.values.extend(values);
            out.push(r);
        }
        if out.len() == 1 {
            Outcome::Keep(out.remove(0))
        } else {
            Outcome::Many(out)
        }
    }

    fn snowflake_rows(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
    ) -> Result<(Schema, Vec<Vec<Value>>), String> {
        let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
            return Err("not connected".into());
        };
        let mut sink = Collected::default();
        rt.block_on(session.query_bound(sql, binds, &mut sink))
            .map_err(|e| e.to_string())?;
        Ok((
            sink.schema.unwrap_or_else(|| Schema::new(Vec::new())),
            sink.rows,
        ))
    }
}

/// The rows of one Snowflake query.
#[derive(Default)]
struct Collected {
    schema: Option<Schema>,
    rows: Vec<Vec<Value>>,
}

impl hoppin_core::data::RecordSink for Collected {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.schema = Some(schema.clone());
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.rows.push(row.values.clone());
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
}

/// A Snowflake lookup must be one `SELECT` with a `?` for each parameter:
/// it runs for every row, and once to read its columns, so it may not
/// change anything.
fn lookup_sql(sql: &str, params: usize) -> Result<String, String> {
    match snowflake_statements(sql)?.as_slice() {
        [(sql, count)] if statement_kind(sql) == Some(3) && !sql.contains("->>") => {
            if *count != params {
                return Err(format!(
                    "the query has {count} `?` but `params` has {params} columns"
                ));
            }
            Ok(sql.to_string())
        }
        _ => Err(
            "a Snowflake lookup is one SELECT statement; use execute = true to change data".into(),
        ),
    }
}

/// Rows a change reports: Snowflake answers with columns such as
/// `number of rows inserted`.
fn changed_rows(schema: &Schema, rows: &[Vec<Value>]) -> i64 {
    let mut total = 0;
    for (i, field) in schema.fields.iter().enumerate() {
        if field
            .name
            .to_ascii_lowercase()
            .starts_with("number of rows")
        {
            total += rows
                .iter()
                .filter_map(|r| r.get(i))
                .filter_map(|v| v.to_string().parse::<i64>().ok())
                .sum::<i64>();
        }
    }
    total
}

impl Transform for DbQuery {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if let Some(expected) = self.o.copy_expected_rows.as_deref()
            && (!hoppin_snowflake::is_url(&self.o.url)
                || !self.o.execute
                || self.o.query_column.is_some()
                || !self.o.params.is_empty()
                || expected.parse::<u64>().ok().filter(|n| *n > 0).is_none()
                || checked_copy_source(&self.o.query).is_err())
        {
            return Err(self.err(None, "copy-expected-rows requires one direct Snowflake COPY and a positive expected row count".into()));
        }
        if self.o.single_statement
            && (!hoppin_snowflake::is_url(&self.o.url)
                || !self.o.execute
                || !self.o.params.is_empty())
        {
            return Err(self.err(
                None,
                "single-statement requires a Snowflake execute step without params".into(),
            ));
        }
        if self.o.transaction
            && (!self.o.execute
                || !["postgres:", "postgresql:", "sqlite:", "mysql:", "mariadb:"]
                    .iter()
                    .any(|s| self.o.url.starts_with(s)))
        {
            return Err(self.err(
                None,
                "transaction requires execute on PostgreSQL, SQLite, MySQL or MariaDB".into(),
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
        if hoppin_snowflake::is_url(&self.o.url) {
            if !self.o.counts().is_empty()
                && (self.o.single_statement || self.o.copy_expected_rows.is_some())
            {
                return Err(self.err(
                    None,
                    "row count columns cannot be used with single-statement or copy-expected-rows"
                        .into(),
                ));
            }
            // Without `execute`, nothing may change: each SQL is checked.
            if !self.o.execute && self.o.query_column.is_none() {
                lookup_sql(&self.o.query, self.pi.len()).map_err(|e| self.err(None, e))?;
            }
            let config = hoppin_snowflake::SnowflakeConfig::from_url(&self.o.url)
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
        if self.snowflake.is_some() {
            if self.qi.is_some() {
                return Err(self.err(
                    None,
                    "a Snowflake lookup cannot take its query from a column".into(),
                ));
            }
            let sql = lookup_sql(&self.o.query, self.pi.len()).map_err(|e| self.err(None, e))?;
            let (described, _) = self
                .snowflake_rows(&sql, vec![None; self.pi.len()])
                .map_err(|e| {
                    self.err(None, format!("cannot read the columns of the query: {e}"))
                })?;
            return self.lookup_schema(input, described);
        }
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
        self.lookup_schema(input, described)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let values: Vec<Value> = self.pi.iter().map(|&i| row.values[i].clone()).collect();
        if !self.o.execute && self.snowflake.is_some() {
            let sql =
                lookup_sql(&self.o.query, values.len()).map_err(|e| self.err(Some(row.row), e))?;
            let binds = values
                .iter()
                .map(|v| match v {
                    Value::Null => None,
                    value => Some(value.to_string()),
                })
                .collect();
            let (_, found) = self
                .snowflake_rows(&sql, binds)
                .map_err(|e| self.err(Some(row.row), e))?;
            return Ok(self.join_found(row, found));
        }
        if self.o.execute && self.snowflake.is_some() {
            use hoppin_snowflake::Executor;
            let script = match self.qi {
                Some(i) => match &row.values[i] {
                    Value::Null => String::new(),
                    value => value.to_string(),
                },
                None => self.o.query.clone(),
            };
            if let Some(expected) = self.o.copy_expected_rows.as_deref() {
                let expected = expected.parse::<u64>().map_err(|_| {
                    self.err(Some(row.row), "invalid COPY expected row count".into())
                })?;
                let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
                    return Err(self.err(Some(row.row), "not connected".into()));
                };
                rt.block_on(checked_snowflake_copy(session, &script, expected))
                    .map_err(|error| {
                        DataError::new(
                            Location::default().with_row(row.row),
                            format!("step `{}` (db-query): {error}", self.step),
                        )
                    })?;
                let mut result = row;
                if self.o.drop_input {
                    result.values.clear();
                }
                return Ok(Outcome::Keep(result));
            }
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
            let counted = !self.o.counts().is_empty();
            let mut n = [0i64; 4];
            for (sql, count) in parts {
                let binds: Vec<Option<String>> = values
                    .iter()
                    .take(count)
                    .map(|v| match v {
                        Value::Null => None,
                        value => Some(value.to_string()),
                    })
                    .collect();
                let result = if counted {
                    self.snowflake_rows(sql, binds).map(|(schema, rows)| {
                        if let Some(k) = statement_kind(sql) {
                            n[k] += if k == 3 {
                                rows.len() as i64
                            } else {
                                changed_rows(&schema, &rows)
                            };
                        }
                    })
                } else {
                    let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
                        return Err(self.err(Some(row.row), "not connected".into()));
                    };
                    if count == 0 {
                        rt.block_on(session.execute(sql))
                    } else {
                        rt.block_on(session.execute_bound(sql, binds))
                    }
                    .map_err(|e| e.to_string())
                };
                if let Err(error) = result {
                    let (Some(rt), Some(session)) = (&self.rt, &mut self.snowflake) else {
                        return Err(self.err(Some(row.row), error));
                    };
                    let rollback = rt.block_on(session.execute("ROLLBACK"));
                    let reason = match rollback {
                        Ok(()) => error,
                        Err(rollback) => format!("{error}; rollback failed: {rollback}"),
                    };
                    return Err(self.err(Some(row.row), reason));
                }
            }
            let mut result = row;
            if self.o.drop_input {
                result.values.clear();
            }
            for (k, _) in self.o.counts() {
                result.values.push(Value::Int(n[k]));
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
            if self.o.transaction
                && ["mysql:", "mariadb:"]
                    .iter()
                    .any(|s| self.o.url.starts_with(s))
            {
                self.stays_in_transaction(&sqls)
                    .map_err(|why| self.err(Some(row.row), why))?;
            }
            let (Some(rt), Some(db)) = (&self.rt, &mut self.db) else {
                return Err(self.err(Some(row.row), "not connected".into()));
            };
            if self.o.transaction && !self.open {
                rt.block_on(db.execute("BEGIN"))
                    .map_err(|e| self.err(Some(row.row), e.to_string()))?;
                self.open = true;
            }
            if self.o.batch_size > 0 && self.o.url.starts_with("postgres") {
                if sqls.iter().all(|s| joins(s)) {
                    self.batch_bytes += sqls.iter().map(String::len).sum::<usize>();
                    self.batch.push((row.row, sqls));
                    if self.batch.len() >= self.o.batch_size || self.batch_bytes >= BATCH_BYTES {
                        self.flush()?;
                    }
                    let mut r = row;
                    if self.o.drop_input {
                        r.values.clear();
                    }
                    return Ok(Outcome::Keep(r));
                }
                // A statement that must be sent alone, after those before it.
                self.flush()?;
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
        let mut typed = Vec::with_capacity(found.len());
        for texts in found {
            let mut values = Vec::with_capacity(self.types.len());
            for (t, ty) in texts.into_iter().zip(&self.types) {
                values.push(match t {
                    None => Value::Null,
                    Some(t) => crate::transform::cast(&Value::Text(t), *ty)
                        .map_err(|e| self.err(Some(row.row), e))?,
                });
            }
            typed.push(values);
        }
        Ok(self.join_found(row, typed))
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        self.flush()?;
        Ok(Box::new(std::iter::empty()))
    }

    fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        if !std::mem::take(&mut self.open) {
            return None;
        }
        Some(Box::new(Transaction {
            step: self.step.clone(),
            rt: self.rt.take()?,
            db: self.db.take()?,
        }))
    }
}

/// Fails when `table` is of an engine without transactions, such as MyISAM,
/// or is a view over such a table (a write through it could not be undone).
/// A name that is neither (an alias) passes, and so does a view whose
/// definition the user may not see (`SHOW VIEW`).
async fn rolls_back(db: &mut Db, table: &(Option<String>, String)) -> Result<(), String> {
    let dialect = db.dialect();
    let mut left = vec![table.clone()];
    let mut seen = std::collections::HashSet::new();
    while let Some(next) = left.pop() {
        if !seen.insert(next.clone()) {
            continue;
        }
        let (schema, name) = &next;
        let schema = schema
            .as_deref()
            .map_or_else(|| "DATABASE()".to_owned(), |s| dialect.quote_str(s));
        let sql = format!(
            "SELECT CASE WHEN e.TRANSACTIONS <> 'YES' THEN t.ENGINE END, v.VIEW_DEFINITION \
             FROM information_schema.TABLES t \
             LEFT JOIN information_schema.ENGINES e ON e.ENGINE = t.ENGINE \
             LEFT JOIN information_schema.VIEWS v \
               ON v.TABLE_SCHEMA = t.TABLE_SCHEMA AND v.TABLE_NAME = t.TABLE_NAME \
             WHERE t.TABLE_SCHEMA = {schema} AND t.TABLE_NAME = {}",
            dialect.quote_str(name)
        );
        let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
        let Some(row) = rows.first() else {
            continue;
        };
        if let Some(engine) = row.first().and_then(Option::as_deref) {
            let written = &table.1;
            let through = if &next == table {
                String::new()
            } else {
                format!(" (read by the view `{written}`)")
            };
            return Err(format!(
                "with `transaction = true`: table `{name}`{through} uses {engine}, which cannot \
                 roll back; change it with ALTER TABLE ... ENGINE=InnoDB"
            ));
        }
        if let Some(definition) = row.get(1).and_then(Option::as_deref) {
            left.extend(
                view_names(definition)
                    .into_iter()
                    .map(|(s, n)| (Some(s), n)),
            );
        }
    }
    Ok(())
}

/// The open transaction of a `db-query` step: dropped without a commit, the
/// connection closes and the database rolls it back.
struct Transaction {
    step: String,
    rt: tokio::runtime::Runtime,
    db: Db,
}

impl Commit for Transaction {
    fn commit(mut self: Box<Self>) -> Result<(), String> {
        self.rt
            .block_on(self.db.execute("COMMIT"))
            .map_err(|e| format!("step `{}` (db-query): commit: {e}", self.step))
    }
}

#[cfg(test)]
#[path = "../tests/unit/db_query_tests.rs"]
mod tests;
