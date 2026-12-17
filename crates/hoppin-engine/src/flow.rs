//! Small steps for tests and control flow, as in Apache Hop: rows written
//! in the definition (`data-grid`), stopping a run (`abort`), printing rows
//! (`log`) and a row for an empty input (`detect-empty`).

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};

use crate::transform::{Outcome, Rows, Transform};

/// `data-grid`: the rows of the definition, `repeat` times. Every column
/// is text (add a `cast` step for other types); an empty value is NULL.
pub struct GridSource {
    schema: Schema,
    rows: Vec<Vec<String>>,
    repeat: u64,
    pass: u64,
    next: usize,
    count: u64,
    name: String,
}

impl GridSource {
    pub fn new(name: &str, columns: &[String], rows: Vec<Vec<String>>, repeat: u64) -> GridSource {
        GridSource {
            schema: Schema::new(
                columns
                    .iter()
                    .map(|c| Field::new(c.clone(), DataType::String))
                    .collect(),
            ),
            rows,
            repeat,
            pass: 0,
            next: 0,
            count: 0,
            name: name.to_string(),
        }
    }
}

impl RecordSource for GridSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.rows.is_empty() {
            return Ok(None);
        }
        if self.next == self.rows.len() {
            self.next = 0;
            self.pass += 1;
        }
        if self.pass >= self.repeat {
            return Ok(None);
        }
        let values = self.rows[self.next]
            .iter()
            .map(|v| {
                if v.is_empty() {
                    Value::Null
                } else {
                    Value::Text(v.clone())
                }
            })
            .collect();
        self.next += 1;
        self.count += 1;
        Ok(Some(Item::Row(Row {
            row: self.count,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `abort`: fails the run when more than `threshold` rows arrive, so that
/// nothing is written.
pub struct Abort {
    step: String,
    threshold: u64,
    message: Option<String>,
    seen: u64,
    schema: Schema,
}

impl Abort {
    pub fn new(step: &str, threshold: u64, message: Option<String>) -> Abort {
        Abort {
            step: step.to_string(),
            threshold,
            message,
            seen: 0,
            schema: Schema::new(Vec::new()),
        }
    }
}

impl Transform for Abort {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.schema = input.clone();
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.seen += 1;
        if self.seen <= self.threshold {
            return Ok(Outcome::Keep(row));
        }
        let what = match &self.message {
            Some(m) => format!("step `{}` stopped the run: {m}", self.step),
            None => format!(
                "step `{}` stopped the run: {} reached it",
                self.step,
                if self.threshold == 0 {
                    "a row".to_string()
                } else {
                    format!("more than {} rows", self.threshold)
                }
            ),
        };
        Err(DataError::new(
            Location::default().with_row(row.row),
            format!(
                "{what} (first row past the limit: {})",
                show(&self.schema, &row, &[])
            ),
        ))
    }
}

/// `column=value, ...` for messages and the log.
fn show(schema: &Schema, row: &Row, only: &[usize]) -> String {
    schema
        .fields
        .iter()
        .zip(&row.values)
        .enumerate()
        .filter(|(i, _)| only.is_empty() || only.contains(i))
        .map(|(_, (f, v))| match v {
            Value::Null => format!("{}=NULL", f.name),
            v => format!("{}={v}", f.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `log`: passes rows on and prints them to standard error.
pub struct Log {
    step: String,
    columns: Vec<String>,
    limit: Option<u64>,
    message: Option<String>,
    schema: Schema,
    only: Vec<usize>,
    printed: u64,
}

impl Log {
    pub fn new(
        step: &str,
        columns: Vec<String>,
        limit: Option<u64>,
        message: Option<String>,
    ) -> Log {
        Log {
            step: step.to_string(),
            columns,
            limit,
            message,
            schema: Schema::new(Vec::new()),
            only: Vec::new(),
            printed: 0,
        }
    }
}

impl Transform for Log {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.only = self
            .columns
            .iter()
            .map(|c| {
                input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        crate::suggest::unknown_column(c, input),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        self.schema = input.clone();
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.limit.is_none_or(|l| self.printed < l) {
            if self.printed == 0
                && let Some(m) = &self.message
            {
                eprintln!("{}: {m}", self.step);
            }
            eprintln!("{}: {}", self.step, show(&self.schema, &row, &self.only));
            self.printed += 1;
        }
        Ok(Outcome::Keep(row))
    }
}

/// `detect-empty`: one row of NULLs when no row arrived; nothing otherwise.
#[derive(Default)]
pub struct DetectEmpty {
    width: usize,
    seen: bool,
}

impl Transform for DetectEmpty {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.width = input.fields.len();
        let mut out = input.clone();
        for f in &mut out.fields {
            f.nullable = true;
        }
        Ok(out)
    }

    fn apply(&mut self, _row: Row) -> Result<Outcome, DataError> {
        self.seen = true;
        Ok(Outcome::Skip)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.seen {
            return Ok(Box::new(std::iter::empty()));
        }
        let row = Row {
            row: 1,
            values: vec![Value::Null; self.width],
        };
        Ok(Box::new(std::iter::once(Ok(row))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_repeats_and_nulls() {
        let mut g = GridSource::new(
            "g",
            &["a".into(), "b".into()],
            vec![vec!["1".into(), "".into()], vec!["2".into(), "東京".into()]],
            2,
        );
        let mut got = Vec::new();
        while let Some(Item::Row(r)) = g.next_item().unwrap() {
            got.push(r.values);
        }
        assert_eq!(got.len(), 4);
        assert_eq!(got[0][1], Value::Null);
        assert_eq!(got[3][1], Value::Text("東京".into()));
        let mut none = GridSource::new("g", &["a".into()], vec![vec!["1".into()]], 0);
        assert!(none.next_item().unwrap().is_none());
    }

    #[test]
    fn abort_and_detect_empty() {
        let schema = Schema::new(vec![Field::new("id", DataType::String)]);
        let row = |n: u64| Row {
            row: n,
            values: vec![Value::Text(n.to_string())],
        };
        let mut a = Abort::new("止める", 1, None);
        a.output_schema(&schema).unwrap();
        assert!(matches!(a.apply(row(1)).unwrap(), Outcome::Keep(_)));
        let e = a.apply(row(2)).unwrap_err().to_string();
        assert!(
            e.contains("step `止める` stopped the run: more than 1 rows reached it")
                && e.contains("id=2"),
            "{e}"
        );

        let mut d = DetectEmpty::default();
        d.output_schema(&schema).unwrap();
        assert_eq!(d.finish().unwrap().count(), 1);
        let mut d = DetectEmpty::default();
        d.output_schema(&schema).unwrap();
        assert!(matches!(d.apply(row(1)).unwrap(), Outcome::Skip));
        assert_eq!(d.finish().unwrap().count(), 0);
    }
}
