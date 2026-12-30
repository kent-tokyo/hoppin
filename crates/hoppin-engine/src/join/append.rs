//! Appending one input after another.

use super::*;

/// The rows of the first input (head), then those of the second (tail),
/// as Apache Hop's append streams. Tail rows wait until the head ends,
/// spilling to temporary files beyond the memory budget.
pub struct Append {
    pub(super) tail_schema: Option<Schema>,
    pub(super) held: Vec<Row>,
    pub(super) size: usize,
    pub(super) budget: usize,
    pub(super) dir: PathBuf,
    pub(super) runs: Vec<Run>,
}

impl Append {
    pub fn new(memory: Option<usize>) -> Append {
        Append {
            tail_schema: None,
            held: Vec::new(),
            size: 0,
            budget: memory.unwrap_or_else(step_memory),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
        }
    }
}

impl Transform for Append {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let tail = self
            .tail_schema
            .as_ref()
            .ok_or_else(|| DataError::new(Location::default(), "an append needs a second input"))?;
        let names =
            |s: &Schema| -> Vec<String> { s.fields.iter().map(|f| f.name.clone()).collect() };
        if names(input) != names(tail) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "head and tail send different columns:\n  head: {}\n  tail: {}\nAdd select / rename steps so that both send the same columns in the same order",
                    names(input).join(", "),
                    names(tail).join(", ")
                ),
            ));
        }
        Ok(input.clone())
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.tail_schema = Some(schema.clone());
        Ok(())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(Outcome::Keep(row))
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        self.size += row_size(&row);
        self.held.push(row);
        if self.size > self.budget {
            let run = Run::write(&self.dir, "append", self.held.drain(..))?;
            self.runs.push(run);
            self.size = 0;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let held = std::mem::take(&mut self.held);
        let runs = std::mem::take(&mut self.runs);
        Ok(replay(runs, held, |r| r))
    }
}

/// The rows of `runs` in order, then `held`, each through `f`.
pub(crate) fn replay<'a>(runs: Vec<Run>, held: Vec<Row>, f: impl Fn(Row) -> Row + 'a) -> Rows<'a> {
    let mut run_rows = runs.into_iter().map(|run| {
        // Each run is read whole: it is at most the memory budget.
        let mut rows = Vec::new();
        let mut r = run.reader()?;
        while let Some(row) = r.next_row()? {
            rows.push(row);
        }
        Ok::<_, DataError>(rows)
    });
    let mut current: std::vec::IntoIter<Row> = Vec::new().into_iter();
    let mut rest = Some(held);
    Box::new(std::iter::from_fn(move || {
        loop {
            if let Some(r) = current.next() {
                return Some(Ok(f(r)));
            }
            match run_rows.next() {
                Some(Ok(rows)) => current = rows.into_iter(),
                Some(Err(e)) => return Some(Err(e)),
                None => current = rest.take()?.into_iter(),
            }
        }
    }))
}
