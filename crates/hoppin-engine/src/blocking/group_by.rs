//! Grouping rows and aggregating each group.

use foldhash::fast::RandomState;

use super::*;

/// Groups rows by columns and computes aggregates per group. One row per
/// group, ordered by the group columns; without group columns, one row for
/// all rows.
pub struct GroupBy {
    pub(super) group: Vec<String>,
    pub(super) aggs: Vec<(String, Aggregate)>,
    pub(super) ignore_field: Option<String>,
    pub(super) ignore_index: Option<usize>,
    pub(super) keys: Vec<usize>,
    pub(super) cols: Vec<Option<usize>>,
    pub(super) out_types: Vec<DataType>,
    pub(super) groups: HashMap<String, usize, RandomState>,
    pub(super) states: Vec<(Vec<Value>, Vec<State>)>,
    /// Buffers reused from row to row.
    pub(super) key_buf: String,
    pub(super) nums: Vec<Option<Num>>,
    pub(super) size: usize,
    pub(super) budget: usize,
    pub(super) dir: PathBuf,
    pub(super) runs: Vec<Run>,
    pub(super) seq: i64,
}

impl GroupBy {
    pub fn new(
        group: Vec<String>,
        aggs: Vec<(String, Aggregate)>,
        memory: Option<usize>,
    ) -> GroupBy {
        GroupBy {
            group,
            aggs,
            ignore_field: None,
            ignore_index: None,
            keys: Vec::new(),
            cols: Vec::new(),
            out_types: Vec::new(),
            groups: HashMap::default(),
            states: Vec::new(),
            key_buf: String::new(),
            nums: Vec::new(),
            size: 0,
            budget: memory.unwrap_or_else(step_memory),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
            seq: 0,
        }
    }

    pub fn with_ignore_field(mut self, field: Option<String>) -> Self {
        self.ignore_field = field;
        self
    }

    pub(super) fn key_order(&self) -> Vec<Key> {
        (0..self.keys.len())
            .map(|index| Key {
                index,
                desc: false,
                ignore_case: false,
            })
            .collect()
    }

    /// The groups so far as rows (key values, then encoded states), in key
    /// order.
    pub(super) fn take_sorted(&mut self) -> Vec<Row> {
        let order = self.key_order();
        let mut rows: Vec<Row> = std::mem::take(&mut self.states)
            .into_iter()
            .map(|(key, states)| {
                let mut values = key;
                for s in &states {
                    s.encode(&mut values);
                }
                Row { row: 0, values }
            })
            .collect();
        rows.sort_by(|a, b| cmp_rows(&order, &a.values, &b.values));
        self.groups.clear();
        self.size = 0;
        rows
    }

    pub(super) fn spill(&mut self) -> Result<(), DataError> {
        let rows = self.take_sorted();
        self.runs.push(Run::write(&self.dir, "group", rows)?);
        let order = self.key_order();
        compact(&self.dir, "group", &mut self.runs, &order)?;
        Ok(())
    }

    pub(super) fn split(&self, row: Row) -> (Vec<Value>, Vec<State>) {
        let k = self.keys.len();
        let mut it = row.values.into_iter();
        let key: Vec<Value> = it.by_ref().take(k).collect();
        let states = self
            .aggs
            .iter()
            .map(|(_, a)| State::decode(a.func, &mut it))
            .collect();
        (key, states)
    }

    pub(super) fn output(&self, key: Vec<Value>, states: Vec<State>) -> Result<Row, DataError> {
        let mut values = key;
        for ((s, (_, a)), ty) in states.into_iter().zip(&self.aggs).zip(&self.out_types) {
            let v = s
                .result(a.func, a.separator.as_deref().unwrap_or(", "))
                .map_err(|e| DataError::new(Location::default(), e))?;
            values.push(crate::expr::conform_into(v, *ty));
        }
        Ok(Row { row: 0, values })
    }
}

impl Transform for GroupBy {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.ignore_index = match &self.ignore_field {
            Some(name) => {
                let i = input.index_of(name).ok_or_else(|| missing(name, input))?;
                if input.fields[i].ty != DataType::Boolean {
                    return Err(DataError::new(
                        Location::default(),
                        format!("ignored aggregation field `{name}` must be boolean"),
                    ));
                }
                for (name, a) in &self.aggs {
                    if !matches!(
                        a.func,
                        AggFn::Sum
                            | AggFn::Avg
                            | AggFn::AvgHop
                            | AggFn::Min
                            | AggFn::Max
                            | AggFn::Count
                            | AggFn::CountRows
                            | AggFn::First
                            | AggFn::Last
                            | AggFn::FirstValue
                            | AggFn::LastValue
                            | AggFn::StdDev
                            | AggFn::StdDevSample
                            | AggFn::StdDevSampleHop
                    ) {
                        return Err(DataError::new(
                            Location::default(),
                            format!("aggregate `{name}` is not supported with ignored rows"),
                        ));
                    }
                }
                Some(i)
            }
            None => None,
        };
        let mut fields = Vec::new();
        self.keys.clear();
        for g in &self.group {
            let i = input.index_of(g).ok_or_else(|| missing(g, input))?;
            self.keys.push(i);
            fields.push(input.fields[i].clone());
        }
        self.cols.clear();
        self.out_types.clear();
        for (name, a) in &self.aggs {
            let col = match &a.column {
                Some(c) => Some(input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        format!("`{name}`: {}", crate::suggest::unknown_column(c, input)),
                    )
                })?),
                None => None,
            };
            let ty = col.map(|i| input.fields[i].ty).unwrap_or(DataType::Integer);
            let out = match a.func {
                AggFn::Sum => numeric(ty),
                AggFn::Avg | AggFn::AvgHop | AggFn::Median if ty == DataType::Float => {
                    DataType::Float
                }
                AggFn::Median if ty == DataType::Integer => DataType::Decimal {
                    precision: 38,
                    scale: 1,
                },
                AggFn::Median => match ty {
                    DataType::Decimal { scale, .. } => DataType::Decimal {
                        precision: 38,
                        scale: (scale + 1).min(28),
                    },
                    other => other,
                },
                AggFn::Avg | AggFn::AvgHop => DataType::Decimal {
                    precision: 38,
                    scale: DIV_SCALE as u8,
                },
                AggFn::Count | AggFn::CountRows | AggFn::CountDistinct => DataType::Integer,
                AggFn::Min
                | AggFn::Max
                | AggFn::First
                | AggFn::Last
                | AggFn::FirstValue
                | AggFn::LastValue
                | AggFn::NearestRank(_) => ty,
                AggFn::Percentile(_)
                | AggFn::StdDev
                | AggFn::StdDevSample
                | AggFn::StdDevSampleHop => DataType::Float,
                AggFn::Concat | AggFn::ConcatDistinct => DataType::String,
            };
            if fields.iter().any(|f: &Field| f.name == *name) {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "column `{name}` is both a group column and an aggregate; give the aggregate another name"
                    ),
                ));
            }
            fields.push(Field {
                name: name.clone(),
                ty: out,
                nullable: true,
            });
            self.cols.push(col);
            self.out_types.push(out);
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let ignored = self
            .ignore_index
            .is_some_and(|i| matches!(row.values[i], Value::Bool(true)));
        // Excluded rows still create their group, but never validate or add
        // aggregate values. This preserves groups whose every row is ignored.
        if ignored {
            let key_vals: Vec<&Value> = self.keys.iter().map(|&i| &row.values[i]).collect();
            let key = key_text(&key_vals);
            if !self.groups.contains_key(&key) {
                let values: Vec<Value> = key_vals.into_iter().cloned().collect();
                self.size += 64 + key.len() + values.iter().map(value_size).sum::<usize>();
                self.states.push((
                    values,
                    self.aggs.iter().map(|(_, a)| State::new(a.func)).collect(),
                ));
                self.groups.insert(key, self.states.len() - 1);
            }
            if self.size > self.budget {
                self.spill()?;
            }
            return Ok(Outcome::Hold);
        }
        // Numbers first, so a bad value rejects the row before any group
        // changes.
        let mut nums = std::mem::take(&mut self.nums);
        nums.clear();
        for ((name, a), col) in self.aggs.iter().zip(&self.cols) {
            let n = match (a.func, col) {
                (
                    AggFn::Sum
                    | AggFn::Avg
                    | AggFn::AvgHop
                    | AggFn::Median
                    | AggFn::Percentile(_)
                    | AggFn::NearestRank(_)
                    | AggFn::StdDev
                    | AggFn::StdDevSample
                    | AggFn::StdDevSampleHop,
                    Some(i),
                ) => {
                    // The column name is only needed for the reason: not
                    // copied for every row.
                    // `sum` and `avg` also take numbers of up to 38 digits.
                    let read = if matches!(a.func, AggFn::Sum | AggFn::Avg | AggFn::AvgHop) {
                        operand
                    } else {
                        num
                    };
                    let number = read(&Expr::Lit(Value::Null), &row.values[*i]).or_else(|_| {
                        let e =
                            Expr::Idx(*i, a.column.clone().unwrap_or_default(), DataType::String);
                        read(&e, &row.values[*i])
                    });
                    match number {
                        Ok(n) => n,
                        Err(reason) => {
                            return Ok(Outcome::Reject {
                                column: a.column.clone(),
                                reason: format!("{name}: {reason}"),
                                row,
                            });
                        }
                    }
                }
                _ => None,
            };
            nums.push(n);
        }
        self.key_buf.clear();
        key_text_into(&mut self.key_buf, self.keys.iter().map(|&i| &row.values[i]));
        let at = match self.groups.get(self.key_buf.as_str()) {
            Some(&at) => at,
            None => {
                let k = self.key_buf.clone();
                let key: Vec<Value> = self.keys.iter().map(|&i| row.values[i].clone()).collect();
                self.size += 64 + k.len() + key.iter().map(value_size).sum::<usize>();
                self.states.push((
                    key,
                    self.aggs.iter().map(|(_, a)| State::new(a.func)).collect(),
                ));
                self.groups.insert(k, self.states.len() - 1);
                self.states.len() - 1
            }
        };
        self.seq += 1;
        let seq = self.seq;
        let states = &mut self.states[at].1;
        for (((s, (_, a)), col), n) in states
            .iter_mut()
            .zip(&self.aggs)
            .zip(&self.cols)
            .zip(nums.iter().copied())
        {
            let v = col.map(|i| &row.values[i]).unwrap_or(&Value::Null);
            // A list's size is the sum over its items: not worked out
            // again for every row.
            let list = s.is_list();
            let before = if list { 0 } else { s.size() };
            let grown = s
                .update(a.func, v, n, seq)
                .map_err(|reason| DataError::new(Location::default(), reason))?;
            self.size += if list {
                grown
            } else {
                s.size().saturating_sub(before)
            };
        }
        self.nums = nums;
        if self.size > self.budget {
            self.spill()?;
        }
        Ok(Outcome::Hold)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.states.is_empty() && self.runs.is_empty() && self.keys.is_empty() {
            // No group columns: one row, also for no input.
            let states = self.aggs.iter().map(|(_, a)| State::new(a.func)).collect();
            let row = self.output(Vec::new(), states);
            return Ok(Box::new(std::iter::once(row)));
        }
        if self.runs.is_empty() {
            let rows = self.take_sorted();
            let out: Vec<Result<Row, DataError>> = rows
                .into_iter()
                .map(|r| {
                    let (k, s) = self.split(r);
                    self.output(k, s)
                })
                .collect();
            return Ok(Box::new(out.into_iter()));
        }
        if !self.states.is_empty() {
            self.spill()?;
        }
        let this: &GroupBy = self;
        let order = this.key_order();
        let mut merge = Merge::new(&this.runs, order.clone())?;
        let mut pending: Option<(Vec<Value>, Vec<State>)> = None;
        let mut done = false;
        // Groups come out of the merge in key order; equal keys from
        // different runs are combined.
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if done {
                    return None;
                }
                let r = match merge.next_row() {
                    Err(e) => {
                        done = true;
                        return Some(Err(e));
                    }
                    Ok(None) => {
                        done = true;
                        return pending.take().map(|(k, s)| this.output(k, s));
                    }
                    Ok(Some(r)) => r,
                };
                let (k, s) = this.split(r);
                match &mut pending {
                    Some((pk, ps)) if cmp_rows(&order, pk, &k) == Ordering::Equal => {
                        for (a, b) in ps.iter_mut().zip(s) {
                            if let Err(e) = a.merge(b) {
                                done = true;
                                return Some(Err(DataError::new(Location::default(), e)));
                            }
                        }
                    }
                    _ => {
                        if let Some((pk, ps)) = pending.replace((k, s)) {
                            return Some(this.output(pk, ps));
                        }
                    }
                }
            }
        })))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/spill_equivalence_tests.rs"]
mod spill_equivalence_tests;
