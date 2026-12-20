//! Values from earlier and later rows (`window` steps: `lag`, `lead`).
//!
//! Rows of a group must be next to each other (put a `sort` step in front),
//! as in Apache Hop's analytic query. Only as many rows as the largest
//! offset are held, so any number of rows fits in little memory.

use std::collections::VecDeque;

use hoppin_core::data::{DataError, Field, Location, Row, Schema, Value};

use crate::transform::{Outcome, Rows, Transform};

/// Which row a window function reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    /// `n` rows before.
    Lag(usize),
    /// `n` rows after.
    Lead(usize),
}

/// One new column: `name` = `lag(column, n)` or `lead(column, n)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowFn {
    pub name: String,
    pub column: String,
    pub shift: Shift,
}

impl WindowFn {
    /// Parses `lag(金額)`, `lag(金額, 2)`, `lead(金額)`.
    pub fn parse(name: &str, s: &str) -> Result<WindowFn, String> {
        let t = s.trim();
        let example = "for example lag(金額), lag(金額, 2) or lead(金額)";
        let (Some(open), true) = (t.find('('), t.ends_with(')')) else {
            return Err(format!("`{t}` is not a window function ({example})"));
        };
        let func = t[..open].trim().to_ascii_lowercase();
        let inner = &t[open + 1..t.len() - 1];
        let inner = inner.trim();
        let (column, suffix) = if let Some(quoted) = inner.strip_prefix('`') {
            let mut chars = quoted.char_indices().peekable();
            let mut column = String::new();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                if c == '`' {
                    if chars.peek().is_some_and(|(_, next)| *next == '`') {
                        chars.next();
                        column.push('`');
                    } else {
                        end = Some(i + 1);
                        break;
                    }
                } else {
                    column.push(c);
                }
            }
            let end = end.ok_or_else(|| format!("`{t}`: unclosed column name"))?;
            (column, quoted[end..].trim())
        } else if let Some((column, _)) = inner.rsplit_once(',') {
            (column.trim().to_string(), &inner[column.len()..])
        } else {
            (inner.to_string(), "")
        };
        let n = if suffix.is_empty() {
            1
        } else {
            suffix
                .strip_prefix(',')
                .and_then(|n| n.trim().parse::<usize>().ok())
                .filter(|n| *n >= 1)
                .ok_or_else(|| format!("`{t}`: the offset is a whole number from 1, {example}"))?
        };
        if column.is_empty() {
            return Err(format!("`{t}` needs a column, {example}"));
        }
        let shift = match func.as_str() {
            "lag" => Shift::Lag(n),
            "lead" => Shift::Lead(n),
            other => {
                let hint = crate::suggest::closest(other, ["lag", "lead"])
                    .map(|c| format!("did you mean `{c}`? "))
                    .unwrap_or_default();
                return Err(format!(
                    "unknown window function `{other}` ({hint}functions: lag, lead)"
                ));
            }
        };
        Ok(WindowFn {
            name: name.to_string(),
            column,
            shift,
        })
    }

    /// The text form, as parsed by [`WindowFn::parse`].
    pub fn text(&self) -> String {
        let (f, n) = match self.shift {
            Shift::Lag(n) => ("lag", n),
            Shift::Lead(n) => ("lead", n),
        };
        let col = if self.column.contains([',', '`']) || self.column.trim() != self.column {
            format!("`{}`", self.column.replace('`', "``"))
        } else {
            self.column.clone()
        };
        if n == 1 {
            format!("{f}({col})")
        } else {
            format!("{f}({col}, {n})")
        }
    }
}

/// Adds `lag` / `lead` columns within groups of neighbouring rows.
pub struct Window {
    group: Vec<String>,
    funcs: Vec<WindowFn>,
    group_idx: Vec<usize>,
    col_idx: Vec<usize>,
    width: usize,
    max_lag: usize,
    max_lead: usize,
    key: Option<Vec<Value>>,
    /// Earlier rows of the group (input values), newest last.
    past: VecDeque<Vec<Value>>,
    /// Rows waiting for later rows, oldest first.
    pending: VecDeque<Row>,
}

impl Window {
    pub fn new(group: Vec<String>, funcs: Vec<WindowFn>) -> Window {
        let max = |lag: bool| {
            funcs
                .iter()
                .map(|f| match (f.shift, lag) {
                    (Shift::Lag(n), true) | (Shift::Lead(n), false) => n,
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        };
        Window {
            max_lag: max(true),
            max_lead: max(false),
            group,
            funcs,
            group_idx: Vec::new(),
            col_idx: Vec::new(),
            width: 0,
            key: None,
            past: VecDeque::new(),
            pending: VecDeque::new(),
        }
    }

    fn missing(name: &str, schema: &Schema) -> DataError {
        DataError::new(
            Location::default(),
            crate::suggest::unknown_column(name, schema),
        )
    }
}

impl Transform for Window {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.group_idx = self
            .group
            .iter()
            .map(|g| input.index_of(g).ok_or_else(|| Self::missing(g, input)))
            .collect::<Result<_, _>>()?;
        self.col_idx = self
            .funcs
            .iter()
            .map(|f| {
                input
                    .index_of(&f.column)
                    .ok_or_else(|| Self::missing(&f.column, input))
            })
            .collect::<Result<_, _>>()?;
        let mut fields = input.fields.clone();
        for (f, &i) in self.funcs.iter().zip(&self.col_idx) {
            if fields.iter().any(|x| x.name == f.name) {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "the rows already have a column `{}`; give `{}` another name",
                        f.name,
                        f.text()
                    ),
                ));
            }
            fields.push(Field {
                name: f.name.clone(),
                ty: input.fields[i].ty,
                nullable: true,
            });
        }
        self.width = input.fields.len();
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let mut out = Vec::new();
        let key: Vec<Value> = self
            .group_idx
            .iter()
            .map(|&i| row.values[i].clone())
            .collect();
        if self.key.as_ref() != Some(&key) {
            out.extend(self.pending.drain(..));
            self.past.clear();
            self.key = Some(key);
        }
        let input = row.values.clone();
        for (f, &i) in self.funcs.iter().zip(&self.col_idx) {
            let v = match f.shift {
                Shift::Lag(n) if n <= self.past.len() => self.past[self.past.len() - n][i].clone(),
                _ => Value::Null,
            };
            row.values.push(v);
        }
        // This row is the `d`-th row after each waiting row.
        let len = self.pending.len();
        for (k, p) in self.pending.iter_mut().enumerate() {
            let d = len - k;
            for (j, (f, &i)) in self.funcs.iter().zip(&self.col_idx).enumerate() {
                if f.shift == Shift::Lead(d) {
                    p.values[self.width + j] = input[i].clone();
                }
            }
        }
        self.pending.push_back(row);
        while self.pending.len() > self.max_lead {
            out.extend(self.pending.pop_front());
        }
        if self.max_lag > 0 {
            self.past.push_back(input);
            if self.past.len() > self.max_lag {
                self.past.pop_front();
            }
        }
        Ok(match out.len() {
            0 => Outcome::Hold,
            1 => Outcome::Keep(out.pop().expect("one row")),
            _ => Outcome::Many(out),
        })
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(self.pending.drain(..).map(Ok)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::DataType;

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    #[test]
    fn quoted_column_names_round_trip() {
        for (expr, column, shift) in [
            ("lag(`売上, USD`)", "売上, USD", Shift::Lag(1)),
            ("lead(`a``b, c`, 2)", "a`b, c", Shift::Lead(2)),
            ("lag(`  gross  `, 3)", "  gross  ", Shift::Lag(3)),
        ] {
            let parsed = WindowFn::parse("x", expr).unwrap();
            assert_eq!(parsed.column, column);
            assert_eq!(parsed.shift, shift);
            assert_eq!(WindowFn::parse("x", &parsed.text()).unwrap(), parsed);
        }
        assert!(WindowFn::parse("x", "lag(`unclosed)").is_err());
        assert!(WindowFn::parse("x", "lag(`a`garbage)").is_err());
    }

    #[test]
    fn lag_and_lead_within_groups() {
        let schema = Schema::new(vec![
            Field::new("顧客", DataType::String),
            Field::new("金額", DataType::Integer),
        ]);
        let f = |n: &str, s: &str| WindowFn::parse(n, s).unwrap();
        let mut w = Window::new(
            vec!["顧客".into()],
            vec![
                f("前", "lag(金額)"),
                f("次", "lead(金額)"),
                f("次々", "lead(金額, 2)"),
            ],
        );
        w.output_schema(&schema).unwrap();
        let mut rows = Vec::new();
        for (c, v) in [("A", 1), ("A", 2), ("A", 3), ("B", 4)] {
            let row = Row {
                row: 1,
                values: vec![t(c), Value::Int(v)],
            };
            match w.apply(row).unwrap() {
                Outcome::Keep(r) => rows.push(r.values),
                Outcome::Many(rs) => rows.extend(rs.into_iter().map(|r| r.values)),
                Outcome::Hold => {}
                _ => panic!("unexpected"),
            }
        }
        rows.extend(w.finish().unwrap().map(|r| r.unwrap().values));
        let i = Value::Int;
        let n = Value::Null;
        assert_eq!(
            rows,
            [
                vec![t("A"), i(1), n.clone(), i(2), i(3)],
                vec![t("A"), i(2), i(1), i(3), n.clone()],
                vec![t("A"), i(3), i(2), n.clone(), n.clone()],
                vec![t("B"), i(4), n.clone(), n.clone(), n.clone()],
            ]
        );
        assert!(
            WindowFn::parse("x", "lad(金額)")
                .unwrap_err()
                .contains("did you mean `lag`")
        );
        assert!(WindowFn::parse("x", "lag(金額, 0)").is_err());
    }
}
