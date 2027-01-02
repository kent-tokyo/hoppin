//! Window functions run without SQLite.
//!
//! The rows are sorted by `PARTITION BY` and `ORDER BY` of the window (equal
//! rows stay in the order they came, as in SQLite's sorter), then the values
//! are calculated going through them once. The result is built in full before
//! the first row is given, so that anything unusual (a sum too large, or
//! rows of one window that do not fit in memory) still leaves the query to
//! SQLite.

use std::collections::VecDeque;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    RowNumber,
    Rank,
    DenseRank,
    Lag,
    Lead,
    CountRows,
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Debug, Clone)]
enum Column {
    /// A column of the row, or a fixed value.
    Value(Node),
    /// `lag(x, n, default)` and the like.
    Func(Func, Option<Node>, usize, Option<Node>),
}

/// `SELECT ... FROM (SELECT ... OVER (...) ...) WHERE ...`.
struct Outer {
    filter: Option<Node>,
    /// Columns of the query inside, by position.
    items: Vec<usize>,
}

pub(super) struct Window {
    /// `PARTITION BY`, then `ORDER BY`: columns of the loaded row.
    keys: Vec<Key>,
    /// How many of `keys` are `PARTITION BY`.
    partition: usize,
    columns: Vec<Column>,
    /// Types of the columns of the query with the window.
    types: Vec<DataType>,
    outer: Option<Outer>,
}

/// Whether the query at `body` has a window function, itself or in `FROM`.
pub(super) fn reads_window(s: &ast::Select) -> bool {
    let over = s.projection.iter().any(|p| match p {
        SelectItem::ExprWithAlias { expr, .. } | SelectItem::UnnamedExpr(expr) => {
            matches!(expr, Expr::Function(f) if f.over.is_some())
        }
        _ => false,
    });
    over || matches!(
        s.from.first().map(|f| &f.relation),
        Some(TableFactor::Derived { .. })
    )
}

/// The aliases and expressions of the projection.
fn projection(s: &ast::Select) -> Option<Vec<(Option<&str>, &Expr)>> {
    s.projection
        .iter()
        .map(|p| match p {
            SelectItem::ExprWithAlias { expr, alias } => Some((Some(alias.value.as_str()), expr)),
            SelectItem::UnnamedExpr(expr) => Some((None, expr)),
            _ => None,
        })
        .collect()
}

/// A `SELECT` with nothing but the parts read here.
fn simple(s: &ast::Select) -> bool {
    s.having.is_none()
        && s.named_window.is_empty()
        && matches!(s.distinct, None | Some(ast::Distinct::All))
        && matches!(&s.group_by, GroupByExpr::Expressions(e, m) if e.is_empty() && m.is_empty())
        && s.from.len() == 1
        && s.from[0].joins.is_empty()
}

impl Read<'_> {
    /// A column or a fixed value, and its kind.
    fn plain(&self, e: &Expr) -> Option<(Node, Option<Kind>)> {
        let (node, kind) = self.node(e)?;
        matches!(node, Node::Col(_) | Node::Lit(_)).then_some((node, kind))
    }

    /// One function with `OVER (...)`, and the window it is over.
    fn over(&self, f: &ast::Function) -> Option<(Column, Vec<Key>, usize)> {
        let ast::WindowType::WindowSpec(w) = f.over.as_ref()? else {
            return None;
        };
        if w.window_name.is_some() || w.window_frame.is_some() || f.filter.is_some() {
            return None;
        }
        let FunctionArguments::List(l) = &f.args else {
            return None;
        };
        if l.duplicate_treatment.is_some() || !l.clauses.is_empty() {
            return None;
        }
        let column = |e: &Expr| match self.plain(e)? {
            (Node::Col(i), _) => Some(i),
            _ => None,
        };
        let mut keys = Vec::new();
        for e in &w.partition_by {
            keys.push(Key {
                index: column(e)?,
                desc: false,
                ignore_case: false,
            });
        }
        let partition = keys.len();
        for o in &w.order_by {
            let desc = match o.options.sort {
                None | Some(OrderBySort::Asc) => false,
                Some(OrderBySort::Desc) => true,
                Some(_) => return None,
            };
            if o.with_fill.is_some() || o.options.nulls_first.is_some_and(|first| first == desc) {
                return None;
            }
            keys.push(Key {
                index: column(&o.expr)?,
                desc,
                ignore_case: false,
            });
        }
        let args: Vec<&Expr> = l
            .args
            .iter()
            .filter_map(|a| match a {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
                _ => None,
            })
            .collect();
        let star = matches!(
            l.args[..],
            [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)]
        );
        if args.len() != l.args.len() && !star {
            return None;
        }
        let func = match f.name.to_string().to_lowercase().as_str() {
            "row_number" => Func::RowNumber,
            "rank" => Func::Rank,
            "dense_rank" => Func::DenseRank,
            "lag" => Func::Lag,
            "lead" => Func::Lead,
            "count" if star => Func::CountRows,
            "count" => Func::Count,
            "hop_sum" => Func::Sum,
            "hop_avg" => Func::Avg,
            "min" => Func::Min,
            "max" => Func::Max,
            _ => return None,
        };
        let column = match func {
            Func::RowNumber | Func::Rank | Func::DenseRank | Func::CountRows => {
                if !args.is_empty() {
                    return None;
                }
                Column::Func(func, None, 0, None)
            }
            Func::Lag | Func::Lead => {
                let (x, kind) = self.plain(args.first()?)?;
                let n = match args.get(1) {
                    Some(n) => usize::try_from(number(n)?).ok()?,
                    None => 1,
                };
                let default = match args.get(2) {
                    Some(d) => {
                        let (d, k) = self.plain(d)?;
                        if k.is_some() && kind.is_some() && k != kind {
                            return None;
                        }
                        Some(d)
                    }
                    None => None,
                };
                Column::Func(func, Some(x), n, default)
            }
            _ => {
                let [x] = args[..] else {
                    return None;
                };
                Column::Func(func, Some(self.plain(x)?.0), 0, None)
            }
        };
        Some((column, keys, partition))
    }
}

/// The parts of the query with the window: its columns, the window, and the
/// filter.
struct Inner {
    window: Window,
    columns: Vec<(String, String, DataType)>,
    filter: Option<Node>,
}

#[allow(clippy::too_many_arguments)]
fn inner(
    s: &ast::Select,
    calcs: &[Calc],
    conversions: &[Conversion],
    used: &[Vec<(String, DataType)>],
    types: Vec<DataType>,
) -> Option<Inner> {
    if !simple(s) || used.len() != 1 {
        return None;
    }
    let (columns, None) = source(&s.from[0], used)? else {
        return None;
    };
    let read = Read {
        calcs,
        conversions,
        columns: &columns,
    };
    let filter = match &s.selection {
        Some(e) => {
            let (node, kind) = read.node(e)?;
            Some(*truth(node, kind)?)
        }
        None => None,
    };
    if !filter.as_ref().is_none_or(|f| safe(f, true)) {
        return None;
    }
    let items = projection(s)?;
    if items.len() != types.len() {
        return None;
    }
    let mut spec: Option<(Vec<Key>, usize)> = None;
    let mut out = Vec::new();
    for (_, e) in items {
        out.push(match e {
            Expr::Function(f) if f.over.is_some() => {
                let (column, keys, partition) = read.over(f)?;
                let same = |a: &Vec<Key>| {
                    a.len() == keys.len()
                        && a.iter()
                            .zip(&keys)
                            .all(|(a, b)| a.index == b.index && a.desc == b.desc)
                };
                match &spec {
                    Some((k, p)) if !same(k) || *p != partition => return None,
                    Some(_) => {}
                    None => spec = Some((keys, partition)),
                }
                column
            }
            e => Column::Value(read.plain(e)?.0),
        });
    }
    let (keys, partition) = spec?;
    Some(Inner {
        window: Window {
            keys,
            partition,
            columns: out,
            types,
            outer: None,
        },
        columns,
        filter,
    })
}

/// Types of the columns of the query with the window, from its items.
fn types_of(
    s: &ast::Select,
    columns: &[(String, DataType)],
    calcs: &[Calc],
    conversions: &[Conversion],
) -> Option<Vec<DataType>> {
    let names: Vec<(String, String, DataType)> = columns
        .iter()
        .map(|(n, t)| {
            let alias = match s.from.first().map(|f| &f.relation) {
                Some(TableFactor::Table { alias: Some(a), .. }) => a.name.value.clone(),
                _ => String::new(),
            };
            (alias, n.clone(), *t)
        })
        .collect();
    let read = Read {
        calcs,
        conversions,
        columns: &names,
    };
    projection(s)?
        .into_iter()
        .map(|(_, e)| {
            let column = |e: &Expr| match read.plain(e)?.0 {
                Node::Col(i) => Some(names[i].2),
                _ => None,
            };
            let Expr::Function(f) = e else {
                return column(e);
            };
            let FunctionArguments::List(l) = &f.args else {
                return None;
            };
            let first = || match l.args.first()? {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => column(e),
                _ => None,
            };
            Some(match f.name.to_string().to_lowercase().as_str() {
                "row_number" | "rank" | "dense_rank" | "count" => DataType::Integer,
                "lag" | "lead" | "min" | "max" => first()?,
                "hop_sum" => match first()? {
                    DataType::Decimal { scale, .. } => DataType::Decimal {
                        precision: 38,
                        scale,
                    },
                    _ => DataType::Integer,
                },
                "hop_avg" => DataType::Decimal {
                    precision: 38,
                    scale: crate::expr::DIV_SCALE as u8,
                },
                _ => return None,
            })
        })
        .collect()
}

/// A plan for a query with window functions, if it is one of the simple
/// shapes: one window over one table, and at most a `WHERE` around it.
#[allow(clippy::too_many_arguments)]
pub(super) fn read(
    s: &ast::Select,
    order: Vec<Key>,
    limit: Option<u64>,
    offset: u64,
    calcs: &[Calc],
    conversions: &[Conversion],
    used: &[Vec<(String, DataType)>],
    names: Vec<(String, DataType)>,
) -> Option<Plan> {
    let out: Vec<DataType> = names.iter().map(|n| n.1).collect();
    let from = s.from.first()?;
    let inner_plan = match &from.relation {
        TableFactor::Derived {
            lateral: false,
            subquery,
            alias: Some(alias),
            ..
        } => {
            let Query {
                with: None,
                body,
                order_by: None,
                limit_clause: None,
                fetch: None,
                ..
            } = &**subquery
            else {
                return None;
            };
            let SetExpr::Select(q) = &**body else {
                return None;
            };
            let [table] = used else {
                return None;
            };
            let types = types_of(q, table, calcs, conversions)?;
            let mut inner = inner(q, calcs, conversions, used, types)?;
            if !simple(s) {
                return None;
            }
            let columns: Vec<(String, String, DataType)> = projection(q)?
                .iter()
                .zip(&inner.window.types)
                .map(|((name, _), ty)| {
                    (
                        alias.name.value.clone(),
                        name.unwrap_or_default().to_string(),
                        *ty,
                    )
                })
                .collect();
            let read = Read {
                calcs,
                conversions,
                columns: &columns,
            };
            let filter = match &s.selection {
                Some(e) => {
                    let (node, kind) = read.node(e)?;
                    let node = *truth(node, kind)?;
                    if has_calc(&node) {
                        return None;
                    }
                    Some(node)
                }
                None => None,
            };
            let items = projection(s)?
                .into_iter()
                .map(|(_, e)| match read.plain(e)?.0 {
                    Node::Col(i) => Some(i),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if items.len() != out.len() || items.iter().zip(&out).any(|(&i, t)| columns[i].2 != *t)
            {
                return None;
            }
            inner.window.outer = Some(Outer { filter, items });
            inner
        }
        _ => inner(s, calcs, conversions, used, out.clone())?,
    };
    let Inner {
        window,
        columns,
        filter,
    } = inner_plan;
    let early = filter
        .as_ref()
        .is_none_or(|f| !on_places(f, calcs, conversions));
    Some(Plan {
        join: None,
        filter,
        early,
        items: Vec::new(),
        same: Vec::new(),
        group: None,
        distinct: false,
        order,
        limit,
        offset,
        calcs: calcs.to_vec(),
        conversions: conversions.to_vec(),
        having: None,
        window: Some(Box::new(window)),
        columns: columns.iter().map(|c| c.2).collect(),
        names,
        out,
    })
}

/// What is carried from row to row of one partition.
struct Running {
    rows: i64,
    dense: i64,
    totals: Vec<Total>,
    /// The last rows, for `lag`.
    past: VecDeque<Vec<Value>>,
}

#[derive(Default)]
struct Total {
    count: i64,
    sum: Sum,
    best: Option<Sql>,
}

impl Running {
    fn new(columns: usize) -> Running {
        Running {
            rows: 0,
            dense: 0,
            totals: (0..columns).map(|_| Total::default()).collect(),
            past: VecDeque::new(),
        }
    }
}

impl Native {
    /// A condition on the values of the query with the window.
    fn truth_of(
        &self,
        f: &Node,
        values: &[Value],
        types: &[DataType],
    ) -> Result<Option<bool>, String> {
        // Only columns, fixed values and comparisons: no calculation reads
        // the plan's own column types.
        Ok(match f {
            Node::Col(i) => match values::to_sql(values[*i].clone(), types[*i])? {
                Sql::Integer(n) => Some(n != 0),
                _ => None,
            },
            Node::Cmp(op, a, b) => {
                let value = |n: &Node| match n {
                    Node::Col(i) => values::to_sql(values[*i].clone(), types[*i]),
                    Node::Lit(v) => Ok(v.clone()),
                    _ => Err("not a value".into()),
                };
                let (a, b) = (value(a)?, value(b)?);
                if matches!(a, Sql::Null) || matches!(b, Sql::Null) {
                    None
                } else {
                    let o = compare(&a, &b);
                    Some(match op {
                        Cmp::Eq => o.is_eq(),
                        Cmp::Ne => o.is_ne(),
                        Cmp::Lt => o.is_lt(),
                        Cmp::Le => o.is_le(),
                        Cmp::Gt => o.is_gt(),
                        Cmp::Ge => o.is_ge(),
                    })
                }
            }
            Node::And(a, b) => match (
                self.truth_of(a, values, types)?,
                self.truth_of(b, values, types)?,
            ) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            },
            Node::Or(a, b) => match (
                self.truth_of(a, values, types)?,
                self.truth_of(b, values, types)?,
            ) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
            Node::Not(a) => self.truth_of(a, values, types)?.map(|v| !v),
            Node::IsNull(negated, a) => {
                let null = match &**a {
                    Node::Col(i) => values[*i].is_null(),
                    Node::Lit(v) => matches!(v, Sql::Null),
                    _ => return Err("not a value".into()),
                };
                Some(null != *negated)
            }
            _ => return Err("not a simple condition".into()),
        })
    }

    fn value_of(&self, node: Option<&Node>, row: &[Value]) -> Result<Sql, String> {
        match node {
            Some(n) => self.eval(n, row, &[]),
            None => Ok(Sql::Null),
        }
    }

    /// The values of the rows of one unit: rows the window does not tell
    /// apart, or a whole partition when `lead` looks ahead in it.
    fn unit(
        &self,
        w: &Window,
        running: &mut Running,
        rows: &[Vec<Value>],
        lag: usize,
        out: &mut dyn FnMut(Vec<Value>) -> Result<(), String>,
    ) -> Result<(), String> {
        let peers =
            |a: &[Value], b: &[Value]| crate::spill::cmp_rows(&w.keys[w.partition..], a, b).is_eq();
        let mut start = 0;
        while start < rows.len() {
            let mut end = start + 1;
            while end < rows.len() && peers(&rows[start], &rows[end]) {
                end += 1;
            }
            // Aggregates have the peers of a row, and all before them.
            for (column, total) in w.columns.iter().zip(&mut running.totals) {
                let Column::Func(func, node, _, _) = column else {
                    continue;
                };
                if !matches!(
                    func,
                    Func::CountRows | Func::Count | Func::Sum | Func::Avg | Func::Min | Func::Max
                ) {
                    continue;
                }
                for row in &rows[start..end] {
                    if *func == Func::CountRows {
                        total.count += 1;
                        continue;
                    }
                    let v = self.value_of(node.as_ref(), row)?;
                    if matches!(v, Sql::Null) {
                        continue;
                    }
                    total.count += 1;
                    match func {
                        Func::Sum | Func::Avg => total.sum.add(ValueRef::from(&v), 1)?,
                        Func::Min | Func::Max => {
                            let better = total.best.as_ref().is_none_or(|b| {
                                let o = compare(&v, b);
                                if *func == Func::Min {
                                    o.is_lt()
                                } else {
                                    o.is_gt()
                                }
                            });
                            if better {
                                total.best = Some(v);
                            }
                        }
                        _ => {}
                    }
                }
            }
            let rank = running.rows + 1;
            running.dense += 1;
            // Values of the totals, once for all peers.
            let totals = w
                .columns
                .iter()
                .zip(&running.totals)
                .map(|(column, total)| {
                    let Column::Func(func, ..) = column else {
                        return Ok(Sql::Null);
                    };
                    Ok(match func {
                        Func::CountRows | Func::Count => Sql::Integer(total.count),
                        Func::Sum => total.sum.sum()?,
                        Func::Avg => total.sum.average()?,
                        Func::Min | Func::Max => total.best.clone().unwrap_or(Sql::Null),
                        _ => Sql::Null,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            for i in start..end {
                let row = &rows[i];
                running.rows += 1;
                let mut values = Vec::with_capacity(w.columns.len());
                for ((column, ty), total) in w.columns.iter().zip(&w.types).zip(&totals) {
                    let v = match column {
                        Column::Value(n) => self.eval(n, row, &[])?,
                        Column::Func(func, node, n, default) => match func {
                            Func::RowNumber => Sql::Integer(running.rows),
                            Func::Rank => Sql::Integer(rank),
                            Func::DenseRank => Sql::Integer(running.dense),
                            Func::Lag | Func::Lead => {
                                let other = if *n == 0 {
                                    Some(row)
                                } else if *func == Func::Lead {
                                    i.checked_add(*n).and_then(|i| rows.get(i))
                                } else if *n <= i - start {
                                    rows.get(i - *n)
                                } else {
                                    let back = *n - (i - start);
                                    running
                                        .past
                                        .len()
                                        .checked_sub(back)
                                        .and_then(|k| running.past.get(k))
                                };
                                match other {
                                    Some(other) => self.value_of(node.as_ref(), other)?,
                                    None => self.value_of(default.as_ref(), row)?,
                                }
                            }
                            _ => total.clone(),
                        },
                    };
                    values.push(values::from_sql(ValueRef::from(&v), *ty, &self.places)?);
                }
                out(values)?;
            }
            if lag > 0 {
                for row in &rows[start..end] {
                    running.past.push_back(row.clone());
                    if running.past.len() > lag {
                        running.past.pop_front();
                    }
                }
            }
            start = end;
        }
        Ok(())
    }

    /// Calculates the window functions and sorts the result.
    pub(super) fn windowed(&self, stop: &[Arc<AtomicBool>]) -> Result<Sort, Failure> {
        let Some(w) = &self.plan.window else {
            return Err(Failure::Left);
        };
        if self.failed || (w.keys.is_empty() && !self.kept[0].runs.is_empty()) {
            return Err(Failure::Left);
        }
        let cancelled = || stop.iter().any(|s| s.load(Memory::Relaxed));
        // The rows in the order of the window.
        let schema = |types: &[DataType]| {
            Schema::new(
                types
                    .iter()
                    .enumerate()
                    .map(|(i, t)| Field::new(format!("c{i}").as_str(), *t))
                    .collect(),
            )
        };
        let sorted = |keys: &[Key], types: &[DataType]| -> Result<Sort, DataError> {
            let keys = keys
                .iter()
                .map(|k| SortKey {
                    name: format!("c{}", k.index),
                    desc: k.desc,
                    ignore_case: false,
                })
                .collect();
            let mut sort = Sort::new(keys, Some(self.memory / 4)).packed();
            sort.output_schema(&schema(types))?;
            Ok(sort)
        };
        let mut input = sorted(&w.keys, &self.plan.columns)?;
        let filtered = self.plan.early;
        for (n, row) in (1u64..).zip(self.source()) {
            if n % 4096 == 0 && cancelled() {
                return Err(err(crate::runner::CANCELLED).into());
            }
            let row = row?;
            if !filtered && !self.passes(&row)? {
                continue;
            }
            input.apply(Row {
                row: n,
                values: row.into_owned(),
            })?;
        }
        let out_types: Vec<DataType> = self.plan.names.iter().map(|n| n.1).collect();
        let mut result = sorted(&self.plan.order, &out_types)?;
        let mut count = 0u64;
        let mut give = |values: Vec<Value>| -> Result<(), String> {
            let values = match &w.outer {
                Some(outer) => {
                    if let Some(f) = &outer.filter
                        && self.truth_of(f, &values, &w.types)? != Some(true)
                    {
                        return Ok(());
                    }
                    outer.items.iter().map(|&i| values[i].clone()).collect()
                }
                None => values,
            };
            count += 1;
            result
                .apply(Row { row: count, values })
                .map_err(|e| e.to_string())?;
            Ok(())
        };
        let whole = w
            .columns
            .iter()
            .any(|c| matches!(c, Column::Func(Func::Lead, ..)));
        let lag = w
            .columns
            .iter()
            .filter_map(|c| match c {
                Column::Func(Func::Lag, _, n, _) => Some(*n),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let partition = &w.keys[..w.partition];
        let mut unit: Vec<Vec<Value>> = Vec::new();
        let mut size = 0;
        let mut running = Running::new(w.columns.len());
        // What is ordered by the window: the keys are columns of the row.
        let same =
            |keys: &[Key], a: &[Value], b: &[Value]| crate::spill::cmp_rows(keys, a, b).is_eq();
        for (n, row) in (1u64..).zip(input.finish()?) {
            if n % 4096 == 0 && cancelled() {
                return Err(err(crate::runner::CANCELLED).into());
            }
            let values = row?.values;
            if let Some(last) = unit.last() {
                let new_partition = !same(partition, last, &values);
                let ends =
                    new_partition || (!whole && !same(&w.keys[w.partition..], last, &values));
                if ends {
                    self.unit(w, &mut running, &unit, lag, &mut give)
                        .map_err(|_| Failure::Left)?;
                    unit.clear();
                    size = 0;
                    if new_partition {
                        running = Running::new(w.columns.len());
                    }
                }
            }
            size += 48 + values.iter().map(crate::spill::value_size).sum::<usize>();
            if size > self.memory / 4 {
                return Err(Failure::Left);
            }
            unit.push(values);
        }
        self.unit(w, &mut running, &unit, lag, &mut give)
            .map_err(|_| Failure::Left)?;
        Ok(result)
    }
}
