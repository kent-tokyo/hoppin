//! Hop Field Splitter's default (enclosure-preserving) splitting behavior.
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

/// Match Hop Const.splitString's enclosure handling, including dropping an
/// unfinished quoted fragment and trailing empty parts.
fn split(text: &str, separator: &str, enclosure: &str) -> Vec<String> {
    let mut chunks: Vec<&str> = text.split(separator).collect();
    if !text.is_empty() {
        while chunks.last() == Some(&"") {
            chunks.pop();
        }
    }
    let mut output = Vec::new();
    let mut pending: Option<String> = None;
    for chunk in chunks {
        let contains = chunk.contains(enclosure);
        if !contains {
            if let Some(current) = &mut pending {
                current.push_str(separator);
                current.push_str(chunk);
            } else {
                output.push(chunk.to_string());
            }
            continue;
        }
        let odd = chunk.matches(enclosure).count() % 2 == 1;
        if let Some(current) = &mut pending {
            current.push_str(separator);
            current.push_str(chunk);
            if odd {
                output.push(pending.take().unwrap());
            }
        } else if odd {
            pending = Some(chunk.to_string());
        } else {
            output.push(chunk.to_string());
        }
    }
    output
}

/// Hop's escape-only path joins fragments after an escaped delimiter. Like
/// Java String.split, trailing empty fragments are discarded before joining.
fn split_escaped(text: &str, separator: &str, escape: &str) -> Vec<String> {
    let mut chunks: Vec<&str> = text.split(separator).collect();
    if !text.is_empty() {
        while chunks.last() == Some(&"") {
            chunks.pop();
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut join_next = false;
    for chunk in chunks {
        let join_previous = join_next;
        join_next = false;
        let mut current = if chunk == escape {
            join_next = true;
            separator.to_string()
        } else if let Some(prefix) = chunk.strip_suffix(escape) {
            join_next = true;
            format!("{prefix}{separator}")
        } else {
            chunk.to_string()
        };
        if join_previous {
            let mut previous = out.pop().unwrap_or_default();
            previous.push_str(&current);
            current = previous;
        }
        out.push(current);
    }
    out
}

/// Hop processes escapes only in chunks containing an enclosure when both
/// options are set. Preserve that ordering, including unfinished fragments.
fn split_combined(
    text: &str,
    separator: &str,
    enclosure: &str,
    escape: &str,
) -> Result<Vec<String>, String> {
    let mut chunks: Vec<&str> = text.split(separator).collect();
    if !text.is_empty() {
        while chunks.last() == Some(&"") {
            chunks.pop();
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut join_next = false;
    for chunk in chunks {
        if !chunk.contains(enclosure) {
            if let Some(value) = &mut pending {
                value.push_str(separator);
                value.push_str(chunk);
            } else {
                out.push(chunk.to_string());
            }
            continue;
        }
        let mut add = join_next;
        join_next = false;
        let mut current = if chunk == escape {
            join_next = true;
            separator.to_string()
        } else if let Some(prefix) = chunk.strip_suffix(escape) {
            join_next = true;
            format!("{prefix}{separator}")
        } else {
            chunk.to_string()
        };
        if add {
            let previous = out.pop().ok_or(
                "Hop Field Splitter cannot join an escaped fragment without a preceding output",
            )?;
            current = previous + &current;
        }
        let odd = current.matches(enclosure).count() % 2 == 1;
        if let Some(value) = &mut pending {
            value.push_str(separator);
            value.push_str(&current);
            add = odd;
        } else {
            pending = Some(current);
            add |= !odd;
        }
        if add {
            out.push(pending.take().expect("pending split fragment"));
        }
    }
    Ok(out)
}

pub struct HopFieldSplit {
    column: String,
    separator: String,
    enclosure: String,
    escape: Option<String>,
    into: Vec<String>,
    keep: bool,
    index: usize,
}
impl HopFieldSplit {
    pub fn new(
        column: String,
        separator: String,
        enclosure: String,
        into: Vec<String>,
        keep: bool,
    ) -> Self {
        Self {
            column,
            separator,
            enclosure,
            escape: None,
            into,
            keep,
            index: 0,
        }
    }
    pub fn with_escape(mut self, escape: Option<String>) -> Self {
        self.escape = escape;
        self
    }
}
impl Transform for HopFieldSplit {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if self.separator.is_empty()
            || self.into.is_empty()
            || (self.enclosure.is_empty() && self.escape.as_deref().is_none_or(str::is_empty))
        {
            return Err(DataError::new(
                Location::default(),
                "field split requires a separator, output fields and an enclosure or escape",
            ));
        }
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let mut fields = input.fields.clone();
        let at = if self.keep {
            fields.len()
        } else {
            fields.remove(self.index);
            self.index
        };
        for (i, name) in self.into.iter().enumerate() {
            if name.is_empty() || fields.iter().any(|f| f.name == *name) {
                return Err(DataError::new(
                    Location::default(),
                    format!("field split output `{name}` is empty or already exists"),
                ));
            }
            fields.insert(at + i, Field::new(name, DataType::String));
        }
        Ok(Schema::new(fields))
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let values = match &row.values[self.index] {
            Value::Null => Vec::new(),
            v => if let Some(escape) = self.escape.as_deref().filter(|s| !s.is_empty()) {
                if self.enclosure.is_empty() {
                    split_escaped(&v.to_string(), &self.separator, escape)
                } else {
                    split_combined(&v.to_string(), &self.separator, &self.enclosure, escape)
                        .map_err(|reason| DataError::new(Location::default(), reason))?
                }
            } else {
                split(&v.to_string(), &self.separator, &self.enclosure)
            }
            .into_iter()
            .take(self.into.len())
            .map(|s| {
                if s.is_empty() {
                    Value::Null
                } else {
                    Value::Text(s)
                }
            })
            .collect::<Vec<_>>(),
        };
        let mut values = values;
        values.resize(self.into.len(), Value::Null);
        let at = if self.keep {
            row.values.len()
        } else {
            row.values.remove(self.index);
            self.index
        };
        row.values.splice(at..at, values);
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hop_enclosures_preserve_quotes_and_handle_unfinished_parts() {
        assert_eq!(
            split(r#"ACME,"Tokyo, Japan",JPY"#, ",", "\""),
            ["ACME", "\"Tokyo, Japan\"", "JPY"]
        );
        assert_eq!(split(r#"a,"unclosed,x"#, ",", "\""), ["a"]);
        assert_eq!(split("a,,", ",", "\""), ["a"]);
        assert_eq!(split("", ",", "\""), [""]);
        assert_eq!(split("a|<<x|y>>|b", "|", "<<"), ["a"]); // unmatched multi-character enclosure
        assert_eq!(split("a|##x|y##|b", "|", "##"), ["a", "##x|y##", "b"]);
    }
    #[test]
    fn combined_enclosure_and_escape_follow_hop_chunk_order() {
        assert_eq!(
            split_combined(r#"ACME,"Tokyo, Japan",JPY"#, ",", "\"", "\\").unwrap(),
            ["ACME", "\"Tokyo, Japan\"", "JPY"]
        );
        assert_eq!(
            split_combined(r#"A\,B,"C,D",E"#, ",", "\"", "\\").unwrap(),
            ["A\\", "B", "\"C,D\"", "E"]
        );
        assert_eq!(
            split_combined(r#""AB"\,"CD",X"#, ",", "\"", "\\").unwrap(),
            ["\"AB\",\"CD\"", "X"]
        );
        assert_eq!(
            split_combined(r#""x"\,plain,"y""#, ",", "\"", "\\").unwrap(),
            ["\"x\",", "plain\"y\""]
        );
        assert!(split_combined(r#""A\,B",C"#, ",", "\"", "\\").is_err());
        assert_eq!(
            split_combined(r#"a,"unfinished,x"#, ",", "\"", "\\").unwrap(),
            ["a"]
        );
    }

    #[test]
    fn escaped_delimiters_follow_hop_rules() {
        assert_eq!(
            split_escaped(r"corp\, ltd,USD", ",", r"\"),
            ["corp, ltd", "USD"]
        );
        assert_eq!(split_escaped(r"a\,b\,c,d", ",", r"\"), ["a,b,c", "d"]);
        assert_eq!(split_escaped(r"a,\,b", ",", r"\"), ["a", ",b"]);
        assert_eq!(split_escaped(r"a\,", ",", r"\"), ["a,"]);
        assert_eq!(split_escaped("a,,", ",", r"\"), ["a"]);
        assert_eq!(split_escaped("", ",", r"\"), [""]);
        assert_eq!(split_escaped(r"a##||b||c", "||", "##"), ["a||b", "c"]);
    }

    #[test]
    fn schema_order_empty_values_and_collisions() {
        let schema = Schema::new(vec![
            Field::new("source", DataType::String),
            Field::new("tail", DataType::Integer),
        ]);
        for keep in [false, true] {
            let mut step = HopFieldSplit::new(
                "source".into(),
                ",".into(),
                "\"".into(),
                vec!["x".into(), "y".into(), "z".into()],
                keep,
            );
            let out = step.output_schema(&schema).unwrap();
            let expected: Vec<&str> = if keep {
                vec!["source", "tail", "x", "y", "z"]
            } else {
                vec!["x", "y", "z", "tail"]
            };
            assert_eq!(out.names().collect::<Vec<_>>(), expected);
            let Outcome::Keep(row) = step
                .apply(Row {
                    row: 1,
                    values: vec![Value::Text("a,,".into()), Value::Int(7)],
                })
                .unwrap()
            else {
                panic!()
            };
            let start = if keep { 2 } else { 0 };
            assert_eq!(
                &row.values[start..start + 3],
                &[Value::Text("a".into()), Value::Null, Value::Null]
            );
        }
        assert!(
            HopFieldSplit::new(
                "source".into(),
                ",".into(),
                "\"".into(),
                vec!["tail".into()],
                false
            )
            .output_schema(&schema)
            .is_err()
        );
    }
}
