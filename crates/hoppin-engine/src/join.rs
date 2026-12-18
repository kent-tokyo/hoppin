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
    /// Most bytes of one right key group held in memory (the rest is
    /// written to temporary files).
    budget: usize,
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
            budget: half,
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

/// Rows in key order, taken one at a time while their key stays the same.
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

    /// The next group of rows with equal keys, whole (`diff`: keys are
    /// meant to be unique there).
    fn group(&mut self) -> Result<Vec<Row>, DataError> {
        let Some(first) = self.next.clone() else {
            return Ok(Vec::new());
        };
        let mut g = Vec::new();
        while let Some(r) = self.take_if(&first)? {
            g.push(r);
        }
        Ok(g)
    }

    /// The first row of the next group.
    fn head(&self) -> Option<&Row> {
        self.next.as_ref()
    }

    /// The next row, if its key is the key of `key` (a row of this side).
    fn take_if(&mut self, key: &Row) -> Result<Option<Row>, DataError> {
        match &self.next {
            Some(r) if cmp_keys(r, &self.keys, key, &self.keys) == Ordering::Equal => {
                let r = self.next.take();
                self.next = self.rows.next().transpose()?;
                Ok(r)
            }
            _ => Ok(None),
        }
    }
}

/// The right rows of one key: written to temporary files beyond the
/// memory budget, in order (`runs`, then `held`).
struct Group {
    runs: Vec<Run>,
    held: Vec<Row>,
}

impl Group {
    fn read(r: &mut Groups, key: &Row, budget: usize) -> Result<Group, DataError> {
        let (mut runs, mut held, mut size) = (Vec::new(), Vec::new(), 0);
        while let Some(row) = r.take_if(key)? {
            size += row_size(&row);
            held.push(row);
            if size > budget {
                runs.push(Run::write(&std::env::temp_dir(), "join", held.drain(..))?);
                size = 0;
            }
        }
        Ok(Group { runs, held })
    }

    /// Chunk `i` of the group: each run (read whole: at most the budget),
    /// then the rows held in memory; `None` past the end.
    fn chunk(&self, i: usize) -> Result<Option<std::borrow::Cow<'_, [Row]>>, DataError> {
        if let Some(run) = self.runs.get(i) {
            let mut rows = Vec::new();
            let mut rd = run.reader()?;
            while let Some(row) = rd.next_row()? {
                rows.push(row);
            }
            return Ok(Some(std::borrow::Cow::Owned(rows)));
        }
        Ok((i == self.runs.len()).then_some(std::borrow::Cow::Borrowed(&self.held[..])))
    }
}

/// Where the join is: between groups, passing on the rows of a key found
/// on one side only, or pairing each left row of a key with every right
/// row of it.
enum State {
    Between,
    LeftOnly(Row),
    RightOnly(Row),
    Pairs {
        key: Row,
        right: Group,
        /// The left row being paired and its position in the right group:
        /// chunk and row.
        left: Option<Row>,
        chunk: usize,
        at: usize,
    },
}

/// Most rows made in one go (the pairs of one left row are made in
/// batches of this many, so a cross join never holds its output).
const BATCH: usize = 1024;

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
        let (how, lw, rw, budget) = (self.how, self.lw, self.rw, self.budget);
        let (li, ri) = (self.li.clone(), self.ri.clone());
        let mut l = Groups::new(self.left.finish()?, li.clone())?;
        let mut r = Groups::new(self.right.finish()?, ri.clone())?;
        let keep_left = matches!(how, JoinType::Left | JoinType::Full);
        let keep_right = matches!(how, JoinType::Right | JoinType::Full);
        let mut state = State::Between;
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
        // The next batch of rows (empty: keep going), `None` at the end.
        let mut step = move || -> Result<Option<Vec<Row>>, DataError> {
            match &mut state {
                State::Between => {
                    let order = match (l.head(), r.head()) {
                        (None, None) => return Ok(None),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(a), Some(b)) => cmp_keys(a, &li, b, &ri),
                    };
                    state = match order {
                        Ordering::Less => State::LeftOnly(l.head().expect("a row").clone()),
                        Ordering::Greater => State::RightOnly(r.head().expect("a row").clone()),
                        Ordering::Equal => {
                            let key = l.head().expect("a row").clone();
                            let right_key = r.head().expect("a row").clone();
                            let right = Group::read(&mut r, &right_key, budget)?;
                            State::Pairs {
                                key,
                                right,
                                left: None,
                                chunk: 0,
                                at: 0,
                            }
                        }
                    };
                    Ok(Some(Vec::new()))
                }
                State::LeftOnly(key) => {
                    let mut rows = Vec::new();
                    while rows.len() < BATCH {
                        match l.take_if(key)? {
                            Some(a) if keep_left => rows.push(pad_right(a)),
                            Some(_) => {}
                            None => {
                                state = State::Between;
                                break;
                            }
                        }
                    }
                    Ok(Some(rows))
                }
                State::RightOnly(key) => {
                    let mut rows = Vec::new();
                    while rows.len() < BATCH {
                        match r.take_if(key)? {
                            Some(b) if keep_right => rows.push(pad_left(b)),
                            Some(_) => {}
                            None => {
                                state = State::Between;
                                break;
                            }
                        }
                    }
                    Ok(Some(rows))
                }
                State::Pairs {
                    key,
                    right,
                    left,
                    chunk,
                    at,
                } => {
                    if left.is_none() {
                        match l.take_if(key)? {
                            Some(a) => {
                                *left = Some(a);
                                (*chunk, *at) = (0, 0);
                            }
                            None => {
                                state = State::Between;
                                return Ok(Some(Vec::new()));
                            }
                        }
                    }
                    let x = left.as_ref().expect("a left row");
                    let mut rows = Vec::new();
                    while rows.len() < BATCH {
                        let Some(c) = right.chunk(*chunk)? else {
                            *left = None;
                            break;
                        };
                        let take = (c.len() - *at).min(BATCH - rows.len());
                        for y in &c[*at..*at + take] {
                            let mut values = Vec::with_capacity(lw + rw);
                            values.extend(x.values.iter().cloned());
                            values.extend(y.values.iter().cloned());
                            rows.push(Row { row: x.row, values });
                        }
                        *at += take;
                        if *at == c.len() {
                            (*chunk, *at) = (*chunk + 1, 0);
                        }
                    }
                    Ok(Some(rows))
                }
            }
        };
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if let Some(row) = out.next() {
                    return Some(Ok(row));
                }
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
    changes: Option<String>,
    keep: Vec<(String, String)>,
    /// Positions of the kept columns: (from the reference, column).
    keep_at: Vec<(bool, usize)>,
    value_names: Vec<String>,
    compare_schema: Option<Schema>,
    ki: Vec<usize>,
    vi: Vec<usize>,
    /// Reference column positions in the compare rows (`None`: not
    /// there, only when aligning).
    map: Vec<Option<usize>>,
    /// Line up inputs with different columns (see [`Diff::aligned`]).
    align: bool,
    /// Compare columns the reference lacks (when aligning).
    extra: Vec<usize>,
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
            changes: None,
            keep: Vec::new(),
            keep_at: Vec::new(),
            value_names: Vec::new(),
            compare_schema: None,
            ki: Vec::new(),
            vi: Vec::new(),
            map: Vec::new(),
            align: false,
            extra: Vec::new(),
        }
    }
}

impl Diff {
    /// Adds a column with the changed values as JSON, like Hop's
    /// difference field.
    pub fn with_changes(mut self, column: Option<String>) -> Diff {
        self.changes = column;
        self
    }

    /// Lets the inputs have different columns, as Hop's "align input
    /// layouts": the output has the reference's columns and then the
    /// compared rows' other columns; a column a row's side lacks is NULL.
    pub fn aligned(mut self, align: bool) -> Diff {
        self.align = align;
        self
    }

    /// Copies columns from the reference or the compared rows: (new name,
    /// `reference.col` or `compare.col`).
    pub fn with_keep(mut self, keep: Vec<(String, String)>) -> Diff {
        self.keep = keep;
        self
    }
}

/// A value as JSON for the changes column.
fn json_value(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(_) | Value::Float(_) | Value::Decimal(_) => {
            serde_json::from_str(&v.to_string()).unwrap_or_else(|_| v.to_string().into())
        }
        _ => serde_json::Value::String(v.to_string()),
    }
}

impl Transform for Diff {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let compare = self
            .compare_schema
            .clone()
            .ok_or_else(|| DataError::new(Location::default(), "a diff needs a second input"))?;
        let align = self.align;
        self.map = input
            .fields
            .iter()
            .map(|f| match compare.index_of(&f.name) {
                Some(j) => Ok(Some(j)),
                None if align => Ok(None),
                None => {
                    let msg = crate::suggest::unknown_column(&f.name, &compare);
                    Err(DataError::new(
                        Location::default(),
                        format!(
                            "the compared rows need every column of the reference rows: {msg} (or set `align = true`)"
                        ),
                    ))
                }
            })
            .collect::<Result<_, _>>()?;
        self.extra = if align {
            (0..compare.len())
                .filter(|&j| input.index_of(&compare.fields[j].name).is_none())
                .collect()
        } else {
            Vec::new()
        };
        self.ki = index(&self.keys, input, "reference")?;
        let ck = self
            .ki
            .iter()
            .map(|&i| {
                self.map[i].ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        format!(
                            "the compared rows have no key column `{}`",
                            input.fields[i].name
                        ),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        same_types(input, &self.ki, &compare, &ck, ("reference", "compare"))?;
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
        self.value_names = self
            .vi
            .iter()
            .map(|&i| input.fields[i].name.clone())
            .collect();
        self.reference.output_schema(input)?;
        self.compare.output_schema(&compare)?;
        let mut fields = input.fields.clone();
        fields.extend(self.extra.iter().map(|&j| compare.fields[j].clone()));
        if let Some(c) = &self.changes {
            fields.push(Field::new(c.clone(), DataType::String));
        }
        fields.push(Field::new(self.flag.clone(), DataType::String));
        self.keep_at.clear();
        for (to, from) in &self.keep {
            let (side, col) = from.split_once('.').unwrap_or(("reference", from));
            let (reference, schema) = match side {
                "compare" => (false, &compare),
                _ => (true, input),
            };
            let i = schema.index_of(col).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    format!("keep.{to}: {}", crate::suggest::unknown_column(col, schema)),
                )
            })?;
            let mut f = schema.fields[i].clone();
            f.name = to.clone();
            fields.push(f);
            self.keep_at.push((reference, i));
        }
        let out = Schema::new(fields);
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = out.fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the diff would write the column `{}` twice; rename it in `keep`, `changes` or `flag`",
                    dup.name
                ),
            ));
        }
        Ok(out)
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
        let ci: Vec<usize> = ki.iter().filter_map(|&i| self.map[i]).collect();
        let (vi, map) = (self.vi.clone(), self.map.clone());
        let (extra, extra2) = (self.extra.clone(), self.extra.len());
        let old_values = move |r: &Row| -> Vec<Value> {
            let mut v = r.values.clone();
            v.extend(std::iter::repeat_n(Value::Null, extra2));
            v
        };
        let names = self.value_names.clone();
        let changes = self.changes.is_some();
        let keep_at = self.keep_at.clone();
        let mut a = Groups::new(self.reference.finish()?, ki.clone())?;
        let mut b = Groups::new(self.compare.finish()?, ci.clone())?;
        let mut ag = a.group()?;
        let mut bg = b.group()?;
        // Adds the changes, the flag and the kept columns.
        let flagged = move |mut values: Vec<Value>,
                            row: u64,
                            flag: &str,
                            old: Option<&Row>,
                            new: Option<&Row>| {
            if changes {
                let mut list = Vec::new();
                if let (Some(o), "changed") = (old, flag) {
                    for (k, &i) in vi.iter().enumerate() {
                        let (x, y) = (&o.values[i], &values[i]);
                        if cmp_values(x, y) != Ordering::Equal {
                            let mut m = serde_json::Map::new();
                            m.insert("from".into(), json_value(x));
                            m.insert("to".into(), json_value(y));
                            let mut c = serde_json::Map::new();
                            c.insert(names[k].clone(), serde_json::Value::Object(m));
                            list.push(serde_json::Value::Object(c));
                        }
                    }
                }
                values.push(Value::Text(
                    serde_json::json!({ "changes": list }).to_string(),
                ));
            }
            values.push(Value::Text(flag.to_string()));
            for &(reference, i) in &keep_at {
                let side = if reference { old } else { new };
                values.push(side.map_or(Value::Null, |r| r.values[i].clone()));
            }
            Row { row, values }
        };
        let vi = self.vi.clone();
        let from_compare = move |r: &Row| -> Vec<Value> {
            map.iter()
                .map(|j| j.map_or(Value::Null, |j| r.values[j].clone()))
                .chain(extra.iter().map(|&j| r.values[j].clone()))
                .collect()
        };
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
                            .map(|r| flagged(old_values(&r), r.row, "deleted", Some(&r), None))
                            .collect(),
                        Ordering::Greater => std::mem::replace(&mut bg, b.group()?)
                            .into_iter()
                            .map(|r| flagged(from_compare(&r), r.row, "new", None, Some(&r)))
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
                                        flagged(values, new.row, flag, Some(old), Some(new))
                                    }
                                    (Some(old), None) => flagged(
                                        old_values(old),
                                        old.row,
                                        "deleted",
                                        Some(old),
                                        None,
                                    ),
                                    (None, Some(new)) => {
                                        flagged(from_compare(new), new.row, "new", None, Some(new))
                                    }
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

    /// Hop's merge rows with a difference field and pass-through columns.
    #[test]
    fn diff_changes_and_kept_columns() {
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None)
            .with_changes(Some("changes".into()))
            .with_keep(vec![
                ("old_a".into(), "reference.a".into()),
                ("new_a".into(), "compare.a".into()),
            ]);
        d.second_input(&schema(&["k", "a"])).unwrap();
        let s = d.output_schema(&schema(&["k", "a"])).unwrap();
        let names: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["k", "a", "changes", "flag", "old_a", "new_a"]);
        for (i, v) in [["1", "x"], ["2", "y"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["1", "X"], ["3", "z"]].iter().enumerate() {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        let text = |r: &Row| -> Vec<String> { r.values.iter().map(|v| v.to_string()).collect() };
        assert_eq!(
            text(&out[0])[2..],
            [
                r#"{"changes":[{"a":{"from":"x","to":"X"}}]}"#,
                "changed",
                "x",
                "X"
            ]
        );
        assert_eq!(text(&out[1])[2..4], [r#"{"changes":[]}"#, "deleted"]);
        assert!(out[1].values[5].is_null(), "no compared row");
        assert!(out[2].values[4].is_null(), "no reference row");
        // A kept column that already exists is refused.
        let mut d = Diff::new(vec!["k".into()], Vec::new(), "flag".into(), None)
            .with_keep(vec![("a".into(), "reference.a".into())]);
        d.second_input(&schema(&["k", "a"])).unwrap();
        let e = d.output_schema(&schema(&["k", "a"])).unwrap_err();
        assert!(e.to_string().contains("twice"), "{e}");
    }

    /// Hop's merge rows with "align input layouts": columns either side
    /// lacks are NULL.
    #[test]
    fn diff_aligns_different_columns() {
        let mut d =
            Diff::new(vec!["k".into()], vec!["s".into()], "flag".into(), None).aligned(true);
        d.second_input(&schema(&["k", "s", "r"])).unwrap();
        let s = d.output_schema(&schema(&["k", "n", "s"])).unwrap();
        let names: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["k", "n", "s", "r", "flag"]);
        for (i, v) in [["1", "a", "x"], ["2", "b", "y"]].iter().enumerate() {
            d.apply(row(i as u64 + 1, v)).unwrap();
        }
        for (i, v) in [["1", "x", "US"], ["3", "z", "EU"]].iter().enumerate() {
            d.apply_second(row(i as u64 + 1, v)).unwrap();
        }
        let out: Vec<Row> = d.finish().unwrap().map(|r| r.unwrap()).collect();
        let text = |r: &Row| -> Vec<String> {
            r.values
                .iter()
                .map(|v| {
                    if v.is_null() {
                        "-".into()
                    } else {
                        v.to_string()
                    }
                })
                .collect()
        };
        assert_eq!(text(&out[0]), ["1", "-", "x", "US", "identical"]);
        assert_eq!(text(&out[1]), ["2", "b", "y", "-", "deleted"]);
        assert_eq!(text(&out[2]), ["3", "-", "z", "EU", "new"]);
    }

    /// A cross join (every row is one key group) of 300 x 200 rows with a
    /// 4 KB budget: the right rows go to temporary files, the pairs come
    /// out one batch at a time, in order.
    #[test]
    fn cross_join_streams_large_groups() {
        let mut j = Join::new(JoinType::Cross, Vec::new(), Vec::new(), Some(8 * 1024));
        j.second_input(&schema(&["b"])).unwrap();
        j.output_schema(&schema(&["a"])).unwrap();
        for i in 0..300 {
            j.apply(row(i, &[&format!("a{i}")])).unwrap();
        }
        for i in 0..200 {
            j.apply_second(row(i, &[&format!("b{i}")])).unwrap();
        }
        assert!(j.budget < 200 * 40, "the right side must not fit in memory");
        let mut n = 0usize;
        for r in j.finish().unwrap() {
            let r = r.unwrap();
            let (a, b) = (n / 200, n % 200);
            assert_eq!(r.values[0].to_string(), format!("a{a}"));
            assert_eq!(r.values[1].to_string(), format!("b{b}"));
            n += 1;
        }
        assert_eq!(n, 300 * 200);
    }

    /// An inner join whose key repeats on both sides: the right group is
    /// spilled, the left rows stream.
    #[test]
    fn join_with_a_large_key_group() {
        let mut j = Join::new(
            JoinType::Inner,
            vec!["k".into()],
            vec!["k".into()],
            Some(8 * 1024),
        );
        j.second_input(&schema(&["k", "b"])).unwrap();
        j.output_schema(&schema(&["k", "a"])).unwrap();
        for i in 0..100 {
            j.apply(row(i, &["x", &format!("a{i}")])).unwrap();
        }
        j.apply(row(100, &["y", "alone"])).unwrap();
        for i in 0..500 {
            j.apply_second(row(i, &["x", &format!("b{i}")])).unwrap();
        }
        let rows: Vec<Row> = j.finish().unwrap().map(Result::unwrap).collect();
        assert_eq!(rows.len(), 100 * 500);
        assert_eq!(texts(vec![rows[501].clone()]), ["x,a1,x,b1"]);
    }
}
