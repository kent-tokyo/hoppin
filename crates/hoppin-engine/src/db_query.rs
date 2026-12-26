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

mod copy;
mod sql;
use copy::checked_snowflake_copy;
#[cfg(test)]
use copy::{CheckedCopySession, validate_copy_report};
pub use copy::{checked_copy_source, protect_copy_no_purge};
use sql::{code_chars, scan_sql, snowflake_statements, statement_kind, statements};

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
        if let Some(expected) = self.o.copy_expected_rows.as_deref()
            && (self.o.url != "snowflake://"
                || !self.o.execute
                || self.o.query_column.is_some()
                || !self.o.params.is_empty()
                || expected.parse::<u64>().ok().filter(|n| *n > 0).is_none()
                || checked_copy_source(&self.o.query).is_err())
        {
            return Err(self.err(None, "copy-expected-rows requires one direct Snowflake COPY and a positive expected row count".into()));
        }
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

#[cfg(test)]
#[path = "../tests/unit/db_query_tests.rs"]
mod tests;
