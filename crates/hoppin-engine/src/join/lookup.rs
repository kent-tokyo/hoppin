//! Looking rows up in a second input.

use foldhash::fast::RandomState;

use super::*;

/// Adds columns from a lookup table (the second input) to every main row,
/// matched on key columns. A key found more than once takes the last
/// lookup row, as in Apache Hop's stream lookup. Main rows without a match
/// get the default values (empty if none). Main rows that arrive before
/// the lookup table is complete wait, spilling to temporary files beyond
/// the memory budget.
pub struct Lookup {
    /// Main column, lookup column.
    pub(super) keys: Vec<(String, String)>,
    /// Lookup column, output column.
    pub(super) values: Vec<(String, String)>,
    /// Output column, value.
    pub(super) defaults: Vec<(String, String)>,
    pub(super) lookup_schema: Option<Schema>,
    pub(super) mi: Vec<usize>,
    pub(super) li: Vec<usize>,
    pub(super) vi: Vec<usize>,
    pub(super) fallback: Vec<Value>,
    pub(super) table: HashMap<String, Vec<Value>, RandomState>,
    pub(super) complete: bool,
    pub(super) first: bool,
    pub(super) held: Vec<Row>,
    pub(super) size: usize,
    pub(super) budget: usize,
    pub(super) dir: PathBuf,
    pub(super) runs: Vec<Run>,
}

impl Lookup {
    pub fn new(
        keys: Vec<(String, String)>,
        values: Vec<(String, String)>,
        defaults: Vec<(String, String)>,
        memory: Option<usize>,
    ) -> Lookup {
        Lookup {
            keys,
            values,
            defaults,
            lookup_schema: None,
            mi: Vec::new(),
            li: Vec::new(),
            vi: Vec::new(),
            fallback: Vec::new(),
            table: HashMap::default(),
            complete: false,
            first: false,
            held: Vec::new(),
            size: 0,
            budget: memory.unwrap_or(DEFAULT_MEMORY),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
        }
    }

    /// A key found more than once takes its first row instead of its last.
    pub fn keep_first(&mut self, first: bool) {
        self.first = first;
    }

    pub(super) fn add(&self, mut row: Row) -> Row {
        let key: Vec<&Value> = self.mi.iter().map(|&i| &row.values[i]).collect();
        match self.table.get(&key_text(&key)) {
            Some(v) => row.values.extend(v.iter().cloned()),
            None => row.values.extend(self.fallback.iter().cloned()),
        }
        row
    }
}

impl Transform for Lookup {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let look = self
            .lookup_schema
            .clone()
            .ok_or_else(|| DataError::new(Location::default(), "a lookup needs a second input"))?;
        let (main, other): (Vec<String>, Vec<String>) = self.keys.iter().cloned().unzip();
        self.mi = index(&main, input, "main input")?;
        self.li = index(&other, &look, "lookup input")?;
        same_types(input, &self.mi, &look, &self.li, ("main", "lookup"))?;
        let (from, to): (Vec<String>, Vec<String>) = self.values.iter().cloned().unzip();
        self.vi = index(&from, &look, "lookup input")?;
        let mut fields = input.fields.clone();
        self.fallback.clear();
        for (&i, name) in self.vi.iter().zip(&to) {
            if input.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "the main input already has a column `{name}`; give the looked-up column another name, for example values = {{ \"{}\" = \"{name}_2\" }}",
                        look.fields[i].name
                    ),
                ));
            }
            let ty = look.fields[i].ty;
            let default = match self.defaults.iter().find(|(c, _)| c == name) {
                Some((_, text)) => cast(&Value::Text(text.clone()), ty).map_err(|e| {
                    DataError::new(
                        Location::default(),
                        format!("column `{name}` is {ty}: the default {e}"),
                    )
                })?,
                None => Value::Null,
            };
            self.fallback.push(default);
            fields.push(Field::new(name.clone(), ty));
        }
        for (c, _) in &self.defaults {
            if !to.contains(c) {
                let known = Schema::new(
                    to.iter()
                        .map(|n| Field::new(n.clone(), DataType::String))
                        .collect(),
                );
                return Err(missing(c, &known, "defaults"));
            }
        }
        Ok(Schema::new(fields))
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.lookup_schema = Some(schema.clone());
        Ok(())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.complete {
            return Ok(Outcome::Keep(self.add(row)));
        }
        self.size += row_size(&row);
        self.held.push(row);
        if self.size > self.budget {
            let run = Run::write(&self.dir, "lookup", self.held.drain(..))?;
            self.runs.push(run);
            self.size = 0;
        }
        Ok(Outcome::Hold)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        let key: Vec<&Value> = self.li.iter().map(|&i| &row.values[i]).collect();
        let key = key_text(&key);
        if self.first && self.table.contains_key(&key) {
            return Ok(());
        }
        let values = self.vi.iter().map(|&i| row.values[i].clone()).collect();
        self.table.insert(key, values);
        Ok(())
    }

    fn second_done(&mut self) -> Result<Rows<'_>, DataError> {
        self.complete = true;
        let held = std::mem::take(&mut self.held);
        let runs = std::mem::take(&mut self.runs);
        let this = &*self;
        Ok(replay(runs, held, move |r| this.add(r)))
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.complete {
            return Ok(Box::new(std::iter::empty()));
        }
        // Only reached when the step runs without its second input.
        self.second_done()
    }
}
