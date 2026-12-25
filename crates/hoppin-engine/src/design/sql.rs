//! Which tables an SQL script changes and reads, as far as its words tell.
//! Nothing is reported for statements it does not know.

/// What a statement does to a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Does {
    Read,
    /// Adds rows whatever is there already.
    Append,
    /// Changes rows, or adds only the ones not there yet.
    Change,
    /// Deletes some rows.
    Delete,
    /// Deletes every row (or the table).
    Wipe,
}

/// Words, names (with their dots, without quotes) and `(`, `)`, `,`, `;`.
/// Comments and text values are left out.
fn words(sql: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut it = sql.chars().peekable();
    fn end(word: &mut String, out: &mut Vec<String>) {
        if !word.is_empty() {
            out.push(std::mem::take(word));
        }
    }
    while let Some(c) = it.next() {
        match c {
            '-' if it.peek() == Some(&'-') => {
                end(&mut word, &mut out);
                it.by_ref().find(|c| *c == '\n');
            }
            '/' if it.peek() == Some(&'*') => {
                end(&mut word, &mut out);
                it.next();
                let mut star = false;
                for c in it.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
            }
            '\'' => {
                end(&mut word, &mut out);
                it.by_ref().find(|c| *c == '\'');
            }
            '"' | '`' | '[' => {
                let close = if c == '[' { ']' } else { c };
                word.extend(it.by_ref().take_while(|c| *c != close));
            }
            // A parameter that was not filled in: `sales_${YM}`.
            '$' if it.peek() == Some(&'{') => {
                word.push('$');
                for c in it.by_ref() {
                    word.push(c);
                    if c == '}' {
                        break;
                    }
                }
            }
            c if c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '#' | '@') => word.push(c),
            c => {
                end(&mut word, &mut out);
                if matches!(c, '(' | ')' | ',' | ';') {
                    out.push(c.to_string());
                }
            }
        }
    }
    end(&mut word, &mut out);
    out
}

/// The tables of `sql`, statement by statement. The flag says whether an
/// `INSERT` takes its rows from a query (not from `VALUES`).
pub(super) fn tables(sql: &str) -> Vec<Vec<(Does, String, bool)>> {
    let all = words(sql);
    let mut temporary: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for s in all.split(|w| w == ";") {
        let low: Vec<String> = s.iter().map(|w| w.to_lowercase()).collect();
        let is = |i: usize, w: &str| low.get(i).is_some_and(|x| x == w);
        let has = |w: &str| low.iter().any(|x| x == w);
        // The name after position `i`, past the words in `skip`.
        let name = |mut i: usize, skip: &[&str]| -> Option<String> {
            while low.get(i).is_some_and(|w| skip.contains(&w.as_str())) {
                i += 1;
            }
            s.get(i)
                .filter(|w| !matches!(w.as_str(), "(" | ")" | ","))
                .cloned()
        };
        let mut found: Vec<(Does, String, bool)> = Vec::new();
        let queried = has("select");
        // `WITH new AS (...)`: names that are not tables.
        let local: Vec<&String> = (1..low.len())
            .filter(|&i| has("with") && is(i, "as") && is(i + 1, "("))
            .map(|i| &low[i - 1])
            .collect();
        for i in 0..low.len() {
            match low[i].as_str() {
                "insert" | "replace" if is(i + 1, "into") || is(i + 2, "into") => {
                    let at = if is(i + 1, "into") { i + 2 } else { i + 3 };
                    let does = if is(i + 1, "overwrite") {
                        Does::Wipe
                    } else if low[i] == "replace"
                        || is(i + 1, "ignore")
                        || has("conflict")
                        || has("duplicate")
                        || has("exists")
                        || has("except")
                    {
                        Does::Change
                    } else {
                        Does::Append
                    };
                    found.extend(name(at, &["table"]).map(|t| (does, t, queried)));
                }
                "merge" => found.extend(name(i + 1, &["into"]).map(|t| (Does::Change, t, true))),
                "copy" if is(i + 1, "into") => {
                    found.extend(name(i + 2, &[]).map(|t| (Does::Change, t, true)));
                }
                "update" if i == 0 || is(i - 1, ")") => {
                    found.extend(name(i + 1, &["only"]).map(|t| (Does::Change, t, true)));
                }
                "delete" if is(i + 1, "from") => {
                    let does = if has("where") || has("using") {
                        Does::Delete
                    } else {
                        Does::Wipe
                    };
                    found.extend(name(i + 2, &["only"]).map(|t| (does, t, true)));
                }
                "truncate" if i == 0 => {
                    found.extend(name(1, &["table", "only"]).map(|t| (Does::Wipe, t, true)));
                }
                "drop" if i == 0 && is(1, "table") => {
                    found.extend(name(2, &["if", "exists"]).map(|t| (Does::Wipe, t, true)));
                }
                "create" if i == 0 => {
                    let table = low.iter().position(|w| w == "table");
                    if let Some(t) = table.filter(|&t| t <= 4)
                        && let Some(n) = name(t + 1, &["if", "not", "exists"])
                    {
                        if low[..t].iter().any(|w| w.starts_with("temp")) {
                            temporary.push(n.to_lowercase());
                        } else if low[..t].iter().any(|w| w == "replace") {
                            found.push((Does::Wipe, n, true));
                        }
                    }
                }
                "from" | "join" if i > 0 && !is(i - 1, "delete") => {
                    found.extend(name(i + 1, &["only", "lateral"]).map(|t| (Does::Read, t, true)));
                }
                _ => {}
            }
        }
        found.retain(|(_, t, _)| {
            let t = t.to_lowercase();
            !temporary.contains(&t) && !local.iter().any(|l| **l == t)
        });
        out.push(found);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(sql: &str) -> Vec<(Does, String)> {
        tables(sql)
            .into_iter()
            .flatten()
            .map(|(d, t, _)| (d, t))
            .collect()
    }

    #[test]
    fn names_the_tables_a_script_changes() {
        let one = |d, t: &str| (d, t.to_string());
        assert_eq!(
            of(
                "-- DELETE FROM x\nDELETE FROM \"売上\".\"明細\" WHERE ym = '2026;11';\n\
                INSERT INTO 売上.明細 SELECT * FROM stg_${YM} s JOIN [m] ON 1 = 1"
            ),
            [
                one(Does::Delete, "売上.明細"),
                one(Does::Append, "売上.明細"),
                one(Does::Read, "stg_${YM}"),
                one(Does::Read, "m"),
            ]
        );
        assert_eq!(
            of("truncate table a; delete from b"),
            [one(Does::Wipe, "a"), one(Does::Wipe, "b")]
        );
        assert_eq!(
            of("INSERT INTO a VALUES (1) ON CONFLICT DO NOTHING"),
            [one(Does::Change, "a")]
        );
        assert_eq!(
            of("INSERT IGNORE INTO a SELECT 1"),
            [one(Does::Change, "a")]
        );
        // Temporary tables and names of a WITH are not shared.
        assert_eq!(
            of("CREATE TEMP TABLE t AS SELECT 1; INSERT INTO t SELECT 2"),
            []
        );
        assert_eq!(
            of("WITH n AS (SELECT * FROM a) UPDATE b SET x = 1 FROM n"),
            [one(Does::Read, "a"), one(Does::Change, "b")]
        );
        assert_eq!(of("CALL refresh_all()"), []);
    }
}
