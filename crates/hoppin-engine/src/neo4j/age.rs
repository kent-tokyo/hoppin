//! Apache AGE: Cypher inside PostgreSQL. Parameters travel as one `agtype`
//! value of a prepared statement; the returned columns are read as text, in
//! the order of `returns` (which must be the order of `RETURN`).

use hoppin_db::Db;
use serde_json::Value as J;

use super::Records;

pub(super) struct Age {
    db: Db,
    graph: String,
    runtime: tokio::runtime::Runtime,
}

/// The statements that start a session: AGE is a loadable extension.
const SESSION: [&str; 2] = [
    "LOAD 'age'",
    "SET search_path = ag_catalog, \"$user\", public",
];

impl Age {
    /// `age://user:password@host:5432/database/graph`; with
    /// `?create=true` a graph that does not exist is made.
    pub(super) fn open(rest: &str) -> Result<Age, String> {
        let (rest, create) = match rest.strip_suffix("?create=true") {
            Some(rest) => (rest, true),
            None => (rest, false),
        };
        let shape = "an AGE url is age://user:password@host:5432/database/graph";
        let (database, graph) = rest.rsplit_once('/').ok_or(shape)?;
        if graph.is_empty()
            || !database
                .rsplit_once('@')
                .map_or(database, |x| x.1)
                .contains('/')
        {
            return Err(shape.into());
        }
        let runtime = crate::db_step::runtime()?;
        let url = format!("postgres://{database}");
        let mut db = runtime
            .block_on(crate::db_step::connect(&url))
            .map_err(|e| e.to_string())?;
        for sql in SESSION {
            runtime
                .block_on(db.execute(sql))
                .map_err(|e| e.to_string())?;
        }
        let mut age = Age {
            db,
            graph: graph.to_string(),
            runtime,
        };
        if create {
            let graph = literal(&age.graph);
            let found = age.sql(&format!(
                "SELECT 1 FROM ag_catalog.ag_graph WHERE name = {graph}"
            ))?;
            if found.is_empty() {
                age.execute(&format!("SELECT create_graph({graph})"))?;
            }
        }
        Ok(age)
    }

    fn sql(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, String> {
        self.runtime
            .block_on(self.db.query_text(sql))
            .map_err(|e| e.to_string())
    }

    fn execute(&mut self, sql: &str) -> Result<(), String> {
        self.runtime
            .block_on(self.db.execute(sql))
            .map_err(|e| e.to_string())
    }

    fn statement(
        &mut self,
        statement: &str,
        parameters: &J,
        returns: &[String],
    ) -> Result<Records, String> {
        const TAG: &str = "$hoppin$";
        if statement.contains(TAG) || self.graph.contains(TAG) {
            return Err(format!("a statement cannot hold {TAG}"));
        }
        // The statement sits inside SQL, where a closing `;` is an error.
        let statement = statement.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
        let graph = literal(&self.graph);
        // AGE names the columns by position: take the order of `RETURN`.
        let fields: Vec<String> = returned_names(statement)
            .filter(|names| {
                names.len() == returns.len() && returns.iter().all(|r| names.contains(r))
            })
            .unwrap_or_else(|| returns.to_vec());
        let columns: Vec<String> = if fields.is_empty() {
            vec!["c0 agtype".into()]
        } else {
            (0..fields.len()).map(|i| format!("c{i} agtype")).collect()
        };
        // Without `returns` the values are not read, so any type will do.
        let select = if fields.is_empty() {
            "count(*)".to_string()
        } else {
            (0..fields.len())
                .map(|i| format!("c{i}::text"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let has_parameters = parameters.as_object().is_some_and(|p| !p.is_empty());
        let body = format!(
            "SELECT {select} FROM cypher({graph}, {TAG}{statement}{TAG}{}) AS ({})",
            if has_parameters { ", $1" } else { "" },
            columns.join(", ")
        );
        let rows = if has_parameters {
            let json = serde_json::to_string(parameters).map_err(|e| e.to_string())?;
            self.execute(&format!("PREPARE hoppin_cypher(agtype) AS {body}"))?;
            let rows = self.sql(&format!("EXECUTE hoppin_cypher({})", literal(&json)));
            // A failed statement has aborted the transaction, if any; the
            // rollback that follows drops the statement's effects, not it.
            let freed = self.execute("DEALLOCATE hoppin_cypher");
            let rows = rows?;
            freed?;
            rows
        } else {
            self.sql(&body)?
        };
        let rows = if fields.is_empty() {
            Vec::new()
        } else {
            rows.into_iter()
                .map(|r| {
                    r.into_iter()
                        .map(|v| v.map_or(J::Null, J::String))
                        .collect()
                })
                .collect()
        };
        Ok(Records { fields, rows })
    }

    /// Several statements run in one transaction.
    pub(super) fn run(
        &mut self,
        statements: &[(&str, &J)],
        returns: &[String],
    ) -> Result<Vec<Records>, String> {
        let together = statements.len() > 1;
        if together {
            self.execute("BEGIN")?;
        }
        let out: Result<Vec<_>, _> = statements
            .iter()
            .map(|(s, p)| self.statement(s, p, returns))
            .collect();
        if together {
            self.execute(if out.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
        }
        out
    }
}

/// An SQL text literal (`standard_conforming_strings`, the default).
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The names of the columns of the statement's last `RETURN`.
fn returned_names(statement: &str) -> Option<Vec<String>> {
    let lower = statement.to_ascii_lowercase();
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let start = lower
        .match_indices("return")
        .filter(|(i, _)| {
            !word(i.checked_sub(1).and_then(|i| lower.as_bytes().get(i)))
                && !word(lower.as_bytes().get(i + 6))
        })
        .last()?
        .0
        + 6;
    let mut items = vec![String::new()];
    let (mut depth, mut quoted) = (0i32, None);
    for c in statement[start..].chars() {
        match quoted {
            Some(q) if c == q => quoted = None,
            Some(_) => {}
            None => match c {
                '\'' | '"' | '`' => quoted = Some(c),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    items.push(String::new());
                    continue;
                }
                _ => {}
            },
        }
        items.last_mut()?.push(c);
    }
    Some(
        items
            .iter()
            .map(|item| {
                let mut words: Vec<&str> = item.split_whitespace().collect();
                if let Some(end) = words.iter().position(|w| {
                    ["order", "skip", "limit"]
                        .iter()
                        .any(|k| w.eq_ignore_ascii_case(k))
                }) {
                    words.truncate(end);
                }
                let at = words.iter().rposition(|w| w.eq_ignore_ascii_case("as"));
                let name = match at {
                    Some(at) => words[at + 1..].join(" "),
                    None => words.join(" "),
                };
                name.trim_matches('`').to_string()
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_order_of_return() {
        let names = returned_names(
            "MATCH (n) WITH n RETURN count(n.`a, b`) AS first, n.x as `second one`, n.y ORDER BY n.y LIMIT 3",
        );
        assert_eq!(names.unwrap(), ["first", "second one", "n.y"]);
    }
}
