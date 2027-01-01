//! Joining two sorted inputs on their keys.

use super::*;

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
    pub(super) how: JoinType,
    pub(super) left_keys: Vec<String>,
    pub(super) right_keys: Vec<String>,
    pub(super) li: Vec<usize>,
    pub(super) ri: Vec<usize>,
    pub(super) right_schema: Option<Schema>,
    pub(super) left: Sort,
    pub(super) right: Sort,
    pub(super) lw: usize,
    pub(super) rw: usize,
    /// Most bytes of one right key group held in memory (the rest is
    /// written to temporary files).
    pub(super) budget: usize,
}

impl Join {
    pub fn new(
        how: JoinType,
        left_keys: Vec<String>,
        right_keys: Vec<String>,
        memory: Option<usize>,
    ) -> Join {
        // Each side gets half of the budget.
        let half = memory.unwrap_or_else(step_memory) / 2;
        let sort = |k: &[String]| {
            Sort::new(k.iter().map(|c| SortKey::plain(c)).collect(), Some(half)).packed()
        };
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
pub(super) fn free_name(name: &str, taken: &[Field]) -> String {
    let used = |n: &str| taken.iter().any(|f| f.name.eq_ignore_ascii_case(n));
    if !used(name) {
        return name.to_string();
    }
    (1..)
        .map(|i| format!("{name}_{i}"))
        .find(|n| !used(n))
        .expect("some name is free")
}

pub(super) fn cmp_keys(a: &Row, ai: &[usize], b: &Row, bi: &[usize]) -> Ordering {
    for (&i, &j) in ai.iter().zip(bi) {
        match cmp_values(&a.values[i], &b.values[j]) {
            Ordering::Equal => {}
            o => return o,
        }
    }
    Ordering::Equal
}

/// A row like `row` with only its key columns, to compare other rows with:
/// the rest of a row need not be copied for that.
fn key_of(row: &Row, keys: &[usize]) -> Row {
    let mut values = vec![Value::Null; row.values.len()];
    for &i in keys {
        values[i] = row.values[i].clone();
    }
    Row {
        row: row.row,
        values,
    }
}

/// Rows in key order, taken one at a time while their key stays the same.
pub(super) struct Groups<'a> {
    pub(super) rows: Rows<'a>,
    pub(super) keys: Vec<usize>,
    pub(super) next: Option<Row>,
}

impl<'a> Groups<'a> {
    pub(super) fn new(mut rows: Rows<'a>, keys: Vec<usize>) -> Result<Groups<'a>, DataError> {
        let next = rows.next().transpose()?;
        Ok(Groups { rows, keys, next })
    }

    /// The next group of rows with equal keys, whole (`diff`: keys are
    /// meant to be unique there).
    pub(super) fn group(&mut self) -> Result<Vec<Row>, DataError> {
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
    pub(super) fn head(&self) -> Option<&Row> {
        self.next.as_ref()
    }

    /// The next row, if its key is the key of `key` (a row of this side).
    pub(super) fn take_if(&mut self, key: &Row) -> Result<Option<Row>, DataError> {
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
pub(super) struct Group {
    pub(super) runs: Vec<Run>,
    pub(super) held: Vec<Row>,
}

impl Group {
    pub(super) fn read(r: &mut Groups, key: &Row, budget: usize) -> Result<Group, DataError> {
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
    pub(super) fn chunk(&self, i: usize) -> Result<Option<std::borrow::Cow<'_, [Row]>>, DataError> {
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
pub(super) enum State {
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
pub(super) const BATCH: usize = 1024;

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
                        Ordering::Less => State::LeftOnly(key_of(l.head().expect("a row"), &li)),
                        Ordering::Greater => {
                            State::RightOnly(key_of(r.head().expect("a row"), &ri))
                        }
                        Ordering::Equal => {
                            let key = key_of(l.head().expect("a row"), &li);
                            let right_key = key_of(r.head().expect("a row"), &ri);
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
                    let x = left.as_mut().expect("a left row");
                    // The last left row of its key can be moved into its
                    // last pair instead of copied.
                    let last_left = l
                        .head()
                        .is_none_or(|h| cmp_keys(h, &li, key, &li) != Ordering::Equal);
                    let mut rows = Vec::new();
                    while rows.len() < BATCH {
                        let Some(c) = right.chunk(*chunk)? else {
                            *left = None;
                            break;
                        };
                        let take = (c.len() - *at).min(BATCH - rows.len());
                        let last_chunk = *chunk == right.runs.len();
                        for (n, y) in c[*at..*at + take].iter().enumerate() {
                            let mut values;
                            if last_left && last_chunk && *at + n + 1 == c.len() {
                                values = std::mem::take(&mut x.values);
                                values.reserve_exact(rw);
                            } else {
                                values = Vec::with_capacity(lw + rw);
                                values.extend(x.values.iter().cloned());
                            }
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
