//! Snowflake `COPY INTO` run with its safety checks.

use super::*;

/// Return the direct S3 source of a single COPY statement.
pub(super) fn copy_source_and_tail(sql: &str) -> Result<(&str, &str), String> {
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
pub(super) fn copy_purge_option(tail: &str) -> Result<Option<bool>, String> {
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

pub(super) fn validate_copy_report(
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

pub(super) trait CheckedCopySession {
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

pub(super) async fn checked_snowflake_copy(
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
