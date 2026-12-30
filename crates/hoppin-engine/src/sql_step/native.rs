//! Simple queries run without SQLite.
//!
//! The plan is read from the query [`super::compile`] wrote, not from the one
//! of the user, so it computes what SQLite would: values are held in SQLite's
//! own representation ([`Sql`]), calculations and conversions go through the
//! same functions ([`super::values`]), and anything that is not plainly the
//! same is left to SQLite.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as Memory};

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use rusqlite::types::{Value as Sql, ValueRef};
use sqlparser::ast::{
    self, BinaryOperator as Bin, Expr, FunctionArg, FunctionArgExpr, FunctionArguments,
    GroupByExpr, LimitClause, OrderByKind, OrderBySort, Query, SelectItem, SetExpr, Statement,
    TableFactor, UnaryOperator,
};
use sqlparser::dialect::SQLiteDialect;
use sqlparser::parser::Parser;

use super::values::{self, Calc, Places, Sum, name_columns};
use crate::blocking::{Sort, SortKey};
use crate::spill::{Key, Run, RunReader, row_size};
use crate::transform::{Rows, Transform};

/// The longest `ORDER BY ... LIMIT` result kept while the rows are read.
const MOST_FIRST: usize = 100_000;

/// The storage class of what a node gives, apart from NULL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int,
    Real,
    Text,
    /// A decimal, as the bytes SQLite sorts.
    Blob,
}

fn kind_of(ty: DataType) -> Kind {
    match ty {
        DataType::Integer | DataType::Boolean => Kind::Int,
        DataType::Float => Kind::Real,
        DataType::Decimal { .. } => Kind::Blob,
        DataType::String | DataType::Date | DataType::Timestamp => Kind::Text,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    /// A column of the loaded row, by position.
    Col(usize),
    Lit(Sql),
    Calc(usize, Vec<Node>),
    Cmp(Cmp, Box<Node>, Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Not(Box<Node>),
    IsNull(bool, Box<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aggregate {
    CountRows,
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

enum Item {
    Scalar(Node),
    /// Only in a grouped query.
    Agg(Aggregate, Option<Node>),
    /// The value of a grouping expression, by position.
    Key(usize),
}

pub(super) struct Plan {
    filter: Option<Node>,
    /// Whether the filter can be tried while rows are loaded: it does not
    /// depend on how many places the decimals of all rows have.
    early: bool,
    items: Vec<Item>,
    /// `Some` for a grouped query (empty: one group, all rows).
    group: Option<Vec<Node>>,
    distinct: bool,
    order: Vec<Key>,
    limit: Option<u64>,
    offset: u64,
    calcs: Vec<Calc>,
    /// Of the columns loaded, in order.
    columns: Vec<DataType>,
    names: Vec<(String, DataType)>,
    out: Vec<DataType>,
}

/// What the translation needs to know about the compiled query.
struct Read<'a> {
    calcs: &'a [Calc],
    /// Loaded columns: name in the query (`c3`) and type.
    columns: &'a [(String, DataType)],
}

impl Read<'_> {
    fn node(&self, e: &Expr) -> Option<(Node, Option<Kind>)> {
        Some(match e {
            Expr::Nested(x) => self.node(x)?,
            Expr::CompoundIdentifier(parts) => {
                let [_, column] = &parts[..] else {
                    return None;
                };
                let i = self.columns.iter().position(|c| c.0 == column.value)?;
                (Node::Col(i), Some(kind_of(self.columns[i].1)))
            }
            Expr::Value(v) => match &v.value {
                ast::Value::Null => (Node::Lit(Sql::Null), None),
                ast::Value::Number(n, false) => {
                    (Node::Lit(Sql::Integer(n.parse().ok()?)), Some(Kind::Int))
                }
                ast::Value::SingleQuotedString(s) => {
                    (Node::Lit(Sql::Text(s.clone())), Some(Kind::Text))
                }
                _ => return None,
            },
            Expr::Function(f) => {
                let (name, args) = call(f)?;
                match name.as_str() {
                    "hop_dec" => {
                        let [Expr::Value(v)] = args[..] else {
                            return None;
                        };
                        let ast::Value::SingleQuotedString(d) = &v.value else {
                            return None;
                        };
                        (
                            Node::Lit(Sql::Blob(values::encode(d).ok()?)),
                            Some(Kind::Blob),
                        )
                    }
                    "hop_calc" => {
                        let (Expr::Value(v), rest) = args.split_first()? else {
                            return None;
                        };
                        let ast::Value::Number(n, false) = &v.value else {
                            return None;
                        };
                        let i: usize = n.parse().ok()?;
                        let c = self.calcs.get(i)?;
                        let args = rest
                            .iter()
                            .map(|a| Some(self.node(a)?.0))
                            .collect::<Option<Vec<_>>>()?;
                        (Node::Calc(i, args), Some(kind_of(c.ty)))
                    }
                    _ => return None,
                }
            }
            Expr::BinaryOp { left, op, right } => {
                let (a, ka) = self.node(left)?;
                let (b, kb) = self.node(right)?;
                let cmp = match op {
                    Bin::And => {
                        return Some((Node::And(truth(a, ka)?, truth(b, kb)?), Some(Kind::Int)));
                    }
                    Bin::Or => {
                        return Some((Node::Or(truth(a, ka)?, truth(b, kb)?), Some(Kind::Int)));
                    }
                    Bin::Eq => Cmp::Eq,
                    Bin::NotEq => Cmp::Ne,
                    Bin::Lt => Cmp::Lt,
                    Bin::LtEq => Cmp::Le,
                    Bin::Gt => Cmp::Gt,
                    Bin::GtEq => Cmp::Ge,
                    _ => return None,
                };
                if let (Some(x), Some(y)) = (ka, kb)
                    && x != y
                {
                    return None;
                }
                (Node::Cmp(cmp, Box::new(a), Box::new(b)), Some(Kind::Int))
            }
            Expr::UnaryOp {
                op: UnaryOperator::Not,
                expr,
            } => {
                let (a, k) = self.node(expr)?;
                (Node::Not(truth(a, k)?), Some(Kind::Int))
            }
            Expr::IsNull(x) | Expr::IsNotNull(x) => {
                let negated = matches!(e, Expr::IsNotNull(_));
                (
                    Node::IsNull(negated, Box::new(self.node(x)?.0)),
                    Some(Kind::Int),
                )
            }
            _ => return None,
        })
    }

    /// An item of a grouped query.
    fn aggregate(&self, e: &Expr, group: &[Node]) -> Option<Item> {
        if let Expr::Function(f) = e {
            let name = f.name.to_string().to_lowercase();
            let agg = match name.as_str() {
                "count" => Aggregate::Count,
                "hop_sum" => Aggregate::Sum,
                "hop_avg" => Aggregate::Avg,
                "min" => Aggregate::Min,
                "max" => Aggregate::Max,
                _ => return self.key(e, group),
            };
            if f.over.is_some() || f.filter.is_some() {
                return None;
            }
            let FunctionArguments::List(l) = &f.args else {
                return None;
            };
            if l.duplicate_treatment.is_some() || !l.clauses.is_empty() {
                return None;
            }
            return match &l.args[..] {
                [FunctionArg::Unnamed(FunctionArgExpr::Wildcard)] if agg == Aggregate::Count => {
                    Some(Item::Agg(Aggregate::CountRows, None))
                }
                [FunctionArg::Unnamed(FunctionArgExpr::Expr(x))] => {
                    Some(Item::Agg(agg, Some(self.node(x)?.0)))
                }
                _ => None,
            };
        }
        self.key(e, group)
    }

    fn key(&self, e: &Expr, group: &[Node]) -> Option<Item> {
        let node = self.node(e)?.0;
        group.iter().position(|g| *g == node).map(Item::Key)
    }
}

/// A node used as true or false.
fn truth(node: Node, kind: Option<Kind>) -> Option<Box<Node>> {
    matches!(kind, None | Some(Kind::Int)).then(|| Box::new(node))
}

/// The name and arguments of a plain function call.
fn call(f: &ast::Function) -> Option<(String, Vec<&Expr>)> {
    if f.over.is_some() || f.filter.is_some() {
        return None;
    }
    let FunctionArguments::List(l) = &f.args else {
        return None;
    };
    if l.duplicate_treatment.is_some() || !l.clauses.is_empty() {
        return None;
    }
    let args = l
        .args
        .iter()
        .map(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some((f.name.to_string(), args))
}

fn number(e: &Expr) -> Option<u64> {
    match e {
        Expr::Value(v) => match &v.value {
            ast::Value::Number(n, false) => n.parse().ok(),
            _ => None,
        },
        _ => None,
    }
}

/// The rows of `OFFSET` and `LIMIT`, numbered.
fn cut<'a>(
    rows: impl Iterator<Item = Result<Row, DataError>> + 'a,
    offset: u64,
    limit: Option<u64>,
) -> impl Iterator<Item = Result<Row, DataError>> + 'a {
    let offset = usize::try_from(offset).unwrap_or(usize::MAX);
    let limit = limit.map_or(usize::MAX, |l| usize::try_from(l).unwrap_or(usize::MAX));
    (1..)
        .zip(rows.skip(offset).take(limit))
        .map(|(n, row)| row.map(|row| Row { row: n, ..row }))
}

fn has_calc(n: &Node) -> bool {
    match n {
        Node::Calc(..) => true,
        Node::Col(_) | Node::Lit(_) => false,
        Node::Cmp(_, a, b) | Node::And(a, b) | Node::Or(a, b) => has_calc(a) || has_calc(b),
        Node::Not(a) | Node::IsNull(_, a) => has_calc(a),
    }
}

impl Plan {
    /// A plan for the compiled query `sql`, if it is one of the simple
    /// shapes. Call inside [`super::with_stack`].
    pub(super) fn read(
        sql: &str,
        calcs: &[Calc],
        columns: &[(String, DataType)],
        names: Vec<(String, DataType)>,
    ) -> Option<Plan> {
        let out: Vec<DataType> = names.iter().map(|n| n.1).collect();
        let mut all = Parser::parse_sql(&SQLiteDialect {}, sql).ok()?;
        let (Statement::Query(q), true) = (all.pop()?, all.is_empty()) else {
            return None;
        };
        let Query {
            with: None,
            body,
            order_by,
            limit_clause,
            fetch: None,
            ..
        } = *q
        else {
            return None;
        };
        let SetExpr::Select(s) = *body else {
            return None;
        };
        let [from] = &s.from[..] else {
            return None;
        };
        if !from.joins.is_empty()
            || !matches!(&from.relation, TableFactor::Table { name, args: None, .. }
                if name.to_string() == "t0")
            || s.having.is_some()
            || !s.named_window.is_empty()
        {
            return None;
        }
        let distinct = match &s.distinct {
            None | Some(ast::Distinct::All) => false,
            Some(ast::Distinct::Distinct) => true,
            Some(_) => return None,
        };
        let read = Read { calcs, columns };
        let filter = match &s.selection {
            Some(e) => {
                let (node, kind) = read.node(e)?;
                Some(*truth(node, kind)?)
            }
            None => None,
        };
        let group = match &s.group_by {
            GroupByExpr::Expressions(e, m) if m.is_empty() => e
                .iter()
                .map(|e| Some(read.node(e)?.0))
                .collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        let exprs: Vec<&Expr> = s
            .projection
            .iter()
            .map(|p| match p {
                SelectItem::ExprWithAlias { expr, .. } => Some(expr),
                SelectItem::UnnamedExpr(expr) => Some(expr),
                _ => None,
            })
            .collect::<Option<_>>()?;
        if exprs.len() != out.len() {
            return None;
        }
        let aggregates = exprs.iter().any(|e| {
            matches!(e, Expr::Function(f) if matches!(
                f.name.to_string().as_str(),
                "count" | "hop_sum" | "hop_avg" | "min" | "max"
            ))
        });
        let grouped = !group.is_empty() || aggregates;
        let items = exprs
            .iter()
            .map(|e| {
                if grouped {
                    read.aggregate(e, &group)
                } else {
                    Some(Item::Scalar(read.node(e)?.0))
                }
            })
            .collect::<Option<Vec<_>>>()?;

        let mut order = Vec::new();
        if let Some(o) = &order_by {
            let OrderByKind::Expressions(e) = &o.kind else {
                return None;
            };
            for o in e {
                let index = usize::try_from(number(&o.expr)?).ok()?.checked_sub(1)?;
                let desc = match o.options.sort {
                    None | Some(OrderBySort::Asc) => false,
                    Some(OrderBySort::Desc) => true,
                    Some(_) => return None,
                };
                // NULL is the smallest value unless the query says otherwise.
                if o.with_fill.is_some() || o.options.nulls_first.is_some_and(|first| first == desc)
                {
                    return None;
                }
                if index >= out.len() {
                    return None;
                }
                order.push(Key {
                    index,
                    desc,
                    ignore_case: false,
                });
            }
        }
        let (limit, offset) = match &limit_clause {
            None => (None, 0),
            Some(LimitClause::LimitOffset {
                limit,
                offset,
                limit_by,
            }) if limit_by.is_empty() => {
                let limit = match limit {
                    Some(l) if l.to_string() == "-1" => None,
                    Some(l) => Some(number(l)?),
                    None => None,
                };
                let offset = match offset {
                    Some(o) => number(&o.value)?,
                    None => 0,
                };
                (limit, offset)
            }
            _ => return None,
        };
        // SQLite leaves the columns of some rows uncalculated; an error in
        // one of them must not appear.
        let calculated = items
            .iter()
            .any(|i| matches!(i, Item::Scalar(n) if has_calc(n)));
        if calculated && (offset > 0 || (limit.is_some() && !order.is_empty())) {
            return None;
        }
        // Without anything to order them, SQLite's own order is not promised
        // to be the one of the input.
        if distinct && grouped {
            return None;
        }
        if !filter.as_ref().is_none_or(|f| safe(f, true))
            || !items.iter().all(|i| match i {
                Item::Scalar(n) | Item::Agg(_, Some(n)) => in_order(n),
                _ => true,
            })
            || !group.iter().all(in_order)
        {
            return None;
        }
        let early = filter.as_ref().is_none_or(|f| !on_places(f, calcs));
        Some(Plan {
            filter,
            early,
            items,
            group: grouped.then_some(group),
            distinct,
            order,
            limit,
            offset,
            calcs: calcs.to_vec(),
            columns: columns.iter().map(|c| c.1).collect(),
            names,
            out,
        })
    }
}

/// Whether the condition `n` calculates what SQLite calculates, so that an
/// error appears in both or in neither. SQLite skips the second side of `AND`
/// and `OR` in ways that depend on where they stand; this follows it for the
/// conditions joined by `AND` at the `top`, and for an `OR` among them.
fn safe(n: &Node, top: bool) -> bool {
    match n {
        Node::And(a, b) => safe(a, top) && safe(b, top) && (top || !has_calc(b)),
        Node::Or(a, b) => safe(a, false) && safe(b, false) && (top || !has_calc(b)),
        Node::Not(a) => safe(a, false),
        _ => in_order(n),
    }
}

/// Whether a value has no `AND` or `OR` with a calculation on either side,
/// which SQLite may or may not stop early.
fn in_order(n: &Node) -> bool {
    match n {
        Node::And(a, b) | Node::Or(a, b) => !has_calc(a) && !has_calc(b),
        Node::Not(a) | Node::IsNull(_, a) => in_order(a),
        Node::Cmp(_, a, b) => in_order(a) && in_order(b),
        Node::Calc(_, args) => args.iter().all(in_order),
        Node::Col(_) | Node::Lit(_) => true,
    }
}

/// Why a compiled query has no [`Plan`], in words of the query.
pub(super) fn why_not(sql: &str) -> &'static str {
    // Text in quotes is a value, not part of the query.
    let text: String = sql.split('\'').step_by(2).collect::<Vec<_>>().join("''");
    let has = |w: &str| text.contains(w);
    if text.starts_with("WITH ") {
        "WITH"
    } else if has(" JOIN ") {
        "a join"
    } else if has(" UNION ") || has(" INTERSECT ") || has(" EXCEPT ") {
        "UNION, INTERSECT or EXCEPT"
    } else if has(" OVER (") {
        "a window function"
    } else if has("(SELECT ") {
        "a subquery"
    } else if has(" HAVING ") {
        "HAVING"
    } else if has("CASE ") {
        "CASE"
    } else if has(" LIKE ") || has(" GLOB ") {
        "LIKE"
    } else if has(" || ") {
        "||"
    } else if has("hop_cast(") {
        "CAST"
    } else if has(" LIMIT ") && has("hop_calc(") {
        "calculated columns with LIMIT and ORDER BY or OFFSET"
    } else {
        "an operator, function or combination only SQLite runs"
    }
}

/// Whether what `n` gives depends on the places of the decimals of all rows.
fn on_places(n: &Node, calcs: &[Calc]) -> bool {
    match n {
        Node::Calc(i, args) => {
            calcs[*i]
                .args
                .iter()
                .any(|t| matches!(t, DataType::Decimal { .. }))
                || args.iter().any(|a| on_places(a, calcs))
        }
        Node::Col(_) | Node::Lit(_) => false,
        Node::Cmp(_, a, b) | Node::And(a, b) | Node::Or(a, b) => {
            on_places(a, calcs) || on_places(b, calcs)
        }
        Node::Not(a) | Node::IsNull(_, a) => on_places(a, calcs),
    }
}

/// The order of SQLite: NULL, numbers, text, bytes.
fn compare(a: &Sql, b: &Sql) -> Ordering {
    fn rank(v: &Sql) -> u8 {
        match v {
            Sql::Null => 0,
            Sql::Integer(_) | Sql::Real(_) => 1,
            Sql::Text(_) => 2,
            Sql::Blob(_) => 3,
        }
    }
    match (a, b) {
        (Sql::Integer(x), Sql::Integer(y)) => x.cmp(y),
        (Sql::Real(x), Sql::Real(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Sql::Text(x), Sql::Text(y)) => x.cmp(y),
        (Sql::Blob(x), Sql::Blob(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Bytes that are equal for values SQLite counts as equal.
fn key_bytes(values: &[Sql]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        let (tag, bytes): (u8, Vec<u8>) = match v {
            Sql::Null => (0, Vec::new()),
            Sql::Integer(i) => (1, i.to_le_bytes().to_vec()),
            // `-0.0` is `0.0`.
            Sql::Real(f) => (2, (f + 0.0).to_bits().to_le_bytes().to_vec()),
            Sql::Text(t) => (3, t.as_bytes().to_vec()),
            Sql::Blob(b) => (4, b.clone()),
        };
        out.push(tag);
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend(bytes);
    }
    out
}

/// The rows kept until the last one is read, in memory or in temporary files.
#[derive(Default)]
pub(super) struct Kept {
    rows: Vec<Row>,
    size: usize,
    runs: Vec<Run>,
}

impl Kept {
    fn push(&mut self, row: Row, budget: usize) -> Result<(), DataError> {
        self.size += row_size(&row);
        self.rows.push(row);
        if self.size > budget {
            let run = Run::write(&std::env::temp_dir(), "sql", self.rows.drain(..))?;
            self.runs.push(run);
            self.size = 0;
        }
        Ok(())
    }

    /// The rows in the order they came.
    pub(super) fn iter(&self) -> KeptRows<'_> {
        KeptRows {
            runs: self.runs.iter(),
            reader: None,
            rows: self.rows.iter(),
        }
    }
}

pub(super) struct KeptRows<'a> {
    runs: std::slice::Iter<'a, Run>,
    reader: Option<RunReader<'a>>,
    rows: std::slice::Iter<'a, Row>,
}

impl<'a> Iterator for KeptRows<'a> {
    type Item = Result<Cow<'a, Row>, DataError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(reader) = &mut self.reader {
                match reader.next_row() {
                    Ok(Some(row)) => return Some(Ok(Cow::Owned(row))),
                    Ok(None) => self.reader = None,
                    Err(e) => return Some(Err(e)),
                }
            }
            match self.runs.next() {
                Some(run) => match run.reader() {
                    Ok(reader) => self.reader = Some(reader),
                    Err(e) => return Some(Err(e)),
                },
                None => return self.rows.next().map(|r| Ok(Cow::Borrowed(r))),
            }
        }
    }
}

/// Why the plan could not give a result.
pub(super) enum Failure {
    /// Left to SQLite: too many groups or distinct values for memory (it
    /// works on disk), or rows whose order it chooses.
    Left,
    Error(DataError),
}

impl From<DataError> for Failure {
    fn from(e: DataError) -> Self {
        Failure::Error(e)
    }
}

fn err(e: impl Into<String>) -> DataError {
    DataError::new(Location::default(), e.into())
}

pub(super) struct Native {
    pub(super) plan: Plan,
    pub(super) kept: Kept,
    places: Places,
    memory: usize,
    /// Rows the filter let through (all, without one).
    passed: u64,
    /// The filter failed on a row: the query is SQLite's, which says where,
    /// and every row from that one on is kept for it.
    failed: bool,
    /// Sorts the result of `ORDER BY`.
    sort: Option<Sort>,
    /// The result of a grouped or `DISTINCT` query.
    ready: Option<Vec<Row>>,
}

struct Group {
    keys: Vec<Sql>,
    states: Vec<State>,
}

enum State {
    None,
    Count(i64),
    Sum(Box<Sum>),
    Best(Sql),
}

impl Native {
    pub(super) fn new(plan: Plan, places: Places, memory: usize) -> Native {
        Native {
            plan,
            kept: Kept::default(),
            places,
            memory,
            passed: 0,
            failed: false,
            sort: None,
            ready: None,
        }
    }

    fn eval(&self, n: &Node, row: &[Value]) -> Result<Sql, String> {
        Ok(match n {
            Node::Col(i) => values::to_sql(row[*i].clone(), self.plan.columns[*i])?,
            Node::Lit(v) => v.clone(),
            Node::Calc(i, args) => {
                let c = &self.plan.calcs[*i];
                let at = |e: String| format!("{}: {}", c.label, name_columns(e, &c.names));
                let args = c
                    .args
                    .iter()
                    .zip(args)
                    .map(|(ty, a)| self.value(a, row, *ty).map_err(at))
                    .collect::<Result<Vec<_>, _>>()?;
                let v = c.expr.value(&args).map_err(at)?.into_owned();
                values::to_sql(v, c.ty).map_err(at)?
            }
            Node::Cmp(op, a, b) => {
                let a = self.eval(a, row)?;
                let b = self.eval(b, row)?;
                if matches!(a, Sql::Null) || matches!(b, Sql::Null) {
                    Sql::Null
                } else {
                    let o = compare(&a, &b);
                    Sql::Integer(i64::from(match op {
                        Cmp::Eq => o.is_eq(),
                        Cmp::Ne => o.is_ne(),
                        Cmp::Lt => o.is_lt(),
                        Cmp::Le => o.is_le(),
                        Cmp::Gt => o.is_gt(),
                        Cmp::Ge => o.is_ge(),
                    }))
                }
            }
            Node::And(a, b) => match self.truth(a, row)? {
                Some(false) => Sql::Integer(0),
                // SQLite does not read on under NULL in a condition.
                None if has_calc(b) => Sql::Null,
                x => match (x, self.truth(b, row)?) {
                    (_, Some(false)) => Sql::Integer(0),
                    (Some(true), Some(true)) => Sql::Integer(1),
                    _ => Sql::Null,
                },
            },
            Node::Or(a, b) => match self.truth(a, row)? {
                Some(true) => Sql::Integer(1),
                x => match (x, self.truth(b, row)?) {
                    (_, Some(true)) => Sql::Integer(1),
                    (Some(false), Some(false)) => Sql::Integer(0),
                    _ => Sql::Null,
                },
            },
            Node::Not(a) => match self.truth(a, row)? {
                Some(v) => Sql::Integer(i64::from(!v)),
                None => Sql::Null,
            },
            Node::IsNull(negated, a) => Sql::Integer(i64::from(
                matches!(self.eval(a, row)?, Sql::Null) != *negated,
            )),
        })
    }

    fn truth(&self, n: &Node, row: &[Value]) -> Result<Option<bool>, String> {
        Ok(match self.eval(n, row)? {
            Sql::Integer(i) => Some(i != 0),
            _ => None,
        })
    }

    /// What `n` gives, as a value of type `ty`.
    fn value(&self, n: &Node, row: &[Value], ty: DataType) -> Result<Value, String> {
        // These come back from SQLite as they went in.
        if let Node::Col(i) = n
            && self.plan.columns[*i] == ty
            && matches!(
                (&row[*i], ty),
                (Value::Null, _)
                    | (Value::Int(_), DataType::Integer)
                    | (Value::Text(_), DataType::String)
                    | (Value::Bool(_), DataType::Boolean)
            )
        {
            return Ok(row[*i].clone());
        }
        let v = self.eval(n, row)?;
        values::from_sql(ValueRef::from(&v), ty, &self.places)
    }

    /// Whether the row passes. A row with NULL for the condition does not.
    fn passes(&self, row: &[Value]) -> Result<bool, DataError> {
        match &self.plan.filter {
            Some(f) => Ok(self.truth(f, row).map_err(err)? == Some(true)),
            None => Ok(true),
        }
    }

    /// Rows after these cannot be part of the result, nor give an error.
    fn enough(&self) -> Option<u64> {
        let p = &self.plan;
        (p.group.is_none() && !p.distinct && p.order.is_empty())
            .then(|| p.limit.map(|l| l.saturating_add(p.offset)))
            .flatten()
    }

    /// Takes one row of the input: its columns are those loaded, checked to
    /// be values SQLite can hold.
    pub(super) fn add(&mut self, row: Row) -> Result<(), DataError> {
        if self.enough().is_some_and(|n| self.passed >= n) {
            return Ok(());
        }
        if self.plan.early && !self.failed {
            match self.passes(&row.values) {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(_) => self.failed = true,
            }
        }
        self.passed += 1;
        self.kept.push(row, self.memory / 2)
    }

    /// The values of the output, for the rows that the filter lets through.
    fn projected<'a>(
        &'a self,
        stop: Vec<Arc<AtomicBool>>,
    ) -> impl Iterator<Item = Result<Vec<Value>, DataError>> + 'a {
        // The filter has been applied, unless it failed on a row: then it is
        // applied again, up to the same error.
        let filtered = self.plan.early && !self.failed;
        let mut n = 0u64;
        self.kept.iter().filter_map(move |row| {
            n += 1;
            if n.is_multiple_of(4096) && stop.iter().any(|s| s.load(Memory::Relaxed)) {
                return Some(Err(err(crate::runner::CANCELLED)));
            }
            let row = match row {
                Ok(row) => row,
                Err(e) => return Some(Err(e)),
            };
            if !filtered {
                match self.passes(&row.values) {
                    Ok(true) => {}
                    Ok(false) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
            Some(self.project(&row.values))
        })
    }

    fn project(&self, row: &[Value]) -> Result<Vec<Value>, DataError> {
        self.plan
            .items
            .iter()
            .zip(&self.plan.out)
            .map(|(item, ty)| match item {
                Item::Scalar(n) => self.value(n, row, *ty).map_err(err),
                _ => Err(err("not a grouped query")),
            })
            .collect()
    }

    /// Does what can leave the query to SQLite, or fail before any row is
    /// given; [`Native::rows`] gives the result.
    pub(super) fn prepare(&mut self, stop: &[Arc<AtomicBool>]) -> Result<(), Failure> {
        let cancelled = || stop.iter().any(|s| s.load(Memory::Relaxed));
        if self.plan.group.is_some() || self.plan.distinct {
            if self.failed {
                return Err(Failure::Left);
            }
            match self.collected(stop.to_vec(), &cancelled) {
                Ok(rows) => self.ready = Some(rows),
                // SQLite may meet another row first, and say so.
                Err(Failure::Error(_)) if !cancelled() => return Err(Failure::Left),
                Err(e) => return Err(e),
            }
        } else if let Some(first) = self.first_of_the_order() {
            self.ready = Some(self.top(first, stop.to_vec())?);
        } else if !self.plan.order.is_empty() {
            let names = &self.plan.names;
            let keys = self
                .plan
                .order
                .iter()
                .map(|k| SortKey {
                    name: names[k.index].0.clone(),
                    desc: k.desc,
                    ignore_case: false,
                })
                .collect();
            let mut sort = Sort::new(keys, Some(self.memory / 2));
            let schema = Schema::new(
                names
                    .iter()
                    .map(|(name, ty)| Field::new(name.as_str(), *ty))
                    .collect(),
            );
            sort.output_schema(&schema)?;
            for (n, values) in (1..).zip(self.projected(stop.to_vec())) {
                sort.apply(Row {
                    row: n,
                    values: values?,
                })?;
            }
            self.sort = Some(sort);
        }
        Ok(())
    }

    /// For `ORDER BY` with a small `LIMIT`: how many rows from the start of
    /// the order the result can use.
    fn first_of_the_order(&self) -> Option<usize> {
        let p = &self.plan;
        if p.order.is_empty() || p.group.is_some() || p.distinct {
            return None;
        }
        usize::try_from(p.limit?.checked_add(p.offset)?)
            .ok()
            .filter(|n| *n <= MOST_FIRST)
    }

    /// The first `n` rows of the order, without sorting all of them.
    fn top(&self, n: usize, stop: Vec<Arc<AtomicBool>>) -> Result<Vec<Row>, Failure> {
        let mut first: Vec<Row> = Vec::new();
        let mut size = 0;
        // Twice as many as are kept, so that each sort drops half.
        let full = n.saturating_mul(2).max(1024);
        for values in self.projected(stop) {
            let row = Row {
                row: 0,
                values: values?,
            };
            size += row_size(&row);
            first.push(row);
            // Rows of the same place keep the order they were read in.
            if first.len() >= full {
                crate::spill::sort_rows(&self.plan.order, &mut first);
                first.truncate(n);
                size = first.iter().map(row_size).sum();
            }
            if size > self.memory / 2 {
                return Err(Failure::Left);
            }
        }
        crate::spill::sort_rows(&self.plan.order, &mut first);
        first.truncate(n);
        Ok(first)
    }

    pub(super) fn rows(&mut self, stop: Vec<Arc<AtomicBool>>) -> Result<Rows<'_>, DataError> {
        let (offset, limit) = (self.plan.offset, self.plan.limit);
        if let Some(rows) = self.ready.take() {
            return Ok(Box::new(cut(rows.into_iter().map(Ok), offset, limit)));
        }
        match self.sort {
            Some(ref mut sort) => Ok(Box::new(cut(sort.finish()?, offset, limit))),
            None => {
                // As SQLite: row by row, and an error where it is met.
                let rows = self
                    .projected(stop)
                    .map(|v| v.map(|values| Row { row: 0, values }));
                Ok(Box::new(cut(rows, offset, limit)))
            }
        }
    }

    /// The result of a grouped or `DISTINCT` query, built in memory.
    fn collected(
        &self,
        stop: Vec<Arc<AtomicBool>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<Row>, Failure> {
        let mut result = match &self.plan.group {
            Some(group) => self.grouped(group, cancelled)?,
            None => self.unique(stop)?,
        };
        if !self.plan.order.is_empty() {
            crate::spill::sort_rows(&self.plan.order, &mut result);
            // Rows the order does not tell apart come in the order SQLite
            // happens to choose, which after grouping or DISTINCT is not ours
            // to guess.
            if result.windows(2).any(|w| {
                crate::spill::cmp_rows(&self.plan.order, &w[0].values, &w[1].values).is_eq()
            }) {
                return Err(Failure::Left);
            }
        }
        Ok(result)
    }

    fn unique(&self, stop: Vec<Arc<AtomicBool>>) -> Result<Vec<Row>, Failure> {
        let mut result = Vec::new();
        let mut size = 0;
        let mut seen = HashSet::new();
        for values in self.projected(stop) {
            let values = values?;
            let key: Vec<Sql> = values
                .iter()
                .zip(&self.plan.out)
                .map(|(v, ty)| values::to_sql(v.clone(), *ty))
                .collect::<Result<_, _>>()
                .map_err(err)?;
            let key = key_bytes(&key);
            size += key.len() + 48;
            if !seen.insert(key) {
                continue;
            }
            let row = Row { row: 0, values };
            size += row_size(&row);
            if size > self.memory / 2 {
                return Err(Failure::Left);
            }
            result.push(row);
        }
        Ok(result)
    }

    fn grouped(&self, group: &[Node], stop: &dyn Fn() -> bool) -> Result<Vec<Row>, Failure> {
        let aggregates: Vec<(Aggregate, Option<&Node>)> = self
            .plan
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Agg(a, n) => Some((*a, n.as_ref())),
                _ => None,
            })
            .collect();
        let new_states = || {
            aggregates
                .iter()
                .map(|(a, _)| match a {
                    Aggregate::CountRows | Aggregate::Count => State::Count(0),
                    Aggregate::Sum | Aggregate::Avg => State::Sum(Box::default()),
                    Aggregate::Min | Aggregate::Max => State::None,
                })
                .collect::<Vec<_>>()
        };
        let mut at: HashMap<Vec<u8>, usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        if group.is_empty() {
            groups.push(Group {
                keys: Vec::new(),
                states: new_states(),
            });
        }
        let mut size = 0;
        let filtered = self.plan.early;
        let mut n = 0u64;
        for row in self.kept.iter() {
            let row = row?;
            let row = &row.values[..];
            n += 1;
            if n.is_multiple_of(4096) && stop() {
                return Err(err(crate::runner::CANCELLED).into());
            }
            if !filtered && !self.passes(row)? {
                continue;
            }
            let index = if group.is_empty() {
                0
            } else {
                let keys = group
                    .iter()
                    .map(|n| self.eval(n, row))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let bytes = key_bytes(&keys);
                match at.get(&bytes) {
                    Some(&i) => i,
                    None => {
                        size += 2 * bytes.len() + 128 + 64 * aggregates.len();
                        if size > self.memory / 2 {
                            return Err(Failure::Left);
                        }
                        at.insert(bytes, groups.len());
                        groups.push(Group {
                            keys,
                            states: new_states(),
                        });
                        groups.len() - 1
                    }
                }
            };
            for ((a, node), state) in aggregates.iter().zip(&mut groups[index].states) {
                let v = match node {
                    Some(n) => self.eval(n, row).map_err(err)?,
                    None => Sql::Integer(1),
                };
                if matches!(v, Sql::Null) {
                    continue;
                }
                match state {
                    State::Count(n) => *n += 1,
                    State::Sum(sum) => sum.add(ValueRef::from(&v), 1).map_err(err)?,
                    State::None => *state = State::Best(v),
                    State::Best(best) => {
                        let o = compare(&v, best);
                        if (*a == Aggregate::Min && o.is_lt())
                            || (*a == Aggregate::Max && o.is_gt())
                        {
                            *best = v;
                        }
                    }
                }
            }
        }
        // As SQLite, which sorts the rows by the grouping expressions.
        groups.sort_by(|a, b| {
            a.keys
                .iter()
                .zip(&b.keys)
                .map(|(a, b)| compare(a, b))
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
        });
        let mut result = Vec::with_capacity(groups.len());
        for g in groups {
            let mut states = g.states.into_iter().zip(&aggregates);
            let values = self
                .plan
                .items
                .iter()
                .zip(&self.plan.out)
                .map(|(item, ty)| {
                    let v = match item {
                        Item::Key(i) => g.keys[*i].clone(),
                        _ => {
                            let (state, (a, _)) = states.next().ok_or("no aggregate")?;
                            match state {
                                State::Count(n) => Sql::Integer(n),
                                State::Sum(s) if *a == Aggregate::Avg => s.average()?,
                                State::Sum(s) => s.sum()?,
                                State::Best(v) => v,
                                State::None => Sql::Null,
                            }
                        }
                    };
                    values::from_sql(ValueRef::from(&v), *ty, &self.places)
                })
                .collect::<Result<Vec<_>, String>>()
                .map_err(err)?;
            result.push(Row { row: 0, values });
        }
        Ok(result)
    }
}
