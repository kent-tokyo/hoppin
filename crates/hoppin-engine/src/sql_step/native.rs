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

use super::values::{self, Calc, Conversion, Places, Sum, name_columns};
use crate::blocking::{Sort, SortKey};
use crate::spill::{Key, Run, RunReader, row_size};
use crate::transform::{Rows, Transform};

mod window;

/// Rows kept before guessing how many groups there will be.
const SAMPLE: u64 = 100_000;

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
    Case(Vec<(Node, Node)>, Option<Box<Node>>),
    Like(Box<Node>, Vec<Tok>),
    Concat(Box<Node>, Box<Node>),
    /// `hop_cast`, by conversion.
    Cast(usize, Box<Node>),
    /// `hop_text`, with its second argument.
    TextOf(i64, Box<Node>),
    /// `hop_dec_of`.
    DecOf(Box<Node>),
    /// `hop_float`.
    Float(Box<Node>),
    /// In `HAVING`: a value of the group, by position.
    Group(usize),
}

/// A piece of a `LIKE` pattern.
#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Any,
    One,
    Lit(char),
}

/// SQLite takes no longer pattern.
const MAX_PATTERN: usize = 50_000;

/// `None` for a pattern that matches nothing: it ends with the escape.
fn pattern(p: &str, escape: Option<char>) -> Option<Vec<Tok>> {
    // SQLite reads text up to a NUL.
    let mut chars = p.split('\0').next().unwrap_or_default().chars();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        out.push(if Some(c) == escape {
            Tok::Lit(chars.next()?)
        } else if c == '%' {
            Tok::Any
        } else if c == '_' {
            Tok::One
        } else {
            Tok::Lit(c)
        });
    }
    Some(out)
}

/// `LIKE`, with letters of different case being different.
fn like(text: &str, pattern: &[Tok]) -> bool {
    let text = text.split('\0').next().unwrap_or_default();
    let (mut t, mut p) = (text.chars(), 0);
    // Where to go on after the last `%`, should what follows it not fit.
    let mut again: Option<(std::str::Chars<'_>, usize)> = None;
    loop {
        if pattern.get(p) == Some(&Tok::Any) {
            p += 1;
            again = Some((t.clone(), p));
            continue;
        }
        let mut next = t.clone();
        let fits = match (next.next(), pattern.get(p)) {
            (None, None) => return true,
            (None, Some(_)) => return false,
            (Some(_), Some(Tok::One)) => true,
            (Some(c), Some(Tok::Lit(l))) => c == *l,
            (Some(_), _) => false,
        };
        if fits {
            t = next;
            p += 1;
            continue;
        }
        let Some((from, at)) = &mut again else {
            return false;
        };
        from.next();
        t = from.clone();
        p = *at;
    }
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

/// `a JOIN b ON a.x = b.y [AND ...]`, or a `LEFT JOIN`. The rows come in the
/// order of `a`, each with its matches in the order of `b`.
pub(super) struct Join {
    /// Which table is `a`, and which `b`.
    pub(super) outer: usize,
    pub(super) inner: usize,
    left: bool,
    /// Columns that must be equal, by position in the row of each side.
    keys: Vec<(usize, usize)>,
    /// How many columns each side has.
    widths: (usize, usize),
    /// The columns of `b` in the query, for the index SQLite uses.
    pub(super) index: Vec<String>,
}

pub(super) struct Plan {
    pub(super) join: Option<Join>,
    filter: Option<Node>,
    /// Whether the filter can be tried while rows are loaded: it does not
    /// depend on how many places the decimals of all rows have.
    early: bool,
    items: Vec<Item>,
    /// For each item, an earlier one that calculates the same, whose value
    /// it takes.
    same: Vec<Option<usize>>,
    /// `Some` for a grouped query (empty: one group, all rows).
    group: Option<Vec<Node>>,
    distinct: bool,
    order: Vec<Key>,
    limit: Option<u64>,
    offset: u64,
    calcs: Vec<Calc>,
    conversions: Vec<Conversion>,
    /// `HAVING`, and what it reads of a group.
    having: Option<(Node, Vec<Item>)>,
    /// Set for a query with window functions, which has no `items`.
    window: Option<Box<window::Window>>,
    /// Of the columns loaded, in order.
    columns: Vec<DataType>,
    names: Vec<(String, DataType)>,
    out: Vec<DataType>,
}

/// What the translation needs to know about the compiled query.
struct Read<'a> {
    calcs: &'a [Calc],
    conversions: &'a [Conversion],
    /// The columns of a row: table alias and name in the query (`r0`, `c3`)
    /// and type.
    columns: &'a [(String, String, DataType)],
}

impl Read<'_> {
    fn node(&self, e: &Expr) -> Option<(Node, Option<Kind>)> {
        Some(match e {
            Expr::Nested(x) => self.node(x)?,
            Expr::CompoundIdentifier(parts) => {
                let [table, column] = &parts[..] else {
                    return None;
                };
                let i = self
                    .columns
                    .iter()
                    .position(|c| c.0 == table.value && c.1 == column.value)?;
                (Node::Col(i), Some(kind_of(self.columns[i].2)))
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
                    "hop_cast" => {
                        let [Expr::Value(v), x] = args[..] else {
                            return None;
                        };
                        let ast::Value::Number(n, false) = &v.value else {
                            return None;
                        };
                        let i: usize = n.parse().ok()?;
                        let to = self.conversions.get(i)?.to;
                        (Node::Cast(i, Box::new(self.node(x)?.0)), Some(kind_of(to)))
                    }
                    "hop_text" => {
                        let [x, scale] = args[..] else {
                            return None;
                        };
                        (
                            Node::TextOf(signed(scale)?, Box::new(self.node(x)?.0)),
                            Some(Kind::Text),
                        )
                    }
                    "hop_dec_of" | "hop_float" => {
                        let [x] = args[..] else {
                            return None;
                        };
                        let x = Box::new(self.node(x)?.0);
                        if name == "hop_float" {
                            (Node::Float(x), Some(Kind::Real))
                        } else {
                            (Node::DecOf(x), Some(Kind::Blob))
                        }
                    }
                    _ => return None,
                }
            }
            // Written by the compiler for whole numbers and text.
            Expr::Cast {
                kind: ast::CastKind::Cast,
                expr,
                data_type: ast::DataType::Text,
                format: None,
                ..
            } => {
                let (x, k) = self.node(expr)?;
                if !matches!(k, None | Some(Kind::Text | Kind::Int)) {
                    return None;
                }
                let empty = Node::Lit(Sql::Text(String::new()));
                (Node::Concat(Box::new(x), Box::new(empty)), Some(Kind::Text))
            }
            Expr::Case {
                operand: None,
                conditions,
                else_result,
                ..
            } => {
                let mut kind = None;
                let mut one = |(node, k): (Node, Option<Kind>)| {
                    if k.is_some() && kind.is_some() && k != kind {
                        return None;
                    }
                    kind = kind.or(k);
                    Some(node)
                };
                let arms = conditions
                    .iter()
                    .map(|w| {
                        let (c, k) = self.node(&w.condition)?;
                        Some((*truth(c, k)?, one(self.node(&w.result)?)?))
                    })
                    .collect::<Option<Vec<_>>>()?;
                let other = match else_result {
                    Some(e) => Some(Box::new(one(self.node(e)?)?)),
                    None => None,
                };
                (Node::Case(arms, other), kind)
            }
            Expr::Like {
                negated,
                any: false,
                expr,
                pattern: p,
                escape_char,
            } => {
                let (x, k) = self.node(expr)?;
                let Expr::Value(v) = &**p else {
                    return None;
                };
                let ast::Value::SingleQuotedString(p) = &v.value else {
                    return None;
                };
                if !matches!(k, None | Some(Kind::Text | Kind::Int)) || p.len() > MAX_PATTERN {
                    return None;
                }
                let escape = match escape_char.as_deref() {
                    None => None,
                    Some(Expr::Value(v)) => match &v.value {
                        ast::Value::SingleQuotedString(e) => {
                            let mut c = e.chars();
                            match (c.next(), c.next()) {
                                (Some(c), None) if !matches!(c, '%' | '_' | '\0') => Some(c),
                                _ => return None,
                            }
                        }
                        _ => return None,
                    },
                    Some(_) => return None,
                };
                let node = Node::Like(Box::new(x), self::pattern(p, escape)?);
                let node = if *negated {
                    Node::Not(Box::new(node))
                } else {
                    node
                };
                (node, Some(Kind::Int))
            }
            Expr::BinaryOp { left, op, right } => {
                let (a, ka) = self.node(left)?;
                let (b, kb) = self.node(right)?;
                combined(op, a, ka, b, kb)?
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

    /// A `HAVING` condition, whose aggregates and grouping expressions are
    /// added to `read`.
    fn having(
        &self,
        e: &Expr,
        group: &[Node],
        read: &mut Vec<Item>,
    ) -> Option<(Node, Option<Kind>)> {
        let mut side = |e: &Expr| self.having(e, group, read);
        Some(match e {
            Expr::Nested(x) => side(x)?,
            Expr::Value(_) => self.node(e)?,
            // A decimal written in the query.
            Expr::Function(f) if f.name.to_string() == "hop_dec" => self.node(e)?,
            Expr::BinaryOp { left, op, right } => {
                let (a, ka) = side(left)?;
                let (b, kb) = side(right)?;
                combined(op, a, ka, b, kb)?
            }
            Expr::UnaryOp {
                op: UnaryOperator::Not,
                expr,
            } => {
                let (a, k) = side(expr)?;
                (Node::Not(truth(a, k)?), Some(Kind::Int))
            }
            Expr::IsNull(x) | Expr::IsNotNull(x) => {
                let negated = matches!(e, Expr::IsNotNull(_));
                (Node::IsNull(negated, Box::new(side(x)?.0)), Some(Kind::Int))
            }
            _ => {
                let item = self.aggregate(e, group)?;
                let kind = match &item {
                    Item::Agg(Aggregate::CountRows | Aggregate::Count, _) => Some(Kind::Int),
                    Item::Agg(Aggregate::Min | Aggregate::Max, Some(Node::Col(i))) => {
                        Some(kind_of(self.columns[*i].2))
                    }
                    // A sum is a whole number or a decimal, as what it adds.
                    Item::Agg(Aggregate::Sum, Some(Node::Col(i))) => match self.columns[*i].2 {
                        DataType::Integer => Some(Kind::Int),
                        DataType::Decimal { .. } => Some(Kind::Blob),
                        _ => return None,
                    },
                    Item::Agg(Aggregate::Avg, _) => Some(Kind::Blob),
                    Item::Key(i) => match &group[*i] {
                        Node::Col(c) => Some(kind_of(self.columns[*c].2)),
                        _ => return None,
                    },
                    _ => return None,
                };
                read.push(item);
                (Node::Group(read.len() - 1), kind)
            }
        })
    }

    fn key(&self, e: &Expr, group: &[Node]) -> Option<Item> {
        let node = self.node(e)?.0;
        group.iter().position(|g| *g == node).map(Item::Key)
    }
}

/// `a op b`, for the operators that are read.
fn combined(
    op: &Bin,
    a: Node,
    ka: Option<Kind>,
    b: Node,
    kb: Option<Kind>,
) -> Option<(Node, Option<Kind>)> {
    let cmp = match op {
        Bin::And => return Some((Node::And(truth(a, ka)?, truth(b, kb)?), Some(Kind::Int))),
        Bin::Or => return Some((Node::Or(truth(a, ka)?, truth(b, kb)?), Some(Kind::Int))),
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
    Some((Node::Cmp(cmp, Box::new(a), Box::new(b)), Some(Kind::Int)))
}

/// A whole number, which may be below zero.
fn signed(e: &Expr) -> Option<i64> {
    match e {
        Expr::Nested(x) => signed(x),
        Expr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        } => signed(expr).map(|n| -n),
        e => number(e).and_then(|n| i64::try_from(n).ok()),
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

/// Whether `n` has a calculation or conversion, which can fail.
fn has_calc(n: &Node) -> bool {
    matches!(n, Node::Calc(..) | Node::Cast(..) | Node::TextOf(..))
        || children(n).into_iter().any(has_calc)
}

/// The nodes `n` is made of.
fn children(n: &Node) -> Vec<&Node> {
    match n {
        Node::Col(_) | Node::Lit(_) | Node::Group(_) => Vec::new(),
        Node::Calc(_, args) => args.iter().collect(),
        Node::Cmp(_, a, b) | Node::And(a, b) | Node::Or(a, b) | Node::Concat(a, b) => {
            vec![a, b]
        }
        Node::Not(a)
        | Node::IsNull(_, a)
        | Node::Like(a, _)
        | Node::Cast(_, a)
        | Node::TextOf(_, a)
        | Node::DecOf(a)
        | Node::Float(a) => vec![a],
        Node::Case(arms, other) => arms
            .iter()
            .flat_map(|(c, v)| [c, v])
            .chain(other.as_deref())
            .collect(),
    }
}

/// The name and alias of a table `tN AS rM`: `(N, rM)`.
fn table(t: &TableFactor) -> Option<(usize, String)> {
    let TableFactor::Table {
        name,
        alias: Some(alias),
        args: None,
        ..
    } = t
    else {
        return None;
    };
    let n = name.to_string().strip_prefix('t')?.parse().ok()?;
    Some((n, alias.name.value.clone()))
}

/// The columns named by the equalities of `ON`, as pairs.
fn equalities<'a>(e: &'a Expr, out: &mut Vec<[&'a [ast::Ident]; 2]>) -> Option<()> {
    match e {
        Expr::Nested(x) => equalities(x, out),
        Expr::BinaryOp {
            left,
            op: Bin::And,
            right,
        } => {
            equalities(left, out)?;
            equalities(right, out)
        }
        Expr::BinaryOp {
            left,
            op: Bin::Eq,
            right,
        } => {
            let (Expr::CompoundIdentifier(a), Expr::CompoundIdentifier(b)) = (&**left, &**right)
            else {
                return None;
            };
            out.push([a, b]);
            Some(())
        }
        _ => None,
    }
}

/// The columns of a row and, for a join of two tables, how its rows are made.
type Source = (Vec<(String, String, DataType)>, Option<Join>);

/// The one table, or join of two, that the query reads. `used` has the
/// columns loaded of each table.
fn source(from: &ast::TableWithJoins, used: &[Vec<(String, DataType)>]) -> Option<Source> {
    let of = |n: usize, alias: &str| -> Option<Vec<(String, String, DataType)>> {
        Some(
            used.get(n)?
                .iter()
                .map(|(name, ty)| (alias.to_string(), name.clone(), *ty))
                .collect(),
        )
    };
    let from = match &from.relation {
        TableFactor::NestedJoin {
            table_with_joins,
            alias: None,
        } if from.joins.is_empty() => table_with_joins,
        _ => from,
    };
    let (outer, a) = table(&from.relation)?;
    let [j] = &from.joins[..] else {
        if !from.joins.is_empty() || outer != 0 || used.len() != 1 {
            return None;
        }
        return Some((of(outer, &a)?, None));
    };
    let (inner, b) = table(&j.relation)?;
    let (on, left) = match &j.join_operator {
        ast::JoinOperator::Join(on) | ast::JoinOperator::Inner(on) => (on, false),
        ast::JoinOperator::Left(on) | ast::JoinOperator::LeftOuter(on) => (on, true),
        _ => return None,
    };
    let ast::JoinConstraint::On(on) = on else {
        return None;
    };
    let (mut columns, second) = (of(outer, &a)?, of(inner, &b)?);
    let widths = (columns.len(), second.len());
    let mut pairs = Vec::new();
    equalities(on, &mut pairs)?;
    let mut keys = Vec::new();
    let mut index = Vec::new();
    for pair in pairs {
        let find = |of: &[(String, String, DataType)], c: &[ast::Ident]| {
            let [t, name] = c else { return None };
            of.iter().position(|x| x.0 == t.value && x.1 == name.value)
        };
        let [x, y] = pair;
        let (i, k) = match (find(&columns, x), find(&second, y)) {
            (Some(i), Some(k)) => (i, k),
            _ => (find(&columns, y)?, find(&second, x)?),
        };
        if kind_of(columns[i].2) != kind_of(second[k].2) {
            return None;
        }
        keys.push((i, k));
        index.push(second[k].1.clone());
    }
    columns.extend(second);
    let join = Join {
        outer,
        inner,
        left,
        keys,
        widths,
        index,
    };
    Some((columns, Some(join)))
}

impl Plan {
    /// A plan for the compiled query `sql`, if it is one of the simple
    /// shapes. Call inside [`super::with_stack`].
    pub(super) fn read(
        sql: &str,
        calcs: &[Calc],
        conversions: &[Conversion],
        used: &[Vec<(String, DataType)>],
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
        if !s.named_window.is_empty() {
            return None;
        }
        let distinct = match &s.distinct {
            None | Some(ast::Distinct::All) => false,
            Some(ast::Distinct::Distinct) => true,
            Some(_) => return None,
        };
        if window::reads_window(&s) {
            let order = read_order(order_by.as_ref(), out.len())?;
            let (limit, offset) = read_limit(limit_clause.as_ref())?;
            return window::read(&s, order, limit, offset, calcs, conversions, used, names);
        }
        let (columns, join) = source(from, used)?;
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

        let having = match &s.having {
            Some(h) if grouped => {
                let mut inputs = Vec::new();
                let (node, kind) = read.having(h, &group, &mut inputs)?;
                let node = *truth(node, kind)?;
                let fine = inputs.iter().all(|i| match i {
                    Item::Agg(_, Some(n)) => in_order(n),
                    _ => true,
                });
                if !fine || !in_order(&node) {
                    return None;
                }
                Some((node, inputs))
            }
            Some(_) => return None,
            None => None,
        };

        let order = read_order(order_by.as_ref(), out.len())?;
        let (limit, offset) = read_limit(limit_clause.as_ref())?;
        // SQLite leaves the columns of some rows uncalculated; an error in
        // one of them must not appear.
        let calculated = items
            .iter()
            .any(|i| matches!(i, Item::Scalar(n) if has_calc(n)));
        if calculated && (offset > 0 || (limit.is_some() && !order.is_empty())) {
            return None;
        }
        // Where SQLite applies the conditions of a join is its own choice.
        if join.is_some() && filter.as_ref().is_some_and(has_calc) {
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
        // A join has its rows only once both tables are read.
        let early = join.is_none()
            && filter
                .as_ref()
                .is_none_or(|f| !on_places(f, calcs, conversions));
        let same = items
            .iter()
            .enumerate()
            .map(|(i, item)| match item {
                Item::Scalar(n) if has_calc(n) => {
                    items[..i].iter().zip(&out).position(|(x, ty)| {
                        *ty == out[i] && matches!(x, Item::Scalar(m) if alike(m, n, calcs))
                    })
                }
                _ => None,
            })
            .collect();
        Some(Plan {
            same,
            filter,
            early,
            items,
            group: grouped.then_some(group),
            distinct,
            order,
            limit,
            offset,
            calcs: calcs.to_vec(),
            conversions: conversions.to_vec(),
            having,
            window: None,
            columns: columns.iter().map(|c| c.2).collect(),
            join,
            names,
            out,
        })
    }
}

/// `ORDER BY` of the compiled query: columns of the result, by number.
fn read_order(order_by: Option<&ast::OrderBy>, columns: usize) -> Option<Vec<Key>> {
    let mut order = Vec::new();
    let Some(o) = order_by else {
        return Some(order);
    };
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
        if o.with_fill.is_some() || o.options.nulls_first.is_some_and(|first| first == desc) {
            return None;
        }
        if index >= columns {
            return None;
        }
        order.push(Key {
            index,
            desc,
            ignore_case: false,
        });
    }
    Some(order)
}

/// `LIMIT` and `OFFSET`.
fn read_limit(limit_clause: Option<&LimitClause>) -> Option<(Option<u64>, u64)> {
    Some(match limit_clause {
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
    })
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
        _ => children(n).into_iter().all(in_order),
    }
}

/// Why a compiled query has no [`Plan`], in words of the query.
pub(super) fn why_not(sql: &str) -> &'static str {
    // Text in quotes is a value, not part of the query.
    let text: String = sql.split('\'').step_by(2).collect::<Vec<_>>().join("''");
    let has = |w: &str| text.contains(w);
    if text.starts_with("WITH ") {
        "WITH"
    } else if has(" UNION ") || has(" INTERSECT ") || has(" EXCEPT ") {
        "UNION, INTERSECT or EXCEPT"
    } else if has(" OVER (") {
        "a window function"
    } else if has("(SELECT ") {
        "a subquery"
    } else if has(" HAVING ") {
        "this HAVING"
    } else if has(" LIMIT ") && has("hop_calc(") {
        "calculated columns with LIMIT and ORDER BY or OFFSET"
    } else if has(" JOIN ") {
        "a join other than JOIN or LEFT JOIN on equal columns, without calculations in WHERE"
    } else {
        "an operator, function or combination only SQLite runs"
    }
}

/// Whether what `n` gives depends on the places of the decimals of all rows.
fn on_places(n: &Node, calcs: &[Calc], conversions: &[Conversion]) -> bool {
    let decimal = |t: &DataType| matches!(t, DataType::Decimal { .. });
    let own = match n {
        Node::Calc(i, _) => calcs[*i].args.iter().any(decimal),
        Node::Cast(i, _) => decimal(&conversions[*i].from),
        Node::TextOf(scale, _) => *scale >= 0,
        _ => false,
    };
    own || children(n)
        .into_iter()
        .any(|n| on_places(n, calcs, conversions))
}

/// Whether two nodes give the same value for every row, and the same error.
fn alike(a: &Node, b: &Node, calcs: &[Calc]) -> bool {
    match (a, b) {
        (Node::Calc(i, x), Node::Calc(k, y)) => {
            let (c, d) = (&calcs[*i], &calcs[*k]);
            c.label == d.label
                && c.args == d.args
                // The names in the expression are numbered; what they stand
                // for is what has to match.
                && c.names.iter().map(|n| &n.1).eq(d.names.iter().map(|n| &n.1))
                && c.ty == d.ty
                && x.len() == y.len()
                && x.iter().zip(y).all(|(x, y)| alike(x, y, calcs))
        }
        _ => a == b,
    }
}

/// Text or a whole number as SQLite writes it in `||`.
fn written(v: Sql) -> Option<String> {
    match v {
        Sql::Text(t) => Some(t),
        Sql::Integer(i) => Some(i.to_string()),
        _ => None,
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
    /// Rows that are looked up by position.
    rows: Vec<Row>,
    /// Other rows, as the bytes they would have in a temporary file: this
    /// takes far less memory, so that fewer rows go to one.
    chunks: Vec<Vec<u8>>,
    /// Where each row of `chunks` ends, chunk by chunk.
    ends: Vec<Vec<usize>>,
    size: usize,
    runs: Vec<Run>,
}

/// Bytes of packed rows allocated at a time.
const CHUNK: usize = 1 << 20;

impl Kept {
    /// `by_position`: the row is looked up later, and so kept as it is.
    fn push(&mut self, row: Row, budget: usize, by_position: bool) -> Result<(), DataError> {
        if by_position {
            self.size += row_size(&row);
            self.rows.push(row);
        } else {
            if self.chunks.last().is_none_or(|c| c.len() >= CHUNK) {
                self.chunks.push(Vec::with_capacity(CHUNK));
                self.ends.push(Vec::new());
            }
            let (Some(chunk), Some(ends)) = (self.chunks.last_mut(), self.ends.last_mut()) else {
                return Err(err("the rows could not be kept"));
            };
            let from = chunk.len();
            crate::spill::encode(&row, chunk);
            self.size += chunk.len() - from + std::mem::size_of::<usize>();
            ends.push(chunk.len());
        }
        if self.size > budget {
            let run = if by_position {
                Run::write(&std::env::temp_dir(), "sql", self.rows.drain(..))?
            } else {
                let run = Run::write_encoded(&std::env::temp_dir(), "sql", self.packed_bytes())?;
                self.chunks.clear();
                self.ends.clear();
                run
            };
            self.runs.push(run);
            self.size = 0;
        }
        Ok(())
    }

    fn packed_bytes(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks
            .iter()
            .zip(&self.ends)
            .flat_map(|(chunk, ends)| {
                let mut from = 0;
                ends.iter().map(move |&end| {
                    let row = &chunk[from..end];
                    from = end;
                    row
                })
            })
    }

    /// The rows in the order they came.
    pub(super) fn iter(&self) -> impl Iterator<Item = Result<Cow<'_, Row>, DataError>> {
        let mut runs = self.runs.iter();
        let mut reader: Option<RunReader<'_>> = None;
        let spilled = std::iter::from_fn(move || {
            loop {
                if let Some(r) = &mut reader {
                    match r.next_row() {
                        Ok(Some(row)) => return Some(Ok(Cow::Owned(row))),
                        Ok(None) => reader = None,
                        Err(e) => return Some(Err(e)),
                    }
                }
                match runs.next()?.reader() {
                    Ok(r) => reader = Some(r),
                    Err(e) => return Some(Err(e)),
                }
            }
        });
        let packed = self.packed_bytes().map(|bytes| {
            crate::spill::decode(bytes)
                .map(Cow::Owned)
                .ok_or_else(|| err("unreadable kept row"))
        });
        spilled
            .chain(packed)
            .chain(self.rows.iter().map(|r| Ok(Cow::Borrowed(r))))
    }
}

/// The values of a kept row.
fn values_of(row: Result<Cow<'_, Row>, DataError>) -> Result<Cow<'_, [Value]>, DataError> {
    Ok(match row? {
        Cow::Borrowed(r) => Cow::Borrowed(&r.values[..]),
        Cow::Owned(r) => Cow::Owned(r.values),
    })
}

/// The joined rows of one row, or why there are none.
enum Either<A, B> {
    One(A),
    Many(B),
}

impl<T, A: Iterator<Item = T>, B: Iterator<Item = T>> Iterator for Either<A, B> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        match self {
            Either::One(a) => a.next(),
            Either::Many(b) => b.next(),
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

/// Where the rows of the second table of a join are, by their keys.
type Matches = HashMap<Vec<u8>, Vec<usize>>;

pub(super) struct Native {
    pub(super) plan: Plan,
    /// The rows of each table.
    pub(super) kept: [Kept; 2],
    matches: Option<Matches>,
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
    /// Whether the number of groups has been looked at.
    sampled: bool,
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
            kept: Default::default(),
            matches: None,
            places,
            memory,
            passed: 0,
            failed: false,
            sort: None,
            ready: None,
            sampled: false,
        }
    }

    /// `row`: the columns of a row; `group`: what `HAVING` reads of a group.
    fn eval(&self, n: &Node, row: &[Value], group: &[Sql]) -> Result<Sql, String> {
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
                    .map(|(ty, a)| {
                        let v = self.eval(a, row, group).map_err(at)?;
                        values::from_sql(ValueRef::from(&v), *ty, &self.places).map_err(at)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let v = c.expr.value(&args).map_err(at)?.into_owned();
                values::to_sql(v, c.ty).map_err(at)?
            }
            Node::Cmp(op, a, b) => {
                let a = self.eval(a, row, group)?;
                let b = self.eval(b, row, group)?;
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
            Node::And(a, b) => match self.truth(a, row, group)? {
                Some(false) => Sql::Integer(0),
                // SQLite does not read on under NULL in a condition.
                None if has_calc(b) => Sql::Null,
                x => match (x, self.truth(b, row, group)?) {
                    (_, Some(false)) => Sql::Integer(0),
                    (Some(true), Some(true)) => Sql::Integer(1),
                    _ => Sql::Null,
                },
            },
            Node::Or(a, b) => match self.truth(a, row, group)? {
                Some(true) => Sql::Integer(1),
                x => match (x, self.truth(b, row, group)?) {
                    (_, Some(true)) => Sql::Integer(1),
                    (Some(false), Some(false)) => Sql::Integer(0),
                    _ => Sql::Null,
                },
            },
            Node::Not(a) => match self.truth(a, row, group)? {
                Some(v) => Sql::Integer(i64::from(!v)),
                None => Sql::Null,
            },
            Node::IsNull(negated, a) => Sql::Integer(i64::from(
                matches!(self.eval(a, row, group)?, Sql::Null) != *negated,
            )),
            Node::Case(arms, other) => {
                for (when, then) in arms {
                    if self.truth(when, row, group)? == Some(true) {
                        return self.eval(then, row, group);
                    }
                }
                match other {
                    Some(n) => self.eval(n, row, group)?,
                    None => Sql::Null,
                }
            }
            Node::Like(a, tokens) => match self.eval(a, row, group)? {
                Sql::Text(t) => Sql::Integer(i64::from(like(&t, tokens))),
                Sql::Integer(i) => Sql::Integer(i64::from(like(&i.to_string(), tokens))),
                _ => Sql::Null,
            },
            Node::Concat(a, b) => {
                let a = self.eval(a, row, group)?;
                let b = self.eval(b, row, group)?;
                match (written(a), written(b)) {
                    (Some(mut a), Some(b)) => {
                        a.push_str(&b);
                        Sql::Text(a)
                    }
                    _ => Sql::Null,
                }
            }
            Node::Cast(i, a) => {
                let c = &self.plan.conversions[*i];
                let v = self.eval(a, row, group)?;
                let v = values::from_sql(ValueRef::from(&v), c.from, &self.places)
                    .and_then(|v| crate::transform::cast(&v, c.to))
                    .and_then(|v| values::to_sql(v, c.to));
                match v {
                    Err(_) if c.lenient => Sql::Null,
                    v => v.map_err(|e| format!("{}: {e}", c.label))?,
                }
            }
            Node::TextOf(scale, a) => {
                let v = self.eval(a, row, group)?;
                values::as_text(ValueRef::from(&v), *scale, &self.places)?
                    .map_or(Sql::Null, Sql::Text)
            }
            Node::DecOf(a) => match self.eval(a, row, group)? {
                Sql::Integer(i) => Sql::Blob(values::encode(&i.to_string())?),
                v => v,
            },
            Node::Float(a) => match self.eval(a, row, group)? {
                Sql::Blob(b) => {
                    let d = values::decode(&b)?;
                    Sql::Real(d.parse().map_err(|_| format!("`{d}` is not a number"))?)
                }
                Sql::Integer(i) => Sql::Real(i as f64),
                v => v,
            },
            Node::Group(i) => group[*i].clone(),
        })
    }

    fn truth(&self, n: &Node, row: &[Value], group: &[Sql]) -> Result<Option<bool>, String> {
        Ok(match self.eval(n, row, group)? {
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
        let v = self.eval(n, row, &[])?;
        values::from_sql(ValueRef::from(&v), ty, &self.places)
    }

    /// Whether the row passes. A row with NULL for the condition does not.
    fn passes(&self, row: &[Value]) -> Result<bool, DataError> {
        match &self.plan.filter {
            Some(f) => Ok(self.truth(f, row, &[]).map_err(err)? == Some(true)),
            None => Ok(true),
        }
    }

    /// Rows after these cannot be part of the result, nor give an error.
    fn enough(&self) -> Option<u64> {
        let p = &self.plan;
        let whole = p.join.is_some() || p.group.is_some() || p.distinct || p.window.is_some();
        (!whole && p.order.is_empty())
            .then(|| p.limit.map(|l| l.saturating_add(p.offset)))
            .flatten()
    }

    /// Takes one row of the input: its columns are those loaded, checked to
    /// be values SQLite can hold.
    pub(super) fn add(&mut self, side: usize, row: Row) -> Result<(), DataError> {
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
        // The first table of a join is read through once: less of it is
        // held, so that a join takes little more memory than SQLite would.
        let outer = self.plan.join.as_ref().is_some_and(|j| j.outer == side);
        let budget = self.memory / if outer { 8 } else { 2 };
        // A join looks up the rows of its second table by position.
        let by_position = self.plan.join.as_ref().is_some_and(|j| j.inner == side);
        self.kept[side].push(row, budget, by_position)
    }

    /// Whether, going by the first rows, there are so many groups that the
    /// query is better SQLite's from here on: it would not fit in memory, and
    /// rows handed over later are rows loaded twice. Looks once.
    pub(super) fn gives_up(&mut self) -> Result<bool, DataError> {
        let Some(group) = &self.plan.group else {
            return Ok(false);
        };
        if self.sampled || self.passed < SAMPLE || group.is_empty() || self.plan.join.is_some() {
            return Ok(false);
        }
        self.sampled = true;
        let mut keys = HashSet::new();
        let mut read = 0;
        for row in self.kept[0].iter() {
            let row = row?;
            // A key that cannot be calculated is SQLite's to report.
            let values: Result<Vec<_>, _> = group
                .iter()
                .map(|n| self.eval(n, &row.values, &[]))
                .collect();
            let Ok(values) = values else {
                return Ok(true);
            };
            keys.insert(key_bytes(&values));
            read += 1;
        }
        Ok(keys.len() * 2 > read)
    }

    /// The key of a row, or `None` for one with NULL in it, which matches
    /// nothing.
    fn join_key(
        &self,
        row: &[Value],
        columns: impl Iterator<Item = usize>,
        first: usize,
    ) -> Result<Option<Vec<u8>>, DataError> {
        let values = columns
            .map(|i| values::to_sql(row[i].clone(), self.plan.columns[first + i]))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let null = values.iter().any(|v| matches!(v, Sql::Null));
        Ok((!null).then(|| key_bytes(&values)))
    }

    /// Reads the second table of a join into memory.
    fn match_rows(&mut self) -> Result<(), Failure> {
        let Some(join) = &self.plan.join else {
            return Ok(());
        };
        let kept = &self.kept[join.inner];
        if !kept.runs.is_empty() {
            return Err(Failure::Left);
        }
        let mut at: HashMap<Vec<u8>, Vec<usize>> = HashMap::new();
        for (n, row) in kept.rows.iter().enumerate() {
            let keys = join.keys.iter().map(|k| k.1);
            if let Some(key) = self.join_key(&row.values, keys, join.widths.0)? {
                at.entry(key).or_default().push(n);
            }
        }
        self.matches = Some(at);
        Ok(())
    }

    /// The rows the query reads: those of the one table, or the joined ones.
    fn source(&self) -> Box<dyn Iterator<Item = Result<Cow<'_, [Value]>, DataError>> + '_> {
        let (Some(join), Some(matches)) = (&self.plan.join, &self.matches) else {
            return Box::new(self.kept[0].iter().map(values_of));
        };
        Box::new(self.kept[join.outer].iter().flat_map(move |row| {
            let row = row.and_then(|row| {
                let keys = join.keys.iter().map(|k| k.0);
                Ok((self.join_key(&row.values, keys, 0)?, row))
            });
            let (key, row) = match row {
                Ok(x) => x,
                Err(e) => return Either::One(std::iter::once(Err(e))),
            };
            let found = key
                .and_then(|k| matches.get(&k))
                .map_or(&[][..], Vec::as_slice);
            // A LEFT JOIN keeps a row without a match, with NULLs.
            let unmatched = found.is_empty() && join.left;
            let width = join.widths;
            let joined = found
                .iter()
                .map(|&i| Some(&self.kept[join.inner].rows[i]))
                .chain(unmatched.then_some(None))
                .map(move |other| {
                    let mut values = Vec::with_capacity(width.0 + width.1);
                    values.extend_from_slice(&row.values);
                    match other {
                        Some(o) => values.extend_from_slice(&o.values),
                        None => values.resize(width.0 + width.1, Value::Null),
                    }
                    Ok(Cow::Owned(values))
                })
                .collect::<Vec<_>>();
            Either::Many(joined.into_iter())
        }))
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
        self.source().filter_map(move |row| {
            n += 1;
            if n.is_multiple_of(4096) && stop.iter().any(|s| s.load(Memory::Relaxed)) {
                return Some(Err(err(crate::runner::CANCELLED)));
            }
            let row = match row {
                Ok(row) => row,
                Err(e) => return Some(Err(e)),
            };
            if !filtered {
                match self.passes(&row) {
                    Ok(true) => {}
                    Ok(false) => return None,
                    Err(e) => return Some(Err(e)),
                }
            }
            Some(self.project(&row))
        })
    }

    /// The values of one row of the result of a query without groups.
    fn project(&self, row: &[Value]) -> Result<Vec<Value>, DataError> {
        let p = &self.plan;
        let mut values: Vec<Value> = Vec::with_capacity(p.items.len());
        for (i, (item, ty)) in p.items.iter().zip(&p.out).enumerate() {
            let value = match (item, p.same[i]) {
                (_, Some(same)) => values[same].clone(),
                (Item::Scalar(n), None) => self.value(n, row, *ty).map_err(err)?,
                _ => return Err(err("not a grouped query")),
            };
            values.push(value);
        }
        Ok(values)
    }

    /// Does what can leave the query to SQLite, or fail before any row is
    /// given; [`Native::rows`] gives the result.
    pub(super) fn prepare(&mut self, stop: &[Arc<AtomicBool>]) -> Result<(), Failure> {
        let cancelled = || stop.iter().any(|s| s.load(Memory::Relaxed));
        self.match_rows()?;
        if self.plan.window.is_some() {
            self.sort = Some(self.windowed(stop)?);
        } else if self.plan.group.is_some() || self.plan.distinct {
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
            let mut sort = Sort::new(keys, Some(self.memory / 2)).packed();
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
        let inputs = self.plan.having.as_ref().map_or(&[][..], |h| &h.1);
        let aggregates: Vec<(Aggregate, Option<&Node>)> = self
            .plan
            .items
            .iter()
            .chain(inputs)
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
        for row in self.source() {
            let row = row?;
            let row = &row[..];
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
                    .map(|n| self.eval(n, row, &[]))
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
                    Some(n) => self.eval(n, row, &[]).map_err(err)?,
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
            let mut next = |item: &Item| -> Result<Sql, String> {
                Ok(match item {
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
                })
            };
            let values = self
                .plan
                .items
                .iter()
                .map(&mut next)
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            if let Some((having, inputs)) = &self.plan.having {
                let read = inputs
                    .iter()
                    .map(&mut next)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                if self.truth(having, &[], &read).map_err(err)? != Some(true) {
                    continue;
                }
            }
            let values = values
                .iter()
                .zip(&self.plan.out)
                .map(|(v, ty)| values::from_sql(ValueRef::from(v), *ty, &self.places))
                .collect::<Result<Vec<_>, String>>()
                .map_err(err)?;
            result.push(Row { row: 0, values });
        }
        Ok(result)
    }
}
