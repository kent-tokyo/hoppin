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
    fn join_found(&self, row: Row, found: Vec<Vec<Value>>) -> Outcome {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowflake_lookups_are_single_selects() {
        assert_eq!(
            lookup_sql("SELECT A FROM T WHERE ID = ?;", 1).unwrap(),
            "SELECT A FROM T WHERE ID = ?"
        );
        for sql in [
            "DELETE FROM T",
            "SELECT 1; DELETE FROM T",
            "SELECT 1 ->> DELETE FROM T",
        ] {
            assert!(lookup_sql(sql, 0).is_err(), "{sql}");
        }
        assert!(lookup_sql("SELECT ?", 0).is_err());
    }

    #[test]
    fn change_counts_come_from_the_result_columns() {
        let schema = Schema::new(vec![
            Field::new("number of rows inserted", DataType::Integer),
            Field::new("number of rows updated", DataType::Integer),
        ]);
        let rows = vec![vec![Value::Decimal("2".into()), Value::Decimal("3".into())]];
        assert_eq!(changed_rows(&schema, &rows), 5);
    }

    #[test]
    fn guarded_copy_never_disables_itself_for_empty_or_invalid_count() {
        let query = "COPY INTO T FROM 's3://bucket/data.csv' PURGE = FALSE";
        for expected in ["", " ", "0", "-1", "1.0", "18446744073709551616"] {
            let mut step = DbQuery::new(
                "copy",
                DbQueryOptions {
                    url: "snowflake://".into(),
                    query: query.into(),
                    execute: true,
                    copy_expected_rows: Some(expected.into()),
                    ..Default::default()
                },
            );
            let error = step.output_schema(&Schema::new(Vec::new())).unwrap_err();
            assert!(
                error.to_string().contains("positive expected row count"),
                "{expected:?}: {error}"
            );
        }
    }

    #[test]
    fn guarded_copy_requires_unambiguous_top_level_purge_false() {
        let base = "COPY INTO T FROM 's3://bucket/path/data.csv'";
        assert!(checked_copy_source(base).is_err());
        let protected = protect_copy_no_purge(base).unwrap();
        assert_eq!(protected, format!("{base} PURGE = FALSE"));
        assert_eq!(
            checked_copy_source(&protected).unwrap(),
            "s3://bucket/path/data.csv"
        );
        for suffix in [
            "PURGE=TRUE",
            "purge = true",
            "PURGE='FALSE'",
            "PURGE='TRUE' FALSE",
            "PURGE = $VALUE",
            "PURGE=FALSE PURGE=TRUE",
            "PURGE=FALSE PURGE=FALSE",
            "PURGE=(FALSE)",
            "FILE_FORMAT=(TYPE=CSV PURGE=FALSE",
        ] {
            let sql = format!("{base} {suffix}");
            assert!(protect_copy_no_purge(&sql).is_err(), "{sql}");
            assert!(checked_copy_source(&sql).is_err(), "{sql}");
        }
        for suffix in [
            "PURGE=FALSE",
            "purge = false",
            "FILE_FORMAT=(TYPE=CSV NULL_IF=('PURGE=TRUE')) PURGE=FALSE",
            "FORCE=TRUE PURGE=FALSE",
        ] {
            let sql = format!("{base} {suffix};");
            assert_eq!(protect_copy_no_purge(&sql).unwrap(), sql);
            assert!(checked_copy_source(&sql).is_ok(), "{sql}");
        }
        let nested = format!("{base} FILE_FORMAT=(TYPE=CSV NULL_IF=('PURGE=TRUE'))");
        let result = protect_copy_no_purge(&nested).unwrap();
        assert!(result.ends_with("PURGE = FALSE"));
        assert!(checked_copy_source(&result).is_ok());
    }

    #[test]
    fn checked_copy_requires_the_published_file_and_exact_count() {
        let source = "s3://bucket/runs/123/data.csv";
        let sql = format!("COPY INTO T FROM '{source}' FILE_FORMAT = (TYPE = CSV) PURGE = FALSE");
        assert_eq!(checked_copy_source(&sql).unwrap(), source);
        assert_eq!(
            checked_copy_source(&format!(
                "COPY INTO \"DB\".\"T\"\nFROM\n'{source}' PURGE = FALSE"
            ))
            .unwrap(),
            source
        );
        assert!(checked_copy_source(&format!("DELETE FROM T; {sql}")).is_err());
        assert!(
            checked_copy_source(&format!("COPY INTO \"x FROM '{source}'\" FROM @other")).is_err()
        );
        assert!(
            checked_copy_source(&format!("COPY INTO T FROM @other -- FROM '{source}'")).is_err()
        );
        let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
        assert!(validate_copy_report(&report, source, 2).is_err());
        report
            .files
            .push(hoppin_snowflake::staged_copy::FileResult {
                file: source.into(),
                status: "LOADED".into(),
                rows_parsed: 2,
                rows_loaded: 2,
                errors_seen: 0,
                first_error: None,
            });
        assert!(validate_copy_report(&report, source, 2).is_ok());
        assert!(validate_copy_report(&report, source, 3).is_err());
        report.files[0].rows_parsed = 3;
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].rows_parsed = 2;
        report.files[0].errors_seen = 1;
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].errors_seen = 0;
        report.files[0].first_error = Some("inconsistent error".into());
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].first_error = None;
        report.files[0].file = "s3://other/runs/123/data.csv".into();
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].file = "runs/123/data.csv".into();
        assert!(validate_copy_report(&report, source, 2).is_ok());
        report.files[0].status = "SKIPPED".into();
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].status = "PARTIALLY_LOADED".into();
        assert!(validate_copy_report(&report, source, 2).is_err());
        report.files[0].status = "LOADED".into();
        report
            .files
            .push(hoppin_snowflake::staged_copy::FileResult {
                file: "runs/123/extra.csv".into(),
                status: "LOADED".into(),
                rows_parsed: 1,
                rows_loaded: 1,
                errors_seen: 0,
                first_error: None,
            });
        assert!(validate_copy_report(&report, source, 2).is_err());
    }

    #[test]
    fn checked_copy_commits_only_the_matching_complete_file() {
        struct Mock {
            calls: Vec<String>,
            rows: Option<u64>,
            copy_error: bool,
            commit_error: bool,
        }
        impl CheckedCopySession for Mock {
            async fn statement(&mut self, sql: &str) -> Result<(), String> {
                self.calls.push(sql.into());
                if sql == "COMMIT" && self.commit_error {
                    Err("commit error".into())
                } else {
                    Ok(())
                }
            }
            async fn copy_report(
                &mut self,
                _sql: &str,
            ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String> {
                self.calls.push("COPY".into());
                if self.copy_error {
                    return Err("COPY failed (query ID q1)".into());
                }
                let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
                if let Some(rows) = self.rows {
                    report
                        .files
                        .push(hoppin_snowflake::staged_copy::FileResult {
                            file: "s3://bucket/runs/123/data.csv".into(),
                            status: "LOADED".into(),
                            rows_parsed: rows,
                            rows_loaded: rows,
                            errors_seen: 0,
                            first_error: None,
                        });
                }
                Ok((report, "q1".into()))
            }
        }
        let sql = "COPY INTO T FROM 's3://bucket/runs/123/data.csv' PURGE = FALSE";
        let rt = crate::db_step::runtime().unwrap();
        for (rows, copy_error, expected, success) in [
            (Some(2), false, 2, true),
            (Some(0), false, 2, false),
            (Some(1), false, 2, false),
            (None, false, 2, false),
            (Some(2), true, 2, false),
        ] {
            let mut mock = Mock {
                calls: Vec::new(),
                rows,
                copy_error,
                commit_error: false,
            };
            let result = rt.block_on(checked_snowflake_copy(&mut mock, sql, expected));
            assert_eq!(result.is_ok(), success, "{result:?}");
            assert_eq!(
                mock.calls,
                [
                    "BEGIN TRANSACTION",
                    "COPY",
                    if success { "COMMIT" } else { "ROLLBACK" }
                ]
            );
        }
        let mut mock = Mock {
            calls: Vec::new(),
            rows: Some(2),
            copy_error: false,
            commit_error: true,
        };
        let error = rt
            .block_on(checked_snowflake_copy(&mut mock, sql, 2))
            .unwrap_err();
        assert!(error.contains("outcome may be unknown"), "{error}");
        assert_eq!(mock.calls, ["BEGIN TRANSACTION", "COPY", "COMMIT"]);
    }

    #[test]
    fn checked_copy_rolls_back_missing_query_id_and_reports_rollback_failure() {
        struct Mock {
            calls: Vec<String>,
            rollback_error: bool,
            copy_error: bool,
            id: String,
        }
        impl CheckedCopySession for Mock {
            async fn statement(&mut self, sql: &str) -> Result<(), String> {
                self.calls.push(sql.into());
                if sql == "ROLLBACK" && self.rollback_error {
                    Err("rollback unavailable".into())
                } else {
                    Ok(())
                }
            }
            async fn copy_report(
                &mut self,
                _: &str,
            ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String> {
                self.calls.push("COPY".into());
                if self.copy_error {
                    return Err("copy failed".into());
                }
                let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
                report
                    .files
                    .push(hoppin_snowflake::staged_copy::FileResult {
                        file: "s3://bucket/data.csv".into(),
                        status: "LOADED".into(),
                        rows_parsed: 1,
                        rows_loaded: 1,
                        errors_seen: 0,
                        first_error: None,
                    });
                Ok((report, self.id.clone()))
            }
        }
        let sql = "COPY INTO T FROM 's3://bucket/data.csv' PURGE=FALSE";
        let rt = crate::db_step::runtime().unwrap();
        let mut empty = Mock {
            calls: Vec::new(),
            rollback_error: false,
            copy_error: false,
            id: "".into(),
        };
        let error = rt
            .block_on(checked_snowflake_copy(&mut empty, sql, 1))
            .unwrap_err();
        assert!(error.contains("query ID"), "{error}");
        assert_eq!(empty.calls, ["BEGIN TRANSACTION", "COPY", "ROLLBACK"]);
        let mut zero = Mock {
            calls: Vec::new(),
            rollback_error: false,
            copy_error: false,
            id: "q".into(),
        };
        assert!(
            rt.block_on(checked_snowflake_copy(&mut zero, sql, 0))
                .is_err()
        );
        assert!(zero.calls.is_empty());
        let mut rollback = Mock {
            calls: Vec::new(),
            rollback_error: true,
            copy_error: true,
            id: "q".into(),
        };
        let error = rt
            .block_on(checked_snowflake_copy(&mut rollback, sql, 1))
            .unwrap_err();
        assert!(
            error.contains("copy failed") && error.contains("rollback failed"),
            "{error}"
        );
        assert_eq!(rollback.calls, ["BEGIN TRANSACTION", "COPY", "ROLLBACK"]);
    }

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
