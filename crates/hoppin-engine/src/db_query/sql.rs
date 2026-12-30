//! Reading SQL text: comments, quotes and statement kinds.

/// Each character of `sql` with whether it is SQL code (`false` inside
/// quotes and `--` / `/* */` comments, quote marks included).
pub(super) fn code_chars(sql: &str) -> Vec<(usize, char, bool)> {
    scan_sql(sql, false).0
}

pub(super) fn scan_sql(sql: &str, snowflake: bool) -> (Vec<(usize, char, bool)>, bool) {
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
/// Why MySQL or MariaDB would not keep `sql` in an open transaction
/// (`None`: it stays). Many statements there commit what ran before them
/// (`CREATE`, `TRUNCATE`, `LOCK TABLES`, `BEGIN` and more), so only the
/// ones known to stay are allowed.
pub(super) fn mysql_commits(sql: &str) -> Option<String> {
    let chars = code_chars(sql);
    if sql.contains("/*!") {
        return Some("`/*! ... */` is run by the server".into());
    }
    if chars.iter().any(|&(_, c, code)| code && c == '#') {
        return Some("write comments with `-- `, not `#`".into());
    }
    let code: String = chars
        .iter()
        .map(|&(_, c, code)| if code { c } else { ' ' })
        .collect::<String>()
        .to_ascii_lowercase();
    let mut words = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty());
    let first = words.next()?;
    match first {
        "select" | "insert" | "update" | "delete" | "replace" | "with" | "values" => None,
        // A user variable only.
        "set" => {
            let rest = code.trim_start()[first.len()..].trim_start();
            let user = rest.starts_with('@') && !rest.starts_with("@@");
            (!user || words.any(|w| w == "autocommit"))
                .then(|| "`SET` may only set a user variable (`SET @name = ...`)".into())
        }
        other => Some(format!("`{}` can commit by itself", other.to_uppercase())),
    }
}

/// The tables a MySQL / MariaDB statement writes, as (database, name): the
/// one after `INSERT` / `REPLACE`, and every name before `SET` of an `UPDATE`
/// or before `WHERE` of a `DELETE` (more than are written, when tables are
/// joined there).
pub(super) fn mysql_written(sql: &str) -> Vec<(Option<String>, String)> {
    let mut tokens: Vec<(String, bool)> = Vec::new(); // (text, was quoted)
    let (mut word, mut quoted) = (String::new(), false);
    let mut depth = 0i32;
    for (_, c, code) in code_chars(sql) {
        if quoted {
            if c == '`' {
                quoted = false;
                tokens.push((std::mem::take(&mut word), true));
            } else {
                word.push(c);
            }
            continue;
        }
        if code && (c.is_alphanumeric() || c == '_' || c == '$') {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            tokens.push((std::mem::take(&mut word), false));
        }
        match c {
            '`' if code => quoted = true,
            '(' if code => depth += 1,
            ')' if code => depth -= 1,
            '.' if code => tokens.push((".".into(), false)),
            _ => {}
        }
        // What a subquery or a column list names is not written.
        if depth > 0 && c == '(' && code {
            tokens.push(("(".into(), false));
        }
    }
    if !word.is_empty() {
        tokens.push((word, false));
    }
    let is = |t: &(String, bool), words: &[&str]| {
        !t.1 && words.iter().any(|w| t.0.eq_ignore_ascii_case(w))
    };
    let Some(at) = tokens
        .iter()
        .position(|t| is(t, &["insert", "replace", "update", "delete"]))
    else {
        return Vec::new();
    };
    let one = is(&tokens[at], &["insert", "replace"]);
    let mut rest = tokens[at + 1..]
        .iter()
        .skip_while(|t| {
            is(
                t,
                &[
                    "low_priority",
                    "high_priority",
                    "delayed",
                    "ignore",
                    "quick",
                    "into",
                    "from",
                ],
            )
        })
        .take_while(|t| !is(t, &["set", "where", "order", "limit", "("]))
        .peekable();
    let mut names = Vec::new();
    while let Some((first, _)) = rest.next() {
        if rest.peek().is_some_and(|t| t.0 == "." && !t.1) {
            rest.next();
            if let Some((name, _)) = rest.next() {
                names.push((Some(first.clone()), name.clone()));
            }
        } else {
            names.push((None, first.clone()));
        }
        if one {
            break;
        }
    }
    names
}

/// Every `a`.`b` in a view's definition as MySQL / MariaDB store it (the first
/// two names of a longer chain). The tables the view reads are among them;
/// the rest are aliases and columns, which name no table.
pub(super) fn view_names(definition: &str) -> Vec<(String, String)> {
    let mut chars = definition.chars().peekable();
    // Quoted names in a row, joined by dots.
    let (mut chain, mut pairs): (Vec<String>, Vec<(String, String)>) = Default::default();
    let mut end = |chain: &mut Vec<String>| {
        if chain.len() > 1 {
            pairs.push((chain[0].clone(), chain[1].clone()));
        }
        chain.clear();
    };
    let mut dotted = false;
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                if !dotted {
                    end(&mut chain);
                }
                let mut name = String::new();
                while let Some(c) = chars.next() {
                    // A backquote in a name is written twice.
                    if c == '`' && chars.next_if_eq(&'`').is_none() {
                        break;
                    }
                    name.push(c);
                }
                chain.push(name);
                dotted = false;
            }
            '.' if !chain.is_empty() && !dotted => dotted = true,
            '\'' => {
                end(&mut chain);
                dotted = false;
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        chars.next();
                    } else if c == '\'' && chars.next_if_eq(&'\'').is_none() {
                        break;
                    }
                }
            }
            _ => {
                end(&mut chain);
                dotted = false;
            }
        }
    }
    end(&mut chain);
    pairs
}

pub(super) fn statement_kind(sql: &str) -> Option<usize> {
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

/// The statements of a script: split on `;` outside quotes and comments,
/// blanks left out.
pub(super) fn statements(sql: &str) -> Vec<&str> {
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

/// Whether a statement can be sent in one message with others: it is closed
/// (no open quote or comment that would take in the next one) and does not
/// begin or end a transaction or savepoint.
pub(super) fn joins(sql: &str) -> bool {
    let (chars, closed) = scan_sql(sql, false);
    let word: String = chars
        .iter()
        .filter(|(_, _, code)| *code)
        .map(|(_, c, _)| c.to_ascii_lowercase())
        .skip_while(|c| !c.is_ascii_alphabetic())
        .take_while(char::is_ascii_alphabetic)
        .collect();
    closed
        && !matches!(
            word.as_str(),
            "begin" | "start" | "commit" | "end" | "rollback" | "abort" | "savepoint" | "release"
        )
}

/// Split Snowflake statements and count their positional placeholders
/// before any SQL is sent to the session.
pub(super) fn snowflake_statements(sql: &str) -> Result<Vec<(&str, usize)>, String> {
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
