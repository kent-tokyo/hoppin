//! FalkorDB: `GRAPH.QUERY` over the Redis protocol. Each statement commits
//! by itself (FalkorDB has no transactions over several).

use std::io::{BufRead, BufReader, Read, Write};

use serde_json::Value as J;

use super::Records;
use super::wire::{Address, Stream, connect};

pub(super) struct Falkor {
    stream: BufReader<Box<dyn Stream>>,
    graph: String,
}

enum Reply {
    Text(String),
    Int(i64),
    Null,
    List(Vec<Reply>),
}

impl Falkor {
    pub(super) fn open(address: &Address, tls: bool) -> Result<Falkor, String> {
        if address.path.is_empty() || address.path.contains('/') {
            return Err("a FalkorDB url ends with the graph: falkordb://host:6379/graph".into());
        }
        let mut falkor = Falkor {
            stream: BufReader::new(connect(&address.host, address.port, tls)?),
            graph: address.path.clone(),
        };
        if !address.password.is_empty() {
            let user = if address.user.is_empty() {
                "default"
            } else {
                &address.user
            };
            falkor.command(&["AUTH", user, &address.password])?;
        }
        Ok(falkor)
    }

    fn command(&mut self, parts: &[&str]) -> Result<Reply, String> {
        let mut out = format!("*{}\r\n", parts.len()).into_bytes();
        for p in parts {
            out.extend(format!("${}\r\n", p.len()).into_bytes());
            out.extend(p.as_bytes());
            out.extend(b"\r\n");
        }
        self.stream
            .get_mut()
            .write_all(&out)
            .map_err(|e| format!("the FalkorDB connection failed: {e}"))?;
        self.reply(0)
    }

    fn line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        let n = self
            .stream
            .read_line(&mut line)
            .map_err(|e| format!("the FalkorDB connection failed: {e}"))?;
        if n == 0 {
            return Err("FalkorDB closed the connection".into());
        }
        line.truncate(line.trim_end_matches(['\r', '\n']).len());
        Ok(line)
    }

    fn reply(&mut self, depth: u32) -> Result<Reply, String> {
        let line = self.line()?;
        let bad = || format!("FalkorDB sent an unknown answer: {line}");
        let mut chars = line.chars();
        let kind = chars.next().ok_or_else(bad)?;
        let rest = chars.as_str();
        Ok(match kind {
            '+' => Reply::Text(rest.into()),
            '-' => return Err(rest.into()),
            ':' => Reply::Int(rest.parse().map_err(|_| bad())?),
            '$' if rest == "-1" => Reply::Null,
            '$' => {
                let n: usize = rest.parse().map_err(|_| bad())?;
                if n > 256 * 1024 * 1024 {
                    return Err("a FalkorDB value is larger than 256 MB".into());
                }
                let mut data = vec![0; n + 2];
                self.stream
                    .read_exact(&mut data)
                    .map_err(|e| format!("the FalkorDB connection failed: {e}"))?;
                data.truncate(n);
                Reply::Text(String::from_utf8_lossy(&data).into_owned())
            }
            '*' if rest == "-1" => Reply::Null,
            '*' if depth < 16 => {
                let n: usize = rest.parse().map_err(|_| bad())?;
                let mut list = Vec::new();
                for _ in 0..n {
                    list.push(self.reply(depth + 1)?);
                }
                Reply::List(list)
            }
            _ => return Err(bad()),
        })
    }

    fn statement(&mut self, statement: &str, parameters: &J) -> Result<Records, String> {
        let mut query = String::new();
        if let Some(p) = parameters.as_object().filter(|p| !p.is_empty()) {
            query.push_str("CYPHER ");
            for (name, value) in p {
                query.push_str(&format!("{}={} ", identifier(name)?, literal(value)?));
            }
        }
        query.push_str(statement);
        let graph = self.graph.clone();
        let Reply::List(mut parts) = self.command(&["GRAPH.QUERY", &graph, &query])? else {
            return Err("FalkorDB did not answer with a result".into());
        };
        // [columns, rows, statistics]; only statistics without RETURN.
        if parts.len() < 3 {
            return Ok(Records::default());
        }
        let rows = parts.swap_remove(1);
        let Reply::List(columns) = parts.swap_remove(0) else {
            return Err("FalkorDB did not name the columns".into());
        };
        let Reply::List(rows) = rows else {
            return Err("FalkorDB did not list the rows".into());
        };
        Ok(Records {
            fields: columns.into_iter().map(|c| text(json(c))).collect(),
            rows: rows
                .into_iter()
                .map(|r| match r {
                    Reply::List(values) => values.into_iter().map(json).collect(),
                    other => vec![json(other)],
                })
                .collect(),
        })
    }

    pub(super) fn run(&mut self, statements: &[(&str, &J)]) -> Result<Vec<Records>, String> {
        statements
            .iter()
            .map(|(s, p)| match self.statement(s, p) {
                // An index that is there already is not an error, as with
                // Neo4j's `IF NOT EXISTS`.
                Err(e)
                    if (s.starts_with("CREATE INDEX") || s.starts_with("CREATE VECTOR INDEX"))
                        && e.contains("already indexed") =>
                {
                    Ok(Records::default())
                }
                // Nor is dropping one that is not there (`IF EXISTS`).
                Err(e)
                    if (s.starts_with("DROP INDEX") || s.starts_with("DROP VECTOR INDEX"))
                        && e.contains("no such index") =>
                {
                    Ok(Records::default())
                }
                other => other,
            })
            .collect()
    }
}

fn json(r: Reply) -> J {
    match r {
        Reply::Text(s) => J::String(s),
        Reply::Int(n) => J::from(n),
        Reply::Null => J::Null,
        Reply::List(l) => J::Array(l.into_iter().map(json).collect()),
    }
}

fn text(v: J) -> String {
    match v {
        J::String(s) => s,
        other => other.to_string(),
    }
}

fn identifier(name: &str) -> Result<&str, String> {
    let ok = name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && name.chars().next().is_some_and(|c| !c.is_numeric());
    ok.then_some(name)
        .ok_or_else(|| format!("`{name}` cannot name a FalkorDB parameter"))
}

/// A Cypher literal of a parameter value.
fn literal(v: &J) -> Result<String, String> {
    Ok(match v {
        J::String(s) => serde_json::to_string(s).map_err(|e| e.to_string())?,
        J::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(literal)
                .collect::<Result<Vec<_>, _>>()?
                .join(",")
        ),
        J::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, x)| Ok(format!("{}:{}", identifier(k)?, literal(x)?)))
                .collect::<Result<Vec<_>, String>>()?
                .join(",")
        ),
        other => other.to_string(),
    })
}
