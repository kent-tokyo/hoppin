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

/// Return the direct S3 source of a single COPY statement.
fn copy_source_and_tail(sql: &str) -> Result<(&str, &str), String> {
    let parts = snowflake_statements(sql)?;
    if parts.len() != 1 || parts[0].1 != 0 {
        return Err("expected one COPY without bound parameters".into());
    }
    let statement = parts[0].0.trim();
    let upper = statement.to_ascii_uppercase();
    static PREFIX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let prefix = PREFIX
        .get_or_init(|| regex::Regex::new(r"(?i)^COPY\s+INTO\s+").expect("static COPY prefix"));
    let Some(prefix) = prefix.find(statement) else {
        return Err("expected a direct COPY from one quoted S3 object".into());
    };
    let target = statement[prefix.end()..].trim_start();
    if statement.contains("--")
        || statement.contains("/*")
        || upper.contains("VALIDATION_MODE")
        || target.starts_with(['@', '\''])
    {
        return Err("expected a direct COPY from one quoted S3 object".into());
    }
    let bytes = statement.as_bytes();
    let mut index = 0;
    let mut from = None;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' => {
                let quote = bytes[index];
                index += 1;
                let mut closed = false;
                while index < bytes.len() {
                    if bytes[index] == b'\\' && quote == b'\'' {
                        index += 2;
                    } else if bytes[index] == quote {
                        index += 1;
                        if bytes.get(index) == Some(&quote) {
                            index += 1;
                        } else {
                            closed = true;
                            break;
                        }
                    } else {
                        index += 1;
                    }
                }
                if !closed {
                    return Err("COPY contains an unterminated quote".into());
                }
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if statement[start..index].eq_ignore_ascii_case("FROM")
                    && from.replace(index).is_some()
                {
                    return Err("COPY has multiple FROM clauses".into());
                }
            }
            _ => index += 1,
        }
    }
    let from = from.ok_or("COPY has no FROM clause")?;
    let tail = statement[from..].trim_start();
    let tail = tail
        .strip_prefix('\'')
        .ok_or("COPY source must be a quoted S3 URI")?;
    let end = tail.find('\'').ok_or("COPY source quote is not closed")?;
    let source = &tail[..end];
    let object = source
        .strip_prefix("s3://")
        .and_then(|uri| uri.split_once('/'))
        .is_some_and(|(bucket, key)| !bucket.is_empty() && !key.is_empty() && !key.ends_with('/'));
    if tail.as_bytes().get(end + 1) == Some(&b'\'') || !object || source.contains('\\') {
        return Err("COPY source must be a direct S3 URI".into());
    }
    Ok((source, &tail[end + 1..]))
}

/// Guarded COPY must explicitly override any table-level purge setting.
pub fn checked_copy_source(sql: &str) -> Result<&str, String> {
    let (source, tail) = copy_source_and_tail(sql)?;
    if copy_purge_option(tail)? != Some(false) {
        return Err("guarded COPY requires explicit PURGE = FALSE".into());
    }
    Ok(source)
}

/// Add PURGE = FALSE to an opt-in fallback COPY, or retain an explicit FALSE.
/// Reject TRUE and ambiguous options instead of changing their meaning.
pub fn protect_copy_no_purge(sql: &str) -> Result<String, String> {
    let (_, tail) = copy_source_and_tail(sql)?;
    match copy_purge_option(tail)? {
        Some(false) => Ok(sql.to_string()),
        Some(true) => Err("guarded COPY cannot use PURGE = TRUE".into()),
        None => {
            let parts = snowflake_statements(sql)?;
            Ok(format!("{} PURGE = FALSE", parts[0].0.trim()))
        }
    }
}

/// Read only top-level COPY option tokens; literals and nested format options
/// do not constitute a PURGE option.
fn copy_purge_option(tail: &str) -> Result<Option<bool>, String> {
    let (chars, complete) = scan_sql(tail, true);
    if !complete {
        return Err("COPY contains an unterminated quote or comment".into());
    }
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    let flush = |word: &mut String, tokens: &mut Vec<String>| {
        if !word.is_empty() {
            tokens.push(std::mem::take(word).to_ascii_uppercase());
        }
    };
    for (_, c, code) in chars {
        if !code {
            flush(&mut word, &mut tokens);
            if depth == 0 && !quoted {
                tokens.push("<quoted>".into());
            }
            quoted = true;
            continue;
        }
        quoted = false;
        match c {
            '(' => {
                flush(&mut word, &mut tokens);
                depth += 1;
            }
            ')' => {
                flush(&mut word, &mut tokens);
                depth = depth
                    .checked_sub(1)
                    .ok_or("COPY has unbalanced parentheses")?;
            }
            c if depth == 0 && (c.is_ascii_alphanumeric() || c == '_') => word.push(c),
            '=' if depth == 0 => {
                flush(&mut word, &mut tokens);
                tokens.push("=".into());
            }
            _ => flush(&mut word, &mut tokens),
        }
    }
    flush(&mut word, &mut tokens);
    if depth != 0 {
        return Err("COPY has unbalanced parentheses".into());
    }
    let matches: Vec<_> = tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| *token == "PURGE")
        .collect();
    match matches.as_slice() {
        [] => Ok(None),
        [(index, _)] => match (
            tokens.get(index + 1).map(String::as_str),
            tokens.get(index + 2).map(String::as_str),
        ) {
            (Some("="), Some("FALSE")) => Ok(Some(false)),
            (Some("="), Some("TRUE")) => Ok(Some(true)),
            _ => Err("guarded COPY has an ambiguous PURGE option".into()),
        },
        _ => Err("guarded COPY has duplicate PURGE options".into()),
    }
}

fn validate_copy_report(
    report: &hoppin_snowflake::staged_copy::CopyReport,
    source: &str,
    expected: u64,
) -> Result<(), String> {
    let [file] = report.files.as_slice() else {
        return Err(format!(
            "COPY returned {} files; expected exactly one",
            report.files.len()
        ));
    };
    let location = source.strip_prefix("s3://").ok_or("invalid COPY source")?;
    let (_, key) = location.split_once('/').ok_or("invalid COPY source")?;
    if file.file != source && file.file != location && file.file != key {
        return Err("COPY result does not identify the published object".into());
    }
    if !file.loaded()
        || file
            .first_error
            .as_deref()
            .is_some_and(|error| !error.is_empty())
        || file.rows_parsed != file.rows_loaded
        || file.rows_loaded != expected
    {
        return Err(format!(
            "COPY did not load the expected {expected} rows (parsed {}, loaded {}, errors {}, status {})",
            file.rows_parsed, file.rows_loaded, file.errors_seen, file.status
        ));
    }
    Ok(())
}

trait CheckedCopySession {
    async fn statement(&mut self, sql: &str) -> Result<(), String>;
    async fn copy_report(
        &mut self,
        sql: &str,
    ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String>;
}

impl CheckedCopySession for hoppin_snowflake::SnowflakeSession {
    async fn statement(&mut self, sql: &str) -> Result<(), String> {
        use hoppin_snowflake::Executor;
        self.execute(sql).await.map_err(|error| error.to_string())
    }

    async fn copy_report(
        &mut self,
        sql: &str,
    ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String> {
        let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
        let (_, id) = self
            .copy_query_with_id(sql, &mut report)
            .await
            .map_err(|error| {
                format!(
                    "COPY failed (query ID {:?}): {}",
                    error.query_id, error.error
                )
            })?;
        Ok((report, id))
    }
}

async fn checked_snowflake_copy(
    session: &mut impl CheckedCopySession,
    sql: &str,
    expected: u64,
) -> Result<(), String> {
    if expected == 0 {
        return Err("guarded COPY requires a positive expected row count".into());
    }
    let source = checked_copy_source(sql)?;
    session.statement("BEGIN TRANSACTION").await?;
    let outcome = match session.copy_report(sql).await {
        Ok((report, id)) => (if id.trim().is_empty() {
            Err("COPY did not return a query ID".into())
        } else {
            validate_copy_report(&report, source, expected)
        })
        .map(|()| id.clone())
        .map_err(|error| format!("COPY {id}: {error}")),
        Err(error) => Err(error),
    };
    let id = match outcome {
        Ok(id) => id,
        Err(error) => {
            return match session.statement("ROLLBACK").await {
                Ok(()) => Err(error),
                Err(rollback) => Err(format!("{error}; rollback failed: {rollback}")),
            };
        }
    };
    session
        .statement("COMMIT")
        .await
        .map_err(|error| format!("COPY {id}: commit failed; outcome may be unknown: {error}"))?;
    Ok(())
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
