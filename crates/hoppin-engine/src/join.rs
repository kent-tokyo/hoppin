//! Steps with two inputs: `join` (inner, left, right and full joins on
//! key columns), `lookup` (add columns from a lookup table) and `append`
//! (one input after the other).
//!
//! Both take the rows of their two inputs in whatever order they arrive and
//! never wait for one input while the other is blocked, so a pipeline where
//! both inputs come from the same step cannot deadlock. What they hold back
//! is kept within a memory budget and spills to temporary files beyond it.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::blocking::{Sort, SortKey, key_text};
use crate::spill::{DEFAULT_MEMORY, Run, cmp_values, row_size};
use crate::transform::{Outcome, Rows, Transform, cast};

fn missing(name: &str, schema: &Schema, side: &str) -> DataError {
    let msg = crate::suggest::unknown_column(name, schema);
    DataError::new(Location::default(), format!("{side}: {msg}"))
}

fn index(names: &[String], schema: &Schema, side: &str) -> Result<Vec<usize>, DataError> {
    names
        .iter()
        .map(|n| schema.index_of(n).ok_or_else(|| missing(n, schema, side)))
        .collect()
}

/// Key columns of both sides must have the same type, or no row would match.
fn same_types(
    a: &Schema,
    ai: &[usize],
    b: &Schema,
    bi: &[usize],
    names: (&str, &str),
) -> Result<(), DataError> {
    for (&i, &j) in ai.iter().zip(bi) {
        let (fa, fb) = (&a.fields[i], &b.fields[j]);
        let num = |t: DataType| {
            matches!(
                t,
                DataType::Integer | DataType::Decimal { .. } | DataType::Float
            )
        };
        if fa.ty != fb.ty && !(num(fa.ty) && num(fb.ty)) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "key `{}` ({}) is {} but `{}` ({}) is {}, so no row would match; add a cast step so that both are the same type, for example columns = {{ \"{}\" = \"{}\" }}",
                    fa.name, names.0, fa.ty, fb.name, names.1, fb.ty, fb.name, fa.ty
                ),
            ));
        }
    }
    Ok(())
}

/// How a [`Join`] treats rows without a partner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinType {
    Inner,
    Left,
    Right,
    Full,
    /// Every left row with every right row (no keys), as Apache Hop's Join
    /// rows (cartesian product).
    Cross,
}

impl JoinType {
    pub fn parse(s: &str) -> Result<JoinType, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "inner" => JoinType::Inner,
            "left" | "left outer" => JoinType::Left,
            "right" | "right outer" => JoinType::Right,
            "full" | "full outer" => JoinType::Full,
            "cross" => JoinType::Cross,
            _ => {
                return Err(format!(
                    "unknown join type `{s}` (inner, left, right, full, cross)"
                ));
            }
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            JoinType::Inner => "inner",
            JoinType::Left => "left",
            JoinType::Right => "right",
            JoinType::Full => "full",
            JoinType::Cross => "cross",
        }
    }
}

/// Joins the main (left) rows with the rows of the second (right) input
/// on key columns. The output has the left columns, then the right
/// columns (a name that is already taken gets `_1`, `_2`, ... as in
/// Apache Hop), sorted by the key; rows with equal keys keep their order.
/// Empty keys match each other, as in Apache Hop's merge join.
pub struct Join {
    how: JoinType,
    left_keys: Vec<String>,
    right_keys: Vec<String>,
    li: Vec<usize>,
    ri: Vec<usize>,
    right_schema: Option<Schema>,
    left: Sort,
    right: Sort,
    lw: usize,
    rw: usize,
}

impl Join {
    pub fn new(
        how: JoinType,
        left_keys: Vec<String>,
        right_keys: Vec<String>,
        memory: Option<usize>,
    ) -> Join {
        // Each side gets half of the budget.
        let half = memory.unwrap_or(DEFAULT_MEMORY) / 2;
        let sort =
            |k: &[String]| Sort::new(k.iter().map(|c| SortKey::plain(c)).collect(), Some(half));
        Join {
            how,
            left: sort(&left_keys),
            right: sort(&right_keys),
            left_keys,
            right_keys,
            li: Vec::new(),
            ri: Vec::new(),
            right_schema: None,
            lw: 0,
            rw: 0,
        }
    }
}

/// `name`, or `name_1`, `name_2`, ... when it is taken (ignoring case).
fn free_name(name: &str, taken: &[Field]) -> String {
    let used = |n: &str| taken.iter().any(|f| f.name.eq_ignore_ascii_case(n));
    if !used(name) {
        return name.to_string();
    }
    (1..)
        .map(|i| format!("{name}_{i}"))
        .find(|n| !used(n))
        .expect("some name is free")
}

fn cmp_keys(a: &Row, ai: &[usize], b: &Row, bi: &[usize]) -> Ordering {
    for (&i, &j) in ai.iter().zip(bi) {
        match cmp_values(&a.values[i], &b.values[j]) {
            Ordering::Equal => {}
            o => return o,
        }
    }
    Ordering::Equal
}

/// Reads the next group of rows with equal keys.
struct Groups<'a> {
    rows: Rows<'a>,
    keys: Vec<usize>,
    next: Option<Row>,
}

impl<'a> Groups<'a> {
    fn new(mut rows: Rows<'a>, keys: Vec<usize>) -> Result<Groups<'a>, DataError> {
        let next = rows.next().transpose()?;
        Ok(Groups { rows, keys, next })
    }

    fn group(&mut self) -> Result<Vec<Row>, DataError> {
        let Some(first) = self.next.take() else {
            return Ok(Vec::new());
        };
        let mut g = vec![first];
        loop {
            match self.rows.next().transpose()? {
                Some(r) if cmp_keys(&r, &self.keys, &g[0], &self.keys) == Ordering::Equal => {
                    g.push(r)
                }
                other => {
                    self.next = other;
                    return Ok(g);
                }
            }
        }
    }
}

impl Transform for Join {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let right = self
            .right_schema
            .clone()
            .ok_or_else(|| DataError::new(Location::default(), "a join needs a second input"))?;
        if self.left_keys.len() != self.right_keys.len() {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "{} left keys but {} right keys; give one right key for each left key",
                    self.left_keys.len(),
                    self.right_keys.len()
                ),
            ));
        }
        self.li = index(&self.left_keys, input, "left input")?;
        self.ri = index(&self.right_keys, &right, "right input")?;
        same_types(input, &self.li, &right, &self.ri, ("left", "right"))?;
        self.left.output_schema(input)?;
        self.right.output_schema(&right)?;
        self.lw = input.len();
        self.rw = right.len();
        let mut fields = input.fields.clone();
        for f in &right.fields {
            let name = free_name(&f.name, &fields);
            fields.push(Field { name, ..f.clone() });
        }
        Ok(Schema::new(fields))
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.right_schema = Some(schema.clone());
        Ok(())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.left.apply(row)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        self.right.apply(row).map(|_| ())
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let (how, lw, rw) = (self.how, self.lw, self.rw);
        let (li, ri) = (self.li.clone(), self.ri.clone());
        let mut l = Groups::new(self.left.finish()?, li.clone())?;
        let mut r = Groups::new(self.right.finish()?, ri.clone())?;
        let keep_left = matches!(how, JoinType::Left | JoinType::Full);
        let keep_right = matches!(how, JoinType::Right | JoinType::Full);
        let mut lg = l.group()?;
        let mut rg = r.group()?;
        let mut out: std::vec::IntoIter<Row> = Vec::new().into_iter();
        let pad_right = move |a: Row| {
            let mut values = a.values;
            values.resize(lw + rw, Value::Null);
            Row { row: a.row, values }
        };
        let pad_left = move |b: Row| {
            let mut values = vec![Value::Null; lw];
            values.extend(b.values);
            Row { row: b.row, values }
        };
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if let Some(row) = out.next() {
                    return Some(Ok(row));
                }
                let mut step = || -> Result<Option<Vec<Row>>, DataError> {
                    let order = match (lg.first(), rg.first()) {
                        (None, None) => return Ok(None),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(a), Some(b)) => cmp_keys(a, &li, b, &ri),
                    };
                    let rows = match order {
                        Ordering::Less => {
                            let g = std::mem::replace(&mut lg, l.group()?);
                            if keep_left {
                                g.into_iter().map(pad_right).collect()
                            } else {
                                Vec::new()
                            }
                        }
                        Ordering::Greater => {
                            let g = std::mem::replace(&mut rg, r.group()?);
                            if keep_right {
                                g.into_iter().map(pad_left).collect()
                            } else {
                                Vec::new()
                            }
                        }
                        Ordering::Equal => {
                            let a = std::mem::replace(&mut lg, l.group()?);
                            let b = std::mem::replace(&mut rg, r.group()?);
                            let mut rows = Vec::with_capacity(a.len() * b.len());
                            for x in &a {
                                for y in &b {
                                    let mut values = x.values.clone();
                                    values.extend(y.values.iter().cloned());
                                    rows.push(Row { row: x.row, values });
                                }
                            }
                            rows
                        }
                    };
                    Ok(Some(rows))
                };
                match step() {
                    Ok(Some(rows)) => out = rows.into_iter(),
                    Ok(None) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
        })))
    }
}

/// Adds columns from a lookup table (the second input) to every main row,
/// matched on key columns. A key found more than once takes the last
/// lookup row, as in Apache Hop's stream lookup. Main rows without a match
/// get the default values (empty if none). Main rows that arrive before
/// the lookup table is complete wait, spilling to temporary files beyond
/// the memory budget.
pub struct Lookup {
    /// Main column, lookup column.
    keys: Vec<(String, String)>,
    /// Lookup column, output column.
    values: Vec<(String, String)>,
    /// Output column, value.
    defaults: Vec<(String, String)>,
    lookup_schema: Option<Schema>,
    mi: Vec<usize>,
    li: Vec<usize>,
    vi: Vec<usize>,
    fallback: Vec<Value>,
    table: HashMap<String, Vec<Value>>,
    complete: bool,
    first: bool,
    held: Vec<Row>,
    size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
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
            table: HashMap::new(),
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

    fn add(&self, mut row: Row) -> Row {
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

/// The rows of the first input (head), then those of the second (tail),
/// as Apache Hop's append streams. Tail rows wait until the head ends,
/// spilling to temporary files beyond the memory budget.
pub struct Append {
    tail_schema: Option<Schema>,
    held: Vec<Row>,
    size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
}

impl Append {
    pub fn new(memory: Option<usize>) -> Append {
        Append {
            tail_schema: None,
            held: Vec::new(),
            size: 0,
            budget: memory.unwrap_or(DEFAULT_MEMORY),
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
fn replay<'a>(runs: Vec<Run>, held: Vec<Row>, f: impl Fn(Row) -> Row + 'a) -> Rows<'a> {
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

/// Compares two versions of a table (the main input is the reference, the
/// second input the new version) on key columns and adds a flag to each
/// row: `identical`, `changed` (a value column differs), `new` (only in
/// the new version) or `deleted` (only in the reference). Deleted rows are
/// the reference rows, the others the new rows; the output has the
/// reference's columns and is sorted by the key, as in Apache Hop's merge
/// rows (diff).
pub struct Diff {
    keys: Vec<String>,
    values: Vec<String>,
    flag: String,
    compare_schema: Option<Schema>,
    ki: Vec<usize>,
    vi: Vec<usize>,
    /// Reference column positions in the compare rows.
    map: Vec<usize>,
    reference: Sort,
    compare: Sort,
}

impl Diff {
    pub fn new(
        keys: Vec<String>,
        values: Vec<String>,
        flag: String,
        memory: Option<usize>,
    ) -> Diff {
        let half = memory.unwrap_or(DEFAULT_MEMORY) / 2;
        let sort = || Sort::new(keys.iter().map(|c| SortKey::plain(c)).collect(), Some(half));
        Diff {
            reference: sort(),
            compare: sort(),
            keys,
            values,
            flag,
            compare_schema: None,
            ki: Vec::new(),
            vi: Vec::new(),
            map: Vec::new(),
        }
    }
}

impl Transform for Diff {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let compare = self
            .compare_schema
            .clone()
            .ok_or_else(|| DataError::new(Location::default(), "a diff needs a second input"))?;
        self.map = input
            .fields
            .iter()
            .map(|f| {
                compare.index_of(&f.name).ok_or_else(|| {
                    let msg = crate::suggest::unknown_column(&f.name, &compare);
                    DataError::new(
                        Location::default(),
                        format!("the compared rows need every column of the reference rows: {msg}"),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        self.ki = index(&self.keys, input, "reference")?;
        same_types(
            input,
            &self.ki,
            &compare,
            &self.ki.iter().map(|&i| self.map[i]).collect::<Vec<_>>(),
            ("reference", "compare"),
        )?;
        self.vi = if self.values.is_empty() {
            (0..input.len()).filter(|i| !self.ki.contains(i)).collect()
        } else {
            index(&self.values, input, "reference")?
        };
        if input.index_of(&self.flag).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; set `flag` to another name",
                    self.flag
                ),
            ));
        }
        self.reference.output_schema(input)?;
        self.compare.output_schema(&compare)?;
        let mut fields = input.fields.clone();
        fields.push(Field::new(self.flag.clone(), DataType::String));
        Ok(Schema::new(fields))
    }

    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.compare_schema = Some(schema.clone());
        Ok(())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.reference.apply(row)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        self.compare.apply(row).map(|_| ())
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let ki = self.ki.clone();
        let ci: Vec<usize> = ki.iter().map(|&i| self.map[i]).collect();
        let (vi, map) = (self.vi.clone(), self.map.clone());
        let mut a = Groups::new(self.reference.finish()?, ki.clone())?;
        let mut b = Groups::new(self.compare.finish()?, ci.clone())?;
        let mut ag = a.group()?;
        let mut bg = b.group()?;
        let flagged = |mut values: Vec<Value>, row: u64, flag: &str| {
            values.push(Value::Text(flag.to_string()));
            Row { row, values }
        };
        let from_compare =
            move |r: &Row| -> Vec<Value> { map.iter().map(|&j| r.values[j].clone()).collect() };
        let mut out: std::vec::IntoIter<Row> = Vec::new().into_iter();
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if let Some(row) = out.next() {
                    return Some(Ok(row));
                }
                let mut step = || -> Result<Option<Vec<Row>>, DataError> {
                    let order = match (ag.first(), bg.first()) {
                        (None, None) => return Ok(None),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(x), Some(y)) => cmp_keys(x, &ki, y, &ci),
                    };
                    let rows = match order {
                        Ordering::Less => std::mem::replace(&mut ag, a.group()?)
                            .into_iter()
                            .map(|r| flagged(r.values, r.row, "deleted"))
                            .collect(),
                        Ordering::Greater => std::mem::replace(&mut bg, b.group()?)
                            .into_iter()
                            .map(|r| flagged(from_compare(&r), r.row, "new"))
                            .collect(),
                        Ordering::Equal => {
                            let x = std::mem::replace(&mut ag, a.group()?);
                            let y = std::mem::replace(&mut bg, b.group()?);
                            let n = x.len().max(y.len());
                            let mut rows = Vec::with_capacity(n);
                            for k in 0..n {
                                rows.push(match (x.get(k), y.get(k)) {
                                    (Some(old), Some(new)) => {
                                        let values = from_compare(new);
                                        let same = vi.iter().all(|&i| {
                                            cmp_values(&old.values[i], &values[i])
                                                == Ordering::Equal
                                        });
                                        let flag = if same { "identical" } else { "changed" };
                                        flagged(values, new.row, flag)
                                    }
                                    (Some(old), None) => {
                                        flagged(old.values.clone(), old.row, "deleted")
                                    }
                                    (None, Some(new)) => flagged(from_compare(new), new.row, "new"),
                                    (None, None) => unreachable!("k < n"),
                                });
                            }
                            rows
                        }
                    };
                    Ok(Some(rows))
                };
                match step() {
                    Ok(Some(rows)) => out = rows.into_iter(),
                    Ok(None) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(names: &[&str]) -> Schema {
        Schema::new(
            names
                .iter()
                .map(|n| Field::new(*n, DataType::String))
                .collect(),
        )
    }

    fn row(n: u64, v: &[&str]) -> Row {
        Row {
            row: n,
            values: v
                .iter()
                .map(|s| {
                    if s.is_empty() {
                        Value::Null
                    } else {
                        Value::Text(s.to_string())
                    }
                })
                .collect(),
        }
    }

    fn texts(rows: Vec<Row>) -> Vec<String> {
        rows.into_iter()
            .map(|r| {
                r.values
                    .iter()
                    .map(|v| {
                        if v.is_null() {
                            "-".into()
                        } else {
                            v.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect()
    }

    fn join(how: JoinType, memory: Option<usize>) -> Vec<String> {
        let mut j = Join::new(how, vec!["k".into()], vec!["k".into()], memory);
        j.second_input(&schema(&["k", "b"])).unwrap();
        let s = j.output_schema(&schema(&["k", "a"])).unwrap();
        assert_eq!(
            s.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["k", "a", "k_1", "b"]
        );
        for (i, (k, a)) in [("2", "x"), ("1", "y"), ("2", "z"), ("4", "w")]
            .iter()
            .enumerate()
        {
            assert!(matches!(
                j.apply(row(i as u64, &[k, a])).unwrap(),
                Outcome::Hold
            ));
        }
        for (k, b) in [("3", "p"), ("2", "q"), ("1", "r"), ("2", "s")] {
            j.apply_second(row(0, &[k, b])).unwrap();
        }
        let rows: Vec<Row> = j.finish().unwrap().map(Result::unwrap).collect();
        texts(rows)
    }

    #[test]
    fn join_types() {
        let inner = ["1,y,1,r", "2,x,2,q", "2,x,2,s", "2,z,2,q", "2,z,2,s"];
        assert_eq!(join(JoinType::Inner, None), inner);
        assert_eq!(join(JoinType::Inner, Some(64)), inner);
        let mut left = inner.to_vec();
        left.push("4,w,-,-");
        assert_eq!(join(JoinType::Left, None), left);
        let mut right = inner.to_vec();
        right.insert(5, "-,-,3,p");
        assert_eq!(join(JoinType::Right, None), right);
        let full = [
            "1,y,1,r", "2,x,2,q", "2,x,2,s", "2,z,2,q", "2,z,2,s", "-,-,3,p", "4,w,-,-",
        ];
        assert_eq!(join(JoinType::Full, Some(64)), full);
    }

    #[test]
    fn join_key_errors() {
        let mut j = Join::new(JoinType::Inner, vec!["k".into()], vec!["kk".into()], None);
        j.second_input(&schema(&["key", "b"])).unwrap();
        let e = j.output_schema(&schema(&["k"])).unwrap_err().message;
        assert!(e.contains("right input") && e.contains("kk"), "{e}");
        let mut j = Join::new(JoinType::Inner, vec!["k".into()], vec!["k".into()], None);
        let mut s = schema(&["k"]);
        s.fields[0].ty = DataType::Integer;
        j.second_input(&s).unwrap();
        let e = j.output_schema(&schema(&["k"])).unwrap_err().message;
        assert!(e.contains("cast"), "{e}");
    }

    #[test]
    fn lookup_waits_for_the_table() {
        for memory in [None, Some(64)] {
            let mut l = Lookup::new(
                vec![("code".into(), "コード".into())],
                vec![("名前".into(), "商品名".into())],
                vec![("商品名".into(), "不明".into())],
                memory,
            );
            l.second_input(&schema(&["コード", "名前"])).unwrap();
            let s = l.output_schema(&schema(&["code", "qty"])).unwrap();
            assert_eq!(s.fields[2].name, "商品名");
            let mut out = Vec::new();
            for (i, c) in ["A", "B", "Z"].iter().enumerate() {
                assert!(matches!(
                    l.apply(row(i as u64, &[c, "1"])).unwrap(),
                    Outcome::Hold
                ));
            }
            l.apply_second(row(0, &["A", "りんご"])).unwrap();
            l.apply_second(row(0, &["B", "みかん"])).unwrap();
            l.apply_second(row(0, &["B", "ぶどう"])).unwrap();
            out.extend(l.second_done().unwrap().map(Result::unwrap));
            match l.apply(row(9, &["A", "2"])).unwrap() {
                Outcome::Keep(r) => out.push(r),
                _ => panic!("kept"),
            }
            assert!(l.finish().unwrap().next().is_none());
            assert_eq!(
                texts(out),
                ["A,1,りんご", "B,1,ぶどう", "Z,1,不明", "A,2,りんご"]
            );
        }
    }

    #[test]
    fn lookup_keep_first() {
        let mut l = Lookup::new(
            vec![("k".into(), "k".into())],
            vec![("v".into(), "v".into())],
            Vec::new(),
            None,
        );
        l.keep_first(true);
        l.second_input(&schema(&["k", "v"])).unwrap();
        l.output_schema(&schema(&["k"])).unwrap();
        l.apply_second(row(0, &["A", "1"])).unwrap();
        l.apply_second(row(0, &["A", "2"])).unwrap();
        assert!(l.second_done().unwrap().next().is_none());
        match l.apply(row(1, &["A"])).unwrap() {
            Outcome::Keep(r) => assert_eq!(texts(vec![r]), ["A,1"]),
            _ => panic!("kept"),
        }
    }

    #[test]
    fn diff_flags_rows() {
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), Some(1));
        // The new version has its columns in another order.
        d.second_input(&schema(&["a", "k", "memo"])).unwrap();
        let s = d.output_schema(&schema(&["k", "a"])).unwrap();
        assert_eq!(s.fields.last().unwrap().name, "flag");
        for (i, v) in [["1", "x"], ["2", "y"], ["3", "z"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["X", "1", "m"], ["z", "3", ""], ["w", "4", ""]]
            .iter()
            .enumerate()
        {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(
            texts(out),
            ["1,X,changed", "2,y,deleted", "3,z,identical", "4,w,new"]
        );
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None);
        d.second_input(&schema(&["k"])).unwrap();
        let e = d.output_schema(&schema(&["k", "a"])).unwrap_err();
        assert!(e.to_string().contains("every column"), "{e}");
    }
}
