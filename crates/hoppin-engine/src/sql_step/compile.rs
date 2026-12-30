//! From the query as written to the query SQLite runs.
//!
//! The query is rewritten rather than passed on, for three reasons: the
//! columns it gives must be known before any row arrives; decimals must not
//! be calculated with as floats (see [`super::values`]); and what SQLite
//! would do silently (compare text with a number, take a column of any row
//! of a group) is an error here. Tables and columns get plain names (`r0.c1`)
//! on the way, so any name works.

use std::collections::BTreeSet;

use hoppin_core::data::{DataType, Schema, Value};
use sqlparser::ast::{
    self, BinaryOperator as Bin, Expr, FunctionArg, FunctionArgExpr, FunctionArgumentClause,
    FunctionArguments, GroupByExpr, JoinConstraint, JoinOperator, LimitClause, ObjectName,
    OrderByExpr, OrderByKind, OrderBySort, Query, Select, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, SetOperator, SetQuantifier, TableFactor,
    UnaryOperator, Value as Lit,
};

use super::values::{self, Calc, Conversion};
use crate::definition::parse_type;
use crate::suggest::closest;
use crate::transform::cast;
use crate::user_functions::Functions;

type Res<T> = Result<T, String>;

/// How deeply expressions and queries may be nested.
const MAX_DEPTH: usize = 60;

const AGGREGATES: &[&str] = &[
    "count",
    "sum",
    "avg",
    "min",
    "max",
    "group_concat",
    "string_agg",
    "listagg",
];

/// Functions that only make sense with `OVER (...)`.
const RANKING: &[&str] = &[
    "row_number",
    "rank",
    "dense_rank",
    "percent_rank",
    "cume_dist",
    "ntile",
    "lag",
    "lead",
    "first_value",
    "last_value",
    "nth_value",
];

const OTHERS: &[&str] = &["instr", "position", "strpos", "greatest", "least"];

fn own_functions() -> impl Iterator<Item = &'static str> {
    AGGREGATES.iter().chain(RANKING).chain(OTHERS).copied()
}

/// Whether SQL has a function of that name that expressions elsewhere lack.
pub(crate) fn is_sql_function(name: &str) -> bool {
    own_functions().any(|f| f.eq_ignore_ascii_case(name))
}

/// A table the query can read.
pub(super) struct Table<'a> {
    pub names: Vec<String>,
    pub schema: &'a Schema,
}

pub(super) struct Compiled {
    pub sql: String,
    pub columns: Vec<(String, DataType)>,
    pub calcs: Vec<Calc>,
    pub conversions: Vec<Conversion>,
    /// Columns read, per table.
    pub used: Vec<BTreeSet<usize>>,
    /// Text columns read as numbers: table and column.
    pub numbers: BTreeSet<(usize, usize)>,
    /// Whether a value changes from one calculation to the next.
    pub volatile: bool,
}

pub(super) fn compile(q: &Query, tables: &[Table], functions: &Functions) -> Res<Compiled> {
    let mut c = Compiler {
        tables,
        functions,
        ctes: Vec::new(),
        levels: Vec::new(),
        calcs: Vec::new(),
        conversions: Vec::new(),
        used: vec![BTreeSet::new(); tables.len()],
        numbers: BTreeSet::new(),
        next: 0,
        depth: 0,
        volatile: 0,
    };
    let out = c.query(q)?;
    let mut columns: Vec<(String, DataType)> = Vec::new();
    for (name, ty) in out.columns {
        if columns.iter().any(|(n, _)| *n == name) {
            return Err(format!(
                "the result has two columns called `{name}`; give one of them another name with AS"
            ));
        }
        columns.push((name, ty.unwrap_or(DataType::String)));
    }
    Ok(Compiled {
        sql: out.sql,
        columns,
        calcs: c.calcs,
        conversions: c.conversions,
        used: c.used,
        numbers: c.numbers,
        volatile: c.volatile > 0,
    })
}

/// `None`: only NULL so far.
type Ty = Option<DataType>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Text,
    Boolean,
    Date,
}

fn kind(t: DataType) -> Kind {
    match t {
        DataType::Integer | DataType::Decimal { .. } | DataType::Float => Kind::Number,
        DataType::String => Kind::Text,
        DataType::Boolean => Kind::Boolean,
        DataType::Date | DataType::Timestamp => Kind::Date,
    }
}

fn kind_name(t: DataType) -> &'static str {
    match kind(t) {
        Kind::Number => "a number",
        Kind::Text => "text",
        Kind::Boolean => "true or false",
        Kind::Date => "a date",
    }
}

/// How tightly the outermost operator of an expression text binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bind {
    Sum,
    Product,
    Whole,
}

/// The arguments of a calculation.
type Args = Vec<Arg>;

#[derive(Debug, Clone)]
struct Arg {
    /// In the text of the calculation: `p1`.
    name: String,
    sql: String,
    ty: DataType,
    /// As written in the query.
    label: String,
}

#[derive(Debug, Clone)]
enum Code {
    /// SQL for SQLite.
    Sql(String),
    /// Text for [`crate::expr`], turned into one call when it is needed as
    /// SQL: a whole calculation is done in 28 digits, and only its result
    /// must fit in 15.
    Calc(String, Bind, Args),
    Lit(Value),
}

/// A compiled expression.
#[derive(Debug, Clone)]
struct Part {
    code: Code,
    ty: Ty,
    /// Columns read outside of an aggregate: the level of the query they
    /// belong to and their name.
    bare: Vec<(usize, String)>,
    aggregate: bool,
    window: bool,
    /// Calls `random()` or the like, so it may not be written twice.
    volatile: bool,
    label: String,
}

impl Part {
    fn sql(sql: String, ty: Ty, from: &[&Part]) -> Part {
        let mut p = Part {
            code: Code::Sql(sql),
            ty,
            bare: Vec::new(),
            aggregate: false,
            window: false,
            volatile: false,
            label: String::new(),
        };
        p.take(from);
        p
    }

    fn lit(v: Value) -> Part {
        let ty = v.data_type();
        Part {
            code: Code::Lit(v),
            ..Part::sql(String::new(), ty, &[])
        }
    }

    fn take(&mut self, from: &[&Part]) {
        for p in from {
            self.bare.extend(p.bare.iter().cloned());
            self.aggregate |= p.aggregate;
            self.window |= p.window;
            self.volatile |= p.volatile;
        }
    }

    /// The type to give a value that is only NULL.
    fn known(&self) -> DataType {
        self.ty.unwrap_or(DataType::String)
    }
}

struct Column {
    /// The name of its table in this query.
    table: String,
    name: String,
    sql: String,
    ty: Ty,
    /// The other half of a `USING` pair: found only with its table.
    hidden: bool,
    /// Table and column loaded, to load only what is read.
    source: Option<(usize, usize)>,
}

/// One SELECT being compiled.
#[derive(Default)]
struct Level {
    columns: Vec<Column>,
    /// Output names and what they stand for.
    aliases: Vec<(String, Expr)>,
    /// Aliases being compiled.
    open: Vec<String>,
    /// GROUP BY: each expression as written and, for a column, its SQL.
    group: Vec<(String, Option<String>)>,
    in_aggregate: bool,
    /// Columns that queries inside this one read of it.
    read_inside: Vec<String>,
}

/// A column of a table in FROM: name, SQL name, type, table and column
/// loaded.
type Found = (String, String, Ty, Option<(usize, usize)>);

struct Cte {
    name: String,
    sql_name: String,
    columns: Vec<(String, Ty)>,
}

struct Output {
    sql: String,
    columns: Vec<(String, Ty)>,
    /// One row at most, by its form.
    single: bool,
}

struct Compiler<'a> {
    tables: &'a [Table<'a>],
    functions: &'a Functions,
    ctes: Vec<Cte>,
    levels: Vec<Level>,
    calcs: Vec<Calc>,
    conversions: Vec<Conversion>,
    used: Vec<BTreeSet<usize>>,
    numbers: BTreeSet<(usize, usize)>,
    next: usize,
    depth: usize,
    /// Calculations so far whose value changes from call to call.
    volatile: usize,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn one_name(n: &ObjectName) -> Res<&ast::Ident> {
    match &n.0[..] {
        [one] => one
            .as_ident()
            .ok_or_else(|| format!("`{n}` is not a name the sql step understands")),
        _ => Err(format!(
            "`{n}`: tables have no schema or database name here, only the rows of the steps before"
        )),
    }
}

fn unsupported(what: impl std::fmt::Display) -> String {
    format!("{what} is not supported in the sql step")
}

fn list_of(names: impl Iterator<Item = String>) -> String {
    names.collect::<Vec<_>>().join(", ")
}

/// A whole number written in the query (LIMIT, frames, positions).
fn count(e: &Expr, what: &str) -> Res<u64> {
    if let Expr::Value(v) = e
        && let Lit::Number(n, _) = &v.value
        && let Ok(n) = n.parse::<u64>()
        && i64::try_from(n).is_ok()
    {
        return Ok(n);
    }
    Err(format!("{what} must be a whole number, not `{e}`"))
}

fn plain(mut e: &Expr) -> &Expr {
    while let Expr::Nested(inner) = e {
        e = inner;
    }
    e
}

fn text_literal(s: &str) -> Res<String> {
    if s.contains('\0') {
        return Err("text with a NUL character cannot be used in SQL".into());
    }
    Ok(format!("'{}'", s.replace('\'', "''")))
}

/// The type both of two numbers must have to be compared, if one is not a
/// whole number.
fn number_type(x: DataType, y: DataType) -> Option<DataType> {
    let float = |t| t == DataType::Float;
    let decimal = |t| matches!(t, DataType::Decimal { .. });
    if float(x) || float(y) {
        Some(DataType::Float)
    } else if decimal(x) {
        Some(x)
    } else if decimal(y) {
        Some(y)
    } else {
        None
    }
}

/// The one type of several values (CASE, UNION, coalesce).
fn unify(a: Ty, b: Ty) -> Res<Ty> {
    let (Some(x), Some(y)) = (a, b) else {
        return Ok(a.or(b));
    };
    if x == y {
        return Ok(a);
    }
    let scale = |t| match t {
        DataType::Decimal { scale, .. } => scale,
        _ => 0,
    };
    match (kind(x), kind(y)) {
        (Kind::Number, Kind::Number) if x == DataType::Float || y == DataType::Float => {
            Ok(Some(DataType::Float))
        }
        (Kind::Number, Kind::Number) => Ok(Some(DataType::Decimal {
            precision: 38,
            scale: scale(x).max(scale(y)),
        })),
        _ => Err(format!(
            "{x} and {y} in the same place; convert one of them with CAST(... AS ...)"
        )),
    }
}

impl Compiler<'_> {
    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        if self.depth >= MAX_DEPTH {
            return Err("the query is nested too deeply".into());
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn number(&mut self) -> usize {
        self.next += 1;
        self.next - 1
    }

    fn level(&mut self) -> &mut Level {
        self.levels.last_mut().expect("inside a SELECT")
    }

    // Queries

    fn query(&mut self, q: &Query) -> Res<Output> {
        self.deeper(|c| {
            let known = c.ctes.len();
            let r = c.query_inside(q);
            c.ctes.truncate(known);
            r
        })
    }

    fn query_inside(&mut self, q: &Query) -> Res<Output> {
        let Query {
            with,
            body,
            order_by,
            limit_clause,
            fetch,
            locks,
            for_clause,
            settings,
            format_clause,
            pipe_operators,
        } = q;
        if fetch.is_some() {
            return Err(format!("{}; use LIMIT", unsupported("FETCH")));
        }
        if !locks.is_empty()
            || for_clause.is_some()
            || settings.is_some()
            || format_clause.is_some()
            || !pipe_operators.is_empty()
        {
            return Err(unsupported("what follows the SELECT"));
        }
        let mut sql = String::new();
        if let Some(w) = with {
            if w.recursive {
                return Err(unsupported("WITH RECURSIVE"));
            }
            let mut parts = Vec::new();
            for t in &w.cte_tables {
                if self.ctes.iter().any(|c| same(&c.name, &t.alias.name.value)) {
                    return Err(format!("WITH defines `{}` twice", t.alias.name.value));
                }
                let before = self.volatile;
                let q = self.query(&t.query)?;
                let sql_name = format!("w{}", self.number());
                let keep = if self.volatile > before {
                    "MATERIALIZED "
                } else {
                    ""
                };
                parts.push(format!("{sql_name} AS {keep}({})", q.sql));
                self.ctes.push(Cte {
                    name: t.alias.name.value.clone(),
                    sql_name,
                    columns: renamed(q.columns, Some(&t.alias))?,
                });
            }
            sql = format!("WITH {} ", parts.join(", "));
        }
        let mut order: &[OrderByExpr] = &[];
        if let Some(o) = order_by {
            match &o.kind {
                OrderByKind::Expressions(e) if o.interpolate.is_none() => order = e,
                _ => return Err(unsupported("this ORDER BY")),
            }
        }
        let mut out = self.body(body, order)?;
        sql.push_str(&out.sql);
        match limit_clause {
            None => {}
            Some(LimitClause::LimitOffset {
                limit,
                offset,
                limit_by,
            }) => {
                if !limit_by.is_empty() {
                    return Err(unsupported("LIMIT ... BY"));
                }
                match limit {
                    Some(n) => sql += &format!(" LIMIT {}", count(n, "LIMIT")?),
                    None => sql += " LIMIT -1",
                }
                if let Some(o) = offset {
                    sql += &format!(" OFFSET {}", count(&o.value, "OFFSET")?);
                }
            }
            Some(LimitClause::OffsetCommaLimit { offset, limit }) => {
                sql += &format!(
                    " LIMIT {} OFFSET {}",
                    count(limit, "LIMIT")?,
                    count(offset, "OFFSET")?
                );
            }
        }
        out.sql = sql;
        Ok(out)
    }

    fn body(&mut self, b: &SetExpr, order: &[OrderByExpr]) -> Res<Output> {
        match b {
            SetExpr::Select(s) => {
                self.levels.push(Level::default());
                let r = self.select(s, order);
                self.levels.pop();
                r
            }
            SetExpr::Query(q) => {
                let inner = self.query(q)?;
                self.ordered(inner, order)
            }
            SetExpr::SetOperation {
                left,
                op,
                set_quantifier,
                right,
            } => {
                let word = match (op, set_quantifier) {
                    (SetOperator::Union, SetQuantifier::All) => "UNION ALL",
                    (SetOperator::Union, SetQuantifier::None | SetQuantifier::Distinct) => "UNION",
                    (SetOperator::Intersect, SetQuantifier::None | SetQuantifier::Distinct) => {
                        "INTERSECT"
                    }
                    (
                        SetOperator::Except | SetOperator::Minus,
                        SetQuantifier::None | SetQuantifier::Distinct,
                    ) => "EXCEPT",
                    _ => return Err(unsupported(format!("{op} {set_quantifier}"))),
                };
                let (l, r) = self.deeper(|c| Ok((c.body(left, &[])?, c.body(right, &[])?)))?;
                if l.columns.len() != r.columns.len() {
                    return Err(format!(
                        "{word}: the first SELECT gives {} columns, the second {}",
                        l.columns.len(),
                        r.columns.len()
                    ));
                }
                let left_types: Vec<Ty> = l.columns.iter().map(|c| c.1).collect();
                let right_types: Vec<Ty> = r.columns.iter().map(|c| c.1).collect();
                let columns = l
                    .columns
                    .into_iter()
                    .zip(r.columns)
                    .map(|((name, a), (_, b))| {
                        let ty =
                            unify(a, b).map_err(|e| format!("{word}: column `{name}`: {e}"))?;
                        Ok((name, ty))
                    })
                    .collect::<Res<Vec<_>>>()?;
                let l = self.widened(&l.sql, &left_types, &columns);
                let r = self.widened(&r.sql, &right_types, &columns);
                self.ordered(
                    Output {
                        sql: format!("{l} {word} {r}"),
                        columns,
                        single: false,
                    },
                    order,
                )
            }
            other => Err(format!(
                "{}; write SELECT",
                unsupported(format!("`{}`", short(&other.to_string())))
            )),
        }
    }

    /// One side of a UNION, its numbers kept as the result's are.
    fn widened(&mut self, sql: &str, from: &[Ty], to: &[(String, Ty)]) -> String {
        let columns: Vec<String> = from
            .iter()
            .zip(to)
            .enumerate()
            .map(|(i, (from, (_, to)))| match (from, to) {
                (Some(DataType::Integer | DataType::Boolean), Some(DataType::Decimal { .. })) => {
                    format!("hop_dec_of(o{i}) AS o{i}")
                }
                (Some(DataType::Decimal { .. }), Some(DataType::Float)) => {
                    format!("hop_float(o{i}) AS o{i}")
                }
                _ => format!("o{i}"),
            })
            .collect();
        format!("SELECT {} FROM ({sql})", columns.join(", "))
    }

    /// `ORDER BY` after a UNION or a query in brackets: output columns only.
    fn ordered(&mut self, mut out: Output, order: &[OrderByExpr]) -> Res<Output> {
        if order.is_empty() {
            return Ok(out);
        }
        let mut keys = Vec::new();
        for o in order {
            let i = match plain(&o.expr) {
                Expr::Identifier(n) => position(&out.columns, &n.value).ok_or_else(|| {
                    format!(
                        "ORDER BY `{}`: the result has no such column (columns: {})",
                        n.value,
                        list_of(out.columns.iter().map(|c| c.0.clone()))
                    )
                })?,
                e => self.ordinal(e, out.columns.len(), "ORDER BY")?.ok_or(
                    "ORDER BY after UNION, INTERSECT or EXCEPT takes the names of columns of \
                     the result",
                )?,
            };
            keys.push(format!("{}{}", i + 1, direction(o)?));
        }
        out.sql = format!("SELECT * FROM ({}) ORDER BY {}", out.sql, keys.join(", "));
        Ok(out)
    }

    /// `ORDER BY 2` or `GROUP BY 1`: the column at that position, from 0.
    fn ordinal(&self, e: &Expr, columns: usize, what: &str) -> Res<Option<usize>> {
        let Expr::Value(v) = plain(e) else {
            return Ok(None);
        };
        if !matches!(v.value, Lit::Number(..)) {
            return Err(format!("{what} {e}: this is a fixed value, not a column"));
        }
        match count(plain(e), what)? as usize {
            n if (1..=columns).contains(&n) => Ok(Some(n - 1)),
            n => Err(format!("{what} {n}: the result has {columns} columns")),
        }
    }

    fn select(&mut self, s: &Select, order: &[OrderByExpr]) -> Res<Output> {
        let Select {
            select_token: _,
            optimizer_hints: _,
            distinct,
            select_modifiers,
            top,
            top_before_distinct: _,
            projection,
            exclude,
            into,
            from,
            lateral_views,
            prewhere,
            selection,
            connect_by,
            group_by,
            cluster_by,
            distribute_by,
            sort_by,
            having,
            named_window,
            qualify,
            window_before_qualify: _,
            value_table_mode,
            flavor: _,
        } = s;
        for (there, what) in [
            (select_modifiers.is_some(), "a word after SELECT"),
            (top.is_some(), "TOP (use LIMIT)"),
            (exclude.is_some(), "EXCLUDE"),
            (into.is_some(), "SELECT INTO"),
            (!lateral_views.is_empty(), "LATERAL VIEW"),
            (prewhere.is_some(), "PREWHERE"),
            (!connect_by.is_empty(), "CONNECT BY"),
            (!cluster_by.is_empty(), "CLUSTER BY"),
            (!distribute_by.is_empty(), "DISTRIBUTE BY"),
            (!sort_by.is_empty(), "SORT BY"),
            (
                !named_window.is_empty(),
                "WINDOW (write the window in each OVER (...))",
            ),
            (
                qualify.is_some(),
                "QUALIFY (put the query in brackets and use WHERE outside)",
            ),
            (value_table_mode.is_some(), "SELECT AS"),
        ] {
            if there {
                return Err(unsupported(what));
            }
        }
        let distinct = match distinct {
            None | Some(ast::Distinct::All) => "",
            Some(ast::Distinct::Distinct) => "DISTINCT ",
            Some(ast::Distinct::On(_)) => return Err(unsupported("DISTINCT ON")),
        };
        let from = self.from(from)?;
        for item in projection {
            if let SelectItem::ExprWithAlias { expr, alias } = item {
                self.level()
                    .aliases
                    .push((alias.value.clone(), expr.clone()));
            }
        }
        let mut sql = String::new();
        if let Some(w) = selection {
            let p = self.condition(w, "WHERE")?;
            if p.aggregate {
                return Err(
                    "WHERE cannot use an aggregate such as sum(); use HAVING after GROUP BY".into(),
                );
            }
            sql += &format!(" WHERE {}", self.text(&p)?);
        }
        let mut group = Vec::new();
        let written = match group_by {
            GroupByExpr::Expressions(e, m) if m.is_empty() => &e[..],
            _ => return Err(unsupported("this form of GROUP BY")),
        };
        let mut keys = Vec::new();
        for e in written {
            let e = match self.ordinal(e, projection.len(), "GROUP BY")? {
                Some(i) => match &projection[i] {
                    SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => e,
                    other => return Err(format!("GROUP BY {}: `{other}` is not a column", i + 1)),
                },
                None => e,
            };
            let e = plain(e);
            let p = self.expr(e)?;
            if p.aggregate || p.window {
                return Err(format!("GROUP BY `{e}`: an aggregate cannot be grouped by"));
            }
            let column = match &p.code {
                Code::Sql(s) if !s.contains('(') => Some(s.clone()),
                _ => None,
            };
            // A name given with AS stands for its expression too.
            let mut texts = vec![e.to_string()];
            if let Expr::Identifier(n) = e
                && let Some((_, of)) = self.level().aliases.iter().find(|(a, _)| *a == n.value)
            {
                texts.push(plain(of).to_string());
            }
            keys.push(self.text(&p)?);
            group.extend(texts.into_iter().map(|t| (t, column.clone())));
        }
        if !keys.is_empty() {
            sql += &format!(" GROUP BY {}", keys.join(", "));
        }
        self.level().group = group;

        let mut parts: Vec<(String, Part)> = Vec::new();
        for item in projection {
            match item {
                SelectItem::UnnamedExpr(e) => {
                    let p = self.expr(e)?;
                    let name = match plain(e) {
                        Expr::Identifier(n) => self.column_name(&n.value),
                        Expr::CompoundIdentifier(n) => {
                            let last = n.last().map(|n| n.value.clone()).unwrap_or_default();
                            self.column_name(&last)
                        }
                        e => e.to_string(),
                    };
                    parts.push((name, p));
                }
                SelectItem::ExprWithAlias { expr, alias } => {
                    let p = self.expr(expr)?;
                    parts.push((alias.value.clone(), p));
                }
                SelectItem::Wildcard(o) if o.to_string().is_empty() => {
                    parts.extend(self.all_columns(None)?);
                }
                SelectItem::QualifiedWildcard(
                    SelectItemQualifiedWildcardKind::ObjectName(n),
                    o,
                ) if o.to_string().is_empty() => {
                    let table = one_name(n)?.value.clone();
                    parts.extend(self.all_columns(Some(&table))?);
                }
                other => return Err(unsupported(format!("`{other}`"))),
            }
        }
        let mut aggregate = parts.iter().any(|(_, p)| p.aggregate);
        let mut checked: Vec<Part> = parts.iter().map(|(_, p)| p.clone()).collect();
        if let Some(h) = having {
            let p = self.condition(h, "HAVING")?;
            aggregate |= p.aggregate;
            if keys.is_empty() && !aggregate {
                return Err("HAVING needs GROUP BY or an aggregate; use WHERE".into());
            }
            sql += &format!(" HAVING {}", self.text(&p)?);
            checked.push(p);
        }
        let columns: Vec<(String, Ty)> = parts.iter().map(|(n, p)| (n.clone(), p.ty)).collect();
        let mut order_keys = Vec::new();
        for o in order {
            let at = match plain(&o.expr) {
                Expr::Identifier(n) => position(&columns, &n.value),
                e if matches!(e, Expr::Value(_)) => self.ordinal(e, columns.len(), "ORDER BY")?,
                _ => None,
            };
            let key = match at {
                Some(i) => (i + 1).to_string(),
                None => {
                    let p = self.expr(&o.expr)?;
                    aggregate |= p.aggregate;
                    let s = self.text(&p)?;
                    if !distinct.is_empty() {
                        return Err(format!(
                            "ORDER BY `{}`: with DISTINCT, order by a column of the result",
                            o.expr
                        ));
                    }
                    checked.push(p);
                    // In brackets, never a position.
                    format!("({s})")
                }
            };
            order_keys.push(key + direction(o)?);
        }
        if aggregate || !keys.is_empty() {
            let here = self.levels.len() - 1;
            if let Some((_, name)) = checked
                .iter()
                .flat_map(|p| &p.bare)
                .find(|(level, _)| *level == here)
            {
                return Err(format!(
                    "`{name}` differs from row to row within a group; add it to GROUP BY, or say \
                     which value to take with max(), min() or another aggregate"
                ));
            }
        }
        let mut items = Vec::new();
        for (i, (_, p)) in parts.iter().enumerate() {
            items.push(format!("{} AS o{i}", self.text(p)?));
        }
        if !order_keys.is_empty() {
            sql += &format!(" ORDER BY {}", order_keys.join(", "));
        }
        Ok(Output {
            sql: format!("SELECT {distinct}{}{from}{sql}", items.join(", ")),
            columns,
            single: aggregate && keys.is_empty(),
        })
    }

    /// The name as the column has it (`amount` may be written `AMOUNT`).
    fn column_name(&self, name: &str) -> String {
        let columns = &self.levels.last().expect("inside a SELECT").columns;
        if columns.iter().any(|c| c.name == name) {
            return name.to_string();
        }
        columns
            .iter()
            .find(|c| same(&c.name, name))
            .map_or_else(|| name.to_string(), |c| c.name.clone())
    }

    fn all_columns(&mut self, table: Option<&str>) -> Res<Vec<(String, Part)>> {
        let here = self.levels.len() - 1;
        let level = &self.levels[here];
        let mut out = Vec::new();
        let mut sources = Vec::new();
        for c in &level.columns {
            let wanted = match table {
                None => !c.hidden,
                Some(t) => same(&c.table, t),
            };
            if !wanted {
                continue;
            }
            sources.extend(c.source);
            let mut p = Part::sql(c.sql.clone(), c.ty, &[]);
            if !level.group.iter().any(|g| g.1.as_ref() == Some(&c.sql)) {
                p.bare.push((here, c.name.clone()));
            }
            out.push((c.name.clone(), p));
        }
        for (t, i) in sources {
            self.used[t].insert(i);
        }
        match (out.is_empty(), table) {
            (true, Some(t)) => Err(self.no_table(t, true)),
            (true, None) => Err("SELECT * needs a FROM".into()),
            _ => Ok(out),
        }
    }

    // FROM

    fn from(&mut self, from: &[ast::TableWithJoins]) -> Res<String> {
        let mut columns = Vec::new();
        let mut sql = String::new();
        for t in from {
            let s = self.joined(t, &mut columns)?;
            sql += if sql.is_empty() {
                " FROM "
            } else {
                " CROSS JOIN "
            };
            sql += &s;
        }
        self.level().columns = columns;
        Ok(sql)
    }

    fn joined(&mut self, t: &ast::TableWithJoins, columns: &mut Vec<Column>) -> Res<String> {
        let mut sql = self.relation(&t.relation, columns)?;
        let several = !t.joins.is_empty();
        for j in &t.joins {
            if j.global {
                return Err(unsupported("GLOBAL JOIN"));
            }
            let (word, on) = match &j.join_operator {
                JoinOperator::Join(c) | JoinOperator::Inner(c) => ("JOIN", c),
                JoinOperator::CrossJoin(c) => ("CROSS JOIN", c),
                JoinOperator::Left(c) | JoinOperator::LeftOuter(c) => ("LEFT JOIN", c),
                JoinOperator::Right(c) | JoinOperator::RightOuter(c) => ("RIGHT JOIN", c),
                JoinOperator::FullOuter(c) => ("FULL JOIN", c),
                _ => return Err(unsupported(format!("`{}`", short(&j.to_string())))),
            };
            let first = columns.len();
            let right = self.relation(&j.relation, columns)?;
            let condition = match on {
                JoinConstraint::On(e) => {
                    // Only the tables up to here can be named.
                    self.level().columns = std::mem::take(columns);
                    let p = self.condition(e, "ON");
                    *columns = std::mem::take(&mut self.level().columns);
                    let p = p?;
                    if p.aggregate || p.window {
                        return Err("ON cannot use an aggregate or a window function".into());
                    }
                    Some(self.text(&p)?)
                }
                JoinConstraint::Using(names) => {
                    if word == "FULL JOIN" {
                        return Err(format!(
                            "{}; write ON and coalesce() the keys",
                            unsupported("FULL JOIN ... USING")
                        ));
                    }
                    Some(self.using(names, columns, first, word == "RIGHT JOIN")?)
                }
                JoinConstraint::None if matches!(word, "JOIN" | "CROSS JOIN") => None,
                JoinConstraint::None => {
                    return Err(format!("{word} needs ON: {}", short(&j.to_string())));
                }
                _ => return Err(format!("{}; write ON", unsupported("this kind of join"))),
            };
            sql += &match condition {
                Some(c) => format!(" {word} {right} ON {c}"),
                None => format!(" CROSS JOIN {right}"),
            };
        }
        Ok(if several { format!("({sql})") } else { sql })
    }

    fn using(
        &mut self,
        names: &[ObjectName],
        columns: &mut [Column],
        first: usize,
        keep_right: bool,
    ) -> Res<String> {
        let mut all = Vec::new();
        for n in names {
            let name = &one_name(n)?.value;
            let find = |part: &[Column], side: &str| -> Res<usize> {
                let hits: Vec<usize> = (0..part.len())
                    .filter(|&i| !part[i].hidden && same(&part[i].name, name))
                    .collect();
                match hits[..] {
                    [i] => Ok(i),
                    [] => Err(format!("USING ({name}): no such column on the {side}")),
                    _ => Err(format!(
                        "USING ({name}): several such columns on the {side}; write ON"
                    )),
                }
            };
            let l = find(&columns[..first], "left")?;
            let r = first + find(&columns[first..], "right")?;
            for i in [l, r] {
                if let Some((t, c)) = columns[i].source {
                    self.used[t].insert(c);
                }
            }
            let part = |c: &Column| Part {
                label: c.name.clone(),
                ..Part::sql(c.sql.clone(), c.ty, &[])
            };
            let (a, b) = self.alike(part(&columns[l]), part(&columns[r]))?;
            all.push(format!("{} = {}", self.text(&a)?, self.text(&b)?));
            columns[if keep_right { l } else { r }].hidden = true;
        }
        Ok(all.join(" AND "))
    }

    fn relation(&mut self, t: &TableFactor, columns: &mut Vec<Column>) -> Res<String> {
        let (source, alias, found): (String, _, Vec<Found>);
        let shown;
        match t {
            TableFactor::Table {
                name,
                alias: a,
                args,
                with_hints,
                version,
                with_ordinality,
                partitions,
                json_path,
                sample,
                index_directives,
                inheritance,
            } => {
                if args.is_some()
                    || !with_hints.is_empty()
                    || version.is_some()
                    || *with_ordinality
                    || !partitions.is_empty()
                    || json_path.is_some()
                    || sample.is_some()
                    || !index_directives.is_empty()
                    || inheritance.is_some()
                {
                    return Err(unsupported(format!("`{}`", short(&t.to_string()))));
                }
                let name = &one_name(name)?.value;
                let cte = self
                    .ctes
                    .iter()
                    .find(|c| c.name == *name)
                    .or_else(|| self.ctes.iter().find(|c| same(&c.name, name)));
                if let Some(c) = cte {
                    source = c.sql_name.clone();
                    found = numbered(&c.columns);
                } else {
                    let by = |eq: &dyn Fn(&str) -> bool| {
                        // The second input's name wins over `input`.
                        self.tables
                            .iter()
                            .rposition(|t| t.names.iter().any(|n| eq(n)))
                    };
                    let i = by(&|n| n == name)
                        .or_else(|| by(&|n| same(n, name)))
                        .ok_or_else(|| self.no_table(name, false))?;
                    source = format!("t{i}");
                    found = self.tables[i]
                        .schema
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(c, f)| (f.name.clone(), format!("c{c}"), Some(f.ty), Some((i, c))))
                        .collect();
                }
                shown = name.clone();
                alias = a;
            }
            TableFactor::Derived {
                lateral: false,
                subquery,
                alias: a,
                sample: None,
            } => {
                let before = self.volatile;
                let q = self.query(subquery)?;
                source = if self.volatile > before {
                    // SQLite would otherwise merge the query into this one
                    // and call `random()` once per use.
                    let m = format!("m{}", self.number());
                    format!("(WITH {m} AS MATERIALIZED ({}) SELECT * FROM {m})", q.sql)
                } else {
                    format!("({})", q.sql)
                };
                found = numbered(&q.columns);
                shown = String::new();
                alias = a;
            }
            TableFactor::NestedJoin {
                table_with_joins,
                alias: None,
            } => {
                let mut inside = Vec::new();
                let sql = self.deeper(|c| c.joined(table_with_joins, &mut inside))?;
                for c in &inside {
                    if columns.iter().any(|x| same(&x.table, &c.table)) {
                        return Err(two_tables(&c.table));
                    }
                }
                columns.extend(inside);
                return Ok(sql);
            }
            other => return Err(unsupported(format!("`{}`", short(&other.to_string())))),
        }
        let table = alias.as_ref().map_or(shown, |a| a.name.value.clone());
        if !table.is_empty() && columns.iter().any(|c| same(&c.table, &table)) {
            return Err(two_tables(&table));
        }
        let r = format!("r{}", self.number());
        let names = renamed(
            found.iter().map(|c| (c.0.clone(), c.2)).collect(),
            alias.as_ref(),
        )?;
        for ((name, ty), (_, sql, _, source)) in names.into_iter().zip(found) {
            columns.push(Column {
                table: table.clone(),
                name,
                sql: format!("{r}.{sql}"),
                ty,
                hidden: false,
                source,
            });
        }
        Ok(format!("{source} AS {r}"))
    }

    fn no_table(&self, name: &str, in_from: bool) -> String {
        let known: Vec<String> = if in_from {
            let mut v: Vec<String> = Vec::new();
            for c in &self.levels.last().expect("inside a SELECT").columns {
                if !v.contains(&c.table) {
                    v.push(c.table.clone());
                }
            }
            v
        } else {
            self.ctes
                .iter()
                .map(|c| c.name.clone())
                .chain(self.tables.iter().flat_map(|t| t.names.clone()))
                .collect()
        };
        let hint = closest(name, known.iter().map(String::as_str))
            .map(|c| format!("did you mean `{c}`? "))
            .unwrap_or_default();
        format!(
            "no table `{name}` ({hint}tables: {})",
            list_of(known.iter().cloned())
        )
    }

    // Expressions

    /// `p` as SQL.
    fn text(&mut self, p: &Part) -> Res<String> {
        Ok(match &p.code {
            Code::Sql(s) => s.clone(),
            Code::Lit(v) => match v {
                Value::Null => "NULL".into(),
                Value::Bool(b) => if *b { "1" } else { "0" }.into(),
                Value::Int(i) if *i < 0 => format!("({i})"),
                Value::Int(i) => i.to_string(),
                Value::Decimal(d) => {
                    values::to_sql(v.clone(), p.known())?;
                    format!("hop_dec('{d}')")
                }
                v => text_literal(&v.to_string())?,
            },
            Code::Calc(src, _, args) => {
                let mut expr = crate::expr::parse(src)?;
                expr.resolve(&schema_of(args))?;
                let mut sql = format!("hop_calc({}", self.calcs.len());
                for a in args {
                    sql += ", ";
                    sql += &a.sql;
                }
                self.calcs.push(Calc {
                    expr,
                    args: args.iter().map(|a| a.ty).collect(),
                    names: names_of(args),
                    ty: p.known(),
                    label: p.label.clone(),
                });
                sql + ")"
            }
        })
    }

    /// `p` as text for [`crate::expr`], with the arguments it reads.
    fn source(&mut self, p: &Part, at_least: Bind) -> Res<(String, Args)> {
        let quoted = |s: &str| format!("'{}'", s.replace('\'', "''"));
        Ok(match &p.code {
            Code::Lit(v) => (
                match v {
                    Value::Null => "null".into(),
                    Value::Int(i) if *i < 0 => format!("({i})"),
                    Value::Decimal(d) if d.starts_with('-') => format!("({d})"),
                    Value::Text(t) => quoted(t),
                    // Dates as text would not be dates.
                    Value::Date(_) | Value::Timestamp(_) => {
                        let sql = text_literal(&v.to_string())?;
                        return Ok(self.argument(sql, p.known(), &p.label));
                    }
                    v => v.to_string(),
                },
                Vec::new(),
            ),
            Code::Calc(src, bind, args) if *bind >= at_least => (src.clone(), args.clone()),
            Code::Calc(src, _, args) => (format!("({src})"), args.clone()),
            Code::Sql(sql) => self.argument(sql.clone(), p.known(), &p.label),
        })
    }

    fn argument(&mut self, sql: String, ty: DataType, label: &str) -> (String, Args) {
        let name = format!("p{}", self.number());
        let arg = Arg {
            name: name.clone(),
            sql,
            ty,
            label: label.to_string(),
        };
        (name, vec![arg])
    }

    /// A calculation from its text.
    fn calc(
        &mut self,
        src: String,
        bind: Bind,
        args: Args,
        from: &[&Part],
        label: String,
    ) -> Res<Part> {
        let mut x = crate::expr::parse(&src)?;
        x.resolve(&schema_of(&args))
            .map_err(|m| format!("`{label}`: {}", values::name_columns(m, &names_of(&args))))?;
        let ty = x.data_type();
        let volatile = crate::expr::is_volatile(&src);
        self.volatile += usize::from(volatile);
        let mut p = Part {
            code: Code::Calc(src, bind, args),
            label,
            ..Part::sql(String::new(), Some(ty), from)
        };
        p.volatile |= volatile;
        Ok(p)
    }

    /// Several values as text for [`crate::expr`].
    fn sources(&mut self, parts: &[Part]) -> Res<(Vec<String>, Args)> {
        let mut texts = Vec::new();
        let mut args = Vec::new();
        for p in parts {
            let (s, a) = self.source(p, Bind::Sum)?;
            texts.push(s);
            args.extend(a);
        }
        Ok((texts, args))
    }

    /// A call of a function of [`crate::expr`] or of the pipeline.
    fn call(&mut self, name: &str, parts: &[Part], e: &Expr) -> Res<Part> {
        let (texts, args) = self.sources(parts)?;
        let src = if self.functions.has(name) {
            self.functions.call(name, &texts)?
        } else {
            format!("{name}({})", texts.join(", "))
        };
        let from: Vec<&Part> = parts.iter().collect();
        self.calc(src, Bind::Whole, args, &from, short(&e.to_string()))
    }

    fn condition(&mut self, e: &Expr, what: &str) -> Res<Part> {
        let p = self.expr(e)?;
        if p.window {
            return Err(format!(
                "{what} cannot use a window function; put the query in brackets (FROM (SELECT \
                 ...)) and filter outside"
            ));
        }
        self.truth(p, e)
    }

    /// `p` where true or false is needed.
    fn truth(&mut self, p: Part, e: &Expr) -> Res<Part> {
        match p.ty {
            None | Some(DataType::Boolean) => Ok(p),
            Some(t) => Err(format!(
                "`{}` is {t}, not a condition; compare it with something",
                short(&e.to_string())
            )),
        }
    }

    fn convert(&mut self, p: &Part, to: DataType, lenient: bool, label: String) -> Res<Part> {
        if p.ty.is_none() || p.ty == Some(to) {
            return Ok(p.clone());
        }
        if let Code::Lit(v) = &p.code {
            match cast(v, to) {
                Ok(v) => return Ok(typed(v, to)),
                Err(_) if lenient => return Ok(Part::lit(Value::Null)),
                Err(e) => return Err(e),
            }
        }
        let sql = format!("hop_cast({}, {})", self.conversions.len(), self.text(p)?);
        self.conversions.push(Conversion {
            from: p.known(),
            to,
            lenient,
            label: label.clone(),
        });
        Ok(Part {
            label,
            ..Part::sql(sql, Some(to), &[p])
        })
    }

    /// Text where a number is needed, read as `calc` reads it: `1,234` is a
    /// number, `abc` an error, empty text NULL.
    fn as_number(&mut self, p: Part) -> Res<Part> {
        match p.ty {
            Some(DataType::String) => {
                if let Code::Lit(Value::Text(t)) = &p.code {
                    let n = hoppin_core::number::parse_number(t.trim())
                        .ok_or_else(|| format!("'{t}' is not a number"))?;
                    return Ok(match n.parse::<i64>() {
                        Ok(i) => Part::lit(Value::Int(i)),
                        Err(_) => Part::lit(Value::Decimal(n)),
                    });
                }
                if let Code::Sql(sql) = &p.code {
                    let columns = self.levels.iter().flat_map(|l| &l.columns);
                    let source = columns.filter(|c| c.sql == *sql).find_map(|c| c.source);
                    self.numbers.extend(source);
                }
                let label = p.label.clone();
                let (s, args) = self.source(&p, Bind::Sum)?;
                let src = format!("{s} + 0");
                let mut x = crate::expr::parse(&src)?;
                x.resolve(&schema_of(&args))?;
                Ok(Part {
                    code: Code::Calc(src, Bind::Sum, args),
                    label,
                    ..Part::sql(String::new(), Some(x.data_type()), &[&p])
                })
            }
            // Kept as 0 and 1.
            Some(DataType::Boolean) => {
                let sql = self.text(&p)?;
                Ok(Part::sql(sql, Some(DataType::Integer), &[&p]))
            }
            Some(DataType::Date | DataType::Timestamp) => Err(format!(
                "`{}` is a date, not a number; use add_days(date, n), add_months(date, n) or \
                 days_between(from, to)",
                p.label
            )),
            _ => Ok(p),
        }
    }

    /// `p` as SQLite keeps a value of type `to`, when both are numbers:
    /// decimals are blobs, which would sort after every whole number.
    fn coerce(&mut self, p: Part, to: DataType) -> Res<Part> {
        let decimal = |t: DataType| matches!(t, DataType::Decimal { .. });
        let from = match p.ty {
            Some(t) => t,
            None => return Ok(p),
        };
        let wrap = match (from, to) {
            (DataType::Integer | DataType::Boolean, DataType::Decimal { .. }) => {
                if let Code::Lit(Value::Int(i)) = p.code {
                    return Ok(Part {
                        label: p.label.clone(),
                        ..typed(Value::Decimal(i.to_string()), to)
                    });
                }
                "hop_dec_of"
            }
            (f, DataType::Float) if decimal(f) => "hop_float",
            _ => return Ok(p),
        };
        let sql = format!("{wrap}({})", self.text(&p)?);
        Ok(Part {
            label: p.label.clone(),
            ..Part::sql(sql, Some(to), &[&p])
        })
    }

    /// Two values made comparable: text next to a number, a date or a
    /// boolean is read as one.
    fn alike(&mut self, a: Part, b: Part) -> Res<(Part, Part)> {
        let (Some(x), Some(y)) = (a.ty, b.ty) else {
            return Ok((a, b));
        };
        Ok(match (kind(x), kind(y)) {
            (Kind::Date, Kind::Date) if x != y => {
                let t = DataType::Timestamp;
                (self.moment(a, t)?, self.moment(b, t)?)
            }
            (Kind::Number, Kind::Number)
            | (Kind::Number, Kind::Boolean)
            | (Kind::Boolean, Kind::Number) => match number_type(x, y) {
                Some(t) => (self.coerce(a, t)?, self.coerce(b, t)?),
                None => (a, b),
            },
            (p, q) if p == q => (a, b),
            (Kind::Text, Kind::Number) => {
                let a = self.as_number(a)?;
                return self.alike(a, b);
            }
            (Kind::Number, Kind::Text) => {
                let b = self.as_number(b)?;
                return self.alike(a, b);
            }
            (Kind::Text, Kind::Date) => {
                let a = self.moment(a, y)?;
                return if a.ty == b.ty {
                    Ok((a, b))
                } else {
                    self.alike(a, b)
                };
            }
            (Kind::Date, Kind::Text) => {
                let b = self.moment(b, x)?;
                return if a.ty == b.ty {
                    Ok((a, b))
                } else {
                    self.alike(a, b)
                };
            }
            (Kind::Text, Kind::Boolean) => {
                let label = a.label.clone();
                (self.convert(&a, DataType::Boolean, false, label)?, b)
            }
            (Kind::Boolean, Kind::Text) => {
                let label = b.label.clone();
                (a, self.convert(&b, DataType::Boolean, false, label)?)
            }
            _ => {
                return Err(format!(
                    "`{}` is {} and `{}` is {}; they cannot be compared",
                    a.label,
                    kind_name(x),
                    b.label,
                    kind_name(y)
                ));
            }
        })
    }

    /// A date, or text that holds one, as `to`. Text with a time stays a
    /// time, so that `date < '2026-01-05 12:00'` compares both.
    fn moment(&mut self, p: Part, to: DataType) -> Res<Part> {
        let to = match &p.code {
            Code::Lit(Value::Text(t)) if hoppin_core::date::parse_date(t).is_none() => {
                DataType::Timestamp
            }
            Code::Lit(Value::Text(t)) if to == DataType::Timestamp => {
                let day = cast(&Value::Text(t.clone()), DataType::Date)?;
                return Ok(typed(
                    crate::expr::conform_into(day, DataType::Timestamp),
                    DataType::Timestamp,
                ));
            }
            _ => to,
        };
        if p.ty == Some(DataType::Date) && to == DataType::Timestamp {
            if let Code::Lit(v) = &p.code {
                return Ok(typed(crate::expr::conform_into(v.clone(), to), to));
            }
            let sql = format!("({} || ' 00:00:00')", self.text(&p)?);
            return Ok(Part {
                label: p.label.clone(),
                ..Part::sql(sql, Some(to), &[&p])
            });
        }
        let label = p.label.clone();
        self.convert(&p, to, false, label)
    }

    /// `p` as text, for `||` and LIKE.
    fn as_text(&mut self, p: &Part) -> Res<String> {
        let sql = self.text(p)?;
        Ok(match p.ty {
            Some(DataType::Decimal { scale, .. }) => format!("hop_text({sql}, {scale})"),
            Some(DataType::Float) => format!("hop_text({sql}, {})", values::FLOAT),
            Some(DataType::Boolean) => format!("hop_text({sql}, {})", values::BOOLEAN),
            // SQLite writes whole numbers and text as they are.
            _ => sql,
        })
    }

    fn expr(&mut self, e: &Expr) -> Res<Part> {
        let mut p = self.deeper(|c| c.expr_inside(e))?;
        if p.label.is_empty() {
            p.label = short(&e.to_string());
        }
        let here = self.levels.len() - 1;
        let level = &self.levels[here];
        if !p.bare.is_empty() && !level.group.is_empty() && !level.in_aggregate {
            let written = plain(e).to_string();
            if level.group.iter().any(|(text, _)| *text == written) {
                p.bare.retain(|(l, _)| *l != here);
            }
        }
        Ok(p)
    }

    fn exprs(&mut self, list: &[Expr]) -> Res<Vec<Part>> {
        list.iter().map(|e| self.expr(e)).collect()
    }

    fn expr_inside(&mut self, e: &Expr) -> Res<Part> {
        match e {
            Expr::Nested(e) => self.expr(e),
            Expr::Identifier(n) => self.column(None, n),
            Expr::CompoundIdentifier(n) => match &n[..] {
                [t, c] => self.column(Some(&t.value), c),
                _ => Err(format!("`{e}`: write a column as table.column")),
            },
            Expr::Value(v) => literal(&v.value),
            Expr::TypedString(t) => {
                let ty = self.type_named(&t.data_type)?;
                let text = t.value.value.clone().into_string().unwrap_or_default();
                Ok(typed(cast(&Value::Text(text), ty)?, ty))
            }
            Expr::UnaryOp { op, expr } => {
                let p = self.expr(expr)?;
                match op {
                    UnaryOperator::Plus => self.as_number(p),
                    UnaryOperator::Minus => {
                        let p = self.as_number(p)?;
                        match &p.code {
                            Code::Lit(Value::Int(i)) if *i != i64::MIN => {
                                Ok(Part::lit(Value::Int(-i)))
                            }
                            Code::Lit(Value::Decimal(d)) if !d.starts_with('-') => {
                                Ok(typed(Value::Decimal(format!("-{d}")), p.known()))
                            }
                            _ => {
                                let (s, args) = self.source(&p, Bind::Whole)?;
                                self.calc(
                                    format!("(-{s})"),
                                    Bind::Whole,
                                    args,
                                    &[&p],
                                    short(&e.to_string()),
                                )
                            }
                        }
                    }
                    UnaryOperator::Not => {
                        let p = self.truth(p, expr)?;
                        let sql = self.text(&p)?;
                        Ok(Part::sql(
                            format!("(NOT {sql})"),
                            Some(DataType::Boolean),
                            &[&p],
                        ))
                    }
                    _ => Err(unsupported(format!("`{op}`"))),
                }
            }
            Expr::BinaryOp { .. } => self.chain(e),
            Expr::IsNull(x) | Expr::IsNotNull(x) => {
                let p = self.expr(x)?;
                let word = if matches!(e, Expr::IsNull(_)) {
                    "IS NULL"
                } else {
                    "IS NOT NULL"
                };
                let sql = self.text(&p)?;
                Ok(Part::sql(
                    format!("({sql} {word})"),
                    Some(DataType::Boolean),
                    &[&p],
                ))
            }
            Expr::IsTrue(x) | Expr::IsNotTrue(x) | Expr::IsFalse(x) | Expr::IsNotFalse(x) => {
                let p = self.expr(x)?;
                let p = self.truth(p, x)?;
                let word = match e {
                    Expr::IsTrue(_) => "IS 1",
                    Expr::IsNotTrue(_) => "IS NOT 1",
                    Expr::IsFalse(_) => "IS 0",
                    _ => "IS NOT 0",
                };
                let sql = self.text(&p)?;
                Ok(Part::sql(
                    format!("({sql} {word})"),
                    Some(DataType::Boolean),
                    &[&p],
                ))
            }
            Expr::IsDistinctFrom(a, b) => self.compare(a, "IS NOT", b),
            Expr::IsNotDistinctFrom(a, b) => self.compare(a, "IS", b),
            Expr::Between {
                expr,
                negated,
                low,
                high,
            } => {
                let a = self.compare(expr, ">=", low)?;
                let b = self.compare(expr, "<=", high)?;
                let sql = format!(
                    "({}({} AND {}))",
                    if *negated { "NOT " } else { "" },
                    self.text(&a)?,
                    self.text(&b)?
                );
                Ok(Part::sql(sql, Some(DataType::Boolean), &[&a, &b]))
            }
            Expr::In {
                expr,
                target,
                negated,
                global: false,
            } => self.is_in(expr, target, *negated),
            Expr::Like {
                negated,
                any: false,
                expr,
                pattern,
                escape_char,
            } => self.like(expr, pattern, escape_char.as_deref(), *negated, false),
            Expr::ILike {
                negated,
                any: false,
                expr,
                pattern,
                escape_char,
            } => self.like(expr, pattern, escape_char.as_deref(), *negated, true),
            Expr::Cast {
                kind,
                expr,
                data_type,
                format: None,
            } => {
                let p = self.expr(expr)?;
                let to = self.type_named(data_type)?;
                let lenient = matches!(kind, ast::CastKind::TryCast | ast::CastKind::SafeCast);
                self.cast(p, to, lenient, e)
            }
            Expr::Case {
                operand,
                conditions,
                else_result,
                ..
            } => self.case(operand.as_deref(), conditions, else_result.as_deref()),
            Expr::Exists { subquery, negated } => {
                let (q, inner) = self.subquery(subquery)?;
                Ok(Part::sql(
                    format!("({}EXISTS ({}))", if *negated { "NOT " } else { "" }, q.sql),
                    Some(DataType::Boolean),
                    &[&inner],
                ))
            }
            Expr::Subquery(q) => {
                let (q, inner) = self.subquery(q)?;
                let [(_, ty)] = q.columns[..] else {
                    return Err(format!(
                        "a subquery used as a value gives {} columns; it must give one",
                        q.columns.len()
                    ));
                };
                let sql = if q.single {
                    format!("({})", q.sql)
                } else {
                    format!("(SELECT hop_one(o0) FROM ({}))", q.sql)
                };
                Ok(Part::sql(sql, ty, &[&inner]))
            }
            Expr::Extract { field, expr, .. } => {
                let p = self.expr(expr)?;
                self.call(&field.to_string().to_ascii_lowercase(), &[p], e)
            }
            Expr::Ceil { expr, field } | Expr::Floor { expr, field } => {
                if !matches!(
                    field,
                    ast::CeilFloorKind::DateTimeField(ast::DateTimeField::NoDateTime)
                ) {
                    return Err(unsupported(format!("`{e}`")));
                }
                let p = self.expr(expr)?;
                let name = if matches!(e, Expr::Ceil { .. }) {
                    "ceil"
                } else {
                    "floor"
                };
                self.call(name, &[p], e)
            }
            Expr::Position { expr, r#in } => {
                let (what, whole) = (self.expr(expr)?, self.expr(r#in)?);
                self.instr(&whole, &what)
            }
            Expr::Substring {
                expr,
                substring_from,
                substring_for,
                ..
            } => {
                let mut parts = vec![self.expr(expr)?];
                match substring_from {
                    Some(f) => parts.push(self.expr(f)?),
                    None => parts.push(Part::lit(Value::Int(1))),
                }
                if let Some(f) = substring_for {
                    parts.push(self.expr(f)?);
                }
                self.call("substr", &parts, e)
            }
            Expr::Trim {
                trim_where,
                trim_what: None,
                expr,
                trim_characters: None,
            } => {
                let p = self.expr(expr)?;
                let name = match trim_where {
                    None | Some(ast::TrimWhereField::Both) => "trim",
                    Some(ast::TrimWhereField::Leading) => "ltrim",
                    Some(ast::TrimWhereField::Trailing) => "rtrim",
                };
                self.call(name, &[p], e)
            }
            Expr::Function(f) => self.function(f, e),
            Expr::Interval(_) => Err(format!(
                "{}; use add_days(date, n) or add_months(date, n)",
                unsupported("INTERVAL")
            )),
            other => Err(unsupported(format!("`{}`", short(&other.to_string())))),
        }
    }

    fn type_named(&self, t: &ast::DataType) -> Res<DataType> {
        let name = t.to_string();
        let lower = name.to_ascii_lowercase();
        let base = lower.split('(').next().unwrap_or_default().trim();
        // The length of a text is not checked, so it may not be given.
        match base {
            "char" | "character" | "varchar" | "nvarchar" | "character varying" | "clob"
                if lower.contains('(') =>
            {
                Err(format!(
                    "{name}: the length would not be applied; use TEXT, with left(text, n) to cut it"
                ))
            }
            "char" | "character" | "nvarchar" | "character varying" | "clob" => {
                Ok(DataType::String)
            }
            "real" | "double precision" | "float8" => Ok(DataType::Float),
            "smallint" | "tinyint" | "int8" | "int4" | "int2" => Ok(DataType::Integer),
            _ => parse_type(&name),
        }
    }

    fn cast(&mut self, p: Part, to: DataType, lenient: bool, e: &Expr) -> Res<Part> {
        let label = short(&e.to_string());
        if p.ty.is_none() {
            return Ok(Part {
                ty: Some(to),
                code: Code::Sql("NULL".into()),
                ..p
            });
        }
        if to == DataType::String && !matches!(p.code, Code::Lit(_)) {
            let sql = self.as_text(&p)?;
            // A number itself is not text yet.
            let sql = if p.ty == Some(DataType::Integer) {
                format!("CAST({sql} AS TEXT)")
            } else {
                sql
            };
            return Ok(Part::sql(sql, Some(to), &[&p]));
        }
        // A whole number from one with decimals: say how to round.
        self.convert(&p, to, lenient, label)
            .map_err(|m| format!("`{e}`: {m}"))
    }

    fn column(&mut self, table: Option<&str>, name: &ast::Ident) -> Res<Part> {
        let n = &name.value;
        let here = self.levels.len() - 1;
        for l in (0..=here).rev() {
            let level = &self.levels[l];
            let pick = |exact: bool| -> Vec<usize> {
                (0..level.columns.len())
                    .filter(|&i| {
                        let c = &level.columns[i];
                        (match table {
                            None => !c.hidden,
                            Some(t) => same(&c.table, t),
                        }) && if exact {
                            c.name == *n
                        } else {
                            same(&c.name, n)
                        }
                    })
                    .collect()
            };
            let mut hits = pick(true);
            if hits.is_empty() {
                hits = pick(false);
            }
            match hits[..] {
                [] => {}
                [i] => {
                    let c = &level.columns[i];
                    let mut p = Part::sql(c.sql.clone(), c.ty, &[]);
                    p.label = n.clone();
                    let grouped = level.group.iter().any(|g| g.1.as_ref() == Some(&c.sql));
                    let source = c.source;
                    if !grouped || level.in_aggregate {
                        p.bare.push((l, n.clone()));
                        if l < here {
                            self.levels[l].read_inside.push(n.clone());
                        }
                    }
                    if let Some((t, i)) = source {
                        self.used[t].insert(i);
                    }
                    return Ok(p);
                }
                _ => {
                    return Err(format!(
                        "`{n}` is a column of several tables; write which one: {}",
                        list_of(
                            hits.iter()
                                .map(|&i| format!("{}.{n}", level.columns[i].table))
                        )
                    ));
                }
            }
            // A name given with AS in the same SELECT.
            if table.is_none()
                && let Some((alias, e)) = level
                    .aliases
                    .iter()
                    .find(|(a, _)| a == n)
                    .or_else(|| level.aliases.iter().find(|(a, _)| same(a, n)))
                && l == here
                && !level.open.contains(alias)
            {
                let (alias, e) = (alias.clone(), e.clone());
                self.level().open.push(alias);
                let p = self.expr(&e);
                self.level().open.pop();
                let p = p?;
                if p.volatile {
                    return Err(format!(
                        "`{n}` is the name of a value that changes each time it is calculated \
                         (random(), uuid(), now(), ...); to use it twice, calculate it in a query \
                         in brackets first: SELECT {n}, ... FROM (SELECT ... AS {n} FROM input)"
                    ));
                }
                return Ok(p);
            }
        }
        if let Some(t) = table
            && !self
                .levels
                .iter()
                .any(|l| l.columns.iter().any(|c| same(&c.table, t)))
        {
            return Err(self.no_table(t, true));
        }
        let mut known: Vec<&str> = Vec::new();
        for c in &self.levels[here].columns {
            if table.is_none_or(|t| same(&c.table, t)) && !known.contains(&c.name.as_str()) {
                known.push(&c.name);
            }
        }
        let hint = match closest(n, known.iter().copied()) {
            Some(c) => format!("did you mean `{c}`? "),
            None if name.quote_style == Some('"') => {
                "text goes in single quotes: 'text'. ".to_string()
            }
            None => String::new(),
        };
        Err(format!(
            "no column `{n}` ({hint}columns: {})",
            known.join(", ")
        ))
    }

    /// A chain of operators, from the left: `a + b + c` is as deep as it is
    /// long, so it is not followed by recursion.
    fn chain(&mut self, e: &Expr) -> Res<Part> {
        let mut rest = Vec::new();
        let mut first = e;
        while let Expr::BinaryOp { left, op, right } = first {
            rest.push((first, op, &**right));
            first = left;
        }
        let mut left_of = first;
        let mut p = self.expr(first)?;
        let mut rest = rest.into_iter().rev().peekable();
        while let Some((whole, op, right)) = rest.next() {
            let label = |p: &Part, r: &Part| short(&format!("{} {op} {}", p.label, r.label));
            if !matches!(op, Bin::And | Bin::Or) {
                let r = self.expr(right)?;
                let label = label(&p, &r);
                p = self.binary(p, op, r, label)?;
                left_of = whole;
                continue;
            }
            // All of `a AND b AND c` at once.
            let first = self.truth(p, left_of)?;
            let mut tests = vec![self.text(&first)?];
            let mut from = vec![first];
            let mut next = Some((whole, right));
            while let Some((whole, right)) = next {
                let r = self.expr(right)?;
                let r = self.truth(r, right)?;
                tests.push(self.text(&r)?);
                from.push(r);
                left_of = whole;
                next = rest.next_if(|n| n.1 == op).map(|n| (n.0, n.2));
            }
            let word = if *op == Bin::And { "AND" } else { "OR" };
            let from: Vec<&Part> = from.iter().collect();
            p = Part::sql(balanced(tests, word), Some(DataType::Boolean), &from);
            p.label = label(from[0], from[1]);
        }
        Ok(p)
    }

    fn binary(&mut self, a: Part, op: &Bin, b: Part, label: String) -> Res<Part> {
        let (sign, bind) = match op {
            Bin::Plus => ("+", Bind::Sum),
            Bin::Minus => ("-", Bind::Sum),
            Bin::Multiply => ("*", Bind::Product),
            Bin::Divide => ("/", Bind::Product),
            Bin::Modulo => ("%", Bind::Product),
            Bin::StringConcat => {
                let sql = format!("({} || {})", self.as_text(&a)?, self.as_text(&b)?);
                return Ok(Part::sql(sql, Some(DataType::String), &[&a, &b]));
            }
            Bin::Eq | Bin::NotEq | Bin::Lt | Bin::LtEq | Bin::Gt | Bin::GtEq => {
                let word = match op {
                    Bin::Eq => "=",
                    Bin::NotEq => "<>",
                    Bin::Lt => "<",
                    Bin::LtEq => "<=",
                    Bin::Gt => ">",
                    _ => ">=",
                };
                return self.compared(a, word, b);
            }
            _ => return Err(unsupported(format!("the operator `{op}`"))),
        };
        let (a, b) = (self.as_number(a)?, self.as_number(b)?);
        let (x, mut args) = self.source(&a, bind)?;
        // `a - (b - c)`: the right side keeps its brackets.
        let (y, more) = self.source(&b, Bind::Whole)?;
        args.extend(more);
        self.calc(format!("{x} {sign} {y}"), bind, args, &[&a, &b], label)
    }

    fn compare(&mut self, a: &Expr, op: &str, b: &Expr) -> Res<Part> {
        let (a, b) = (self.expr(a)?, self.expr(b)?);
        self.compared(a, op, b)
    }

    fn compared(&mut self, a: Part, op: &str, b: Part) -> Res<Part> {
        let (a, b) = self.alike(a, b)?;
        let sql = format!("({} {op} {})", self.text(&a)?, self.text(&b)?);
        Ok(Part::sql(sql, Some(DataType::Boolean), &[&a, &b]))
    }

    fn is_in(&mut self, x: &Expr, target: &ast::InTarget, negated: bool) -> Res<Part> {
        let a = self.expr(x)?;
        let not = if negated { "NOT " } else { "" };
        let yes = Some(DataType::Boolean);
        match target {
            ast::InTarget::List(list) => {
                if list.is_empty() {
                    return Err("IN () needs a value".into());
                }
                let mut tests = Vec::new();
                let mut from = Vec::new();
                for item in list {
                    let b = self.expr(item)?;
                    let t = self.compared(a.clone(), "=", b)?;
                    tests.push(self.text(&t)?);
                    from.push(t);
                }
                let from: Vec<&Part> = from.iter().collect();
                Ok(Part::sql(
                    format!("({not}{})", balanced(tests, "OR")),
                    yes,
                    &from,
                ))
            }
            ast::InTarget::Subquery(q) => {
                let (q, inner) = self.subquery(q)?;
                let [(_, ty)] = q.columns[..] else {
                    return Err(format!(
                        "IN (SELECT ...) must give one column, not {}",
                        q.columns.len()
                    ));
                };
                if let (Some(s), Some(t)) = (a.ty, ty)
                    && (kind(s) != kind(t) || (kind(s) == Kind::Date && s != t))
                {
                    return Err(format!(
                        "`{}` is {s} but the SELECT after IN gives {t}; convert one of them with \
                         CAST(... AS ...)",
                        a.label
                    ));
                }
                let mut sql = q.sql;
                let mut a = a;
                if let (Some(s), Some(t)) = (a.ty, ty)
                    && kind(s) == Kind::Number
                    && let Some(to) = number_type(s, t)
                {
                    a = self.coerce(a, to)?;
                    sql = self.widened(&sql, &[ty], &[(String::new(), Some(to))]);
                }
                let sql = format!("({not}{} IN ({sql}))", self.text(&a)?);
                Ok(Part::sql(sql, yes, &[&a, &inner]))
            }
            _ => Err(unsupported("this form of IN")),
        }
    }

    fn like(
        &mut self,
        x: &Expr,
        pattern: &Expr,
        escape: Option<&Expr>,
        negated: bool,
        any_case: bool,
    ) -> Res<Part> {
        let (a, b) = (self.expr(x)?, self.expr(pattern)?);
        let (mut s, mut t) = (self.as_text(&a)?, self.as_text(&b)?);
        if any_case {
            // `lower()` of SQLite knows only A to Z, `calc`'s every letter.
            let low = |c: &mut Self, sql: String| {
                let (text, args) = c.argument(sql, DataType::String, "");
                let p = Part {
                    code: Code::Calc(format!("lower({text})"), Bind::Whole, args),
                    ..Part::sql(String::new(), Some(DataType::String), &[])
                };
                c.text(&p)
            };
            s = low(self, s)?;
            t = low(self, t)?;
        }
        let mut sql = format!("({}{s} LIKE {t}", if negated { "NOT " } else { "" });
        if let Some(c) = escape {
            match self.expr(c)?.code {
                Code::Lit(Value::Text(c)) if c.chars().count() == 1 => {
                    sql += &format!(" ESCAPE {}", text_literal(&c)?);
                }
                _ => return Err("ESCAPE takes one character in quotes".into()),
            }
        }
        sql.push(')');
        Ok(Part::sql(sql, Some(DataType::Boolean), &[&a, &b]))
    }

    fn case(
        &mut self,
        operand: Option<&Expr>,
        arms: &[ast::CaseWhen],
        other: Option<&Expr>,
    ) -> Res<Part> {
        let mut sql = String::from("CASE");
        let mut from = Vec::new();
        let mut values = Vec::new();
        let mut tests = Vec::new();
        for arm in arms {
            let c = match operand {
                Some(x) => self.compare(x, "=", &arm.condition)?,
                None => {
                    let p = self.expr(&arm.condition)?;
                    self.truth(p, &arm.condition)?
                }
            };
            tests.push(self.text(&c)?);
            from.push(c);
            values.push(self.expr(&arm.result)?);
        }
        if let Some(e) = other {
            values.push(self.expr(e)?);
        }
        let ty = self.one_type(&mut values, "CASE")?;
        for (i, v) in values.iter().enumerate() {
            let v = self.text(v)?;
            sql += &match tests.get(i) {
                Some(t) => format!(" WHEN {t} THEN {v}"),
                None => format!(" ELSE {v}"),
            };
        }
        sql += " END";
        from.extend(values);
        let from: Vec<&Part> = from.iter().collect();
        Ok(Part::sql(format!("({sql})"), ty, &from))
    }

    /// The one type of `values`; text written in the query takes the type of
    /// the others (`ELSE '2026-01-01'`).
    fn one_type(&mut self, values: &mut [Part], what: &str) -> Res<Ty> {
        let mut ty = None;
        let written = |p: &Part| matches!(p.code, Code::Lit(Value::Text(_)));
        for p in values.iter().filter(|p| !written(p)) {
            ty = unify(ty, p.ty).map_err(|e| format!("{what}: {e}"))?;
        }
        for p in values.iter_mut().filter(|p| written(p)) {
            match ty {
                None | Some(DataType::String) => ty = Some(DataType::String),
                Some(t) => {
                    *p = self
                        .convert(p, t, false, String::new())
                        .map_err(|e| format!("{what}: {e}"))?;
                }
            }
        }
        if let Some(t) = ty {
            for p in values.iter_mut() {
                *p = self.coerce(p.clone(), t)?;
            }
        }
        Ok(ty)
    }

    /// A query inside an expression, and the columns it reads of the
    /// queries around it (as a part without code).
    fn subquery(&mut self, q: &Query) -> Res<(Output, Part)> {
        let marks: Vec<usize> = self.levels.iter().map(|l| l.read_inside.len()).collect();
        let before = self.volatile;
        let out = self.query(q)?;
        let mut p = Part::sql(String::new(), None, &[]);
        p.volatile = self.volatile > before;
        for (l, from) in marks.into_iter().enumerate() {
            let read = &self.levels[l].read_inside[from..];
            p.bare.extend(read.iter().map(|n| (l, n.clone())));
        }
        Ok((out, p))
    }

    fn instr(&mut self, whole: &Part, what: &Part) -> Res<Part> {
        let sql = format!("instr({}, {})", self.as_text(whole)?, self.as_text(what)?);
        Ok(Part::sql(sql, Some(DataType::Integer), &[whole, what]))
    }

    // Functions

    fn function(&mut self, f: &ast::Function, e: &Expr) -> Res<Part> {
        let ast::Function {
            name,
            uses_odbc_syntax: _,
            parameters,
            args,
            within_group,
            filter,
            null_treatment,
            over,
        } = f;
        let written = one_name(name)
            .map_err(|_| unsupported(format!("the function `{name}`")))?
            .value
            .clone();
        let name = written.to_ascii_lowercase();
        if !matches!(parameters, FunctionArguments::None) || !within_group.is_empty() {
            return Err(unsupported(format!("this form of {written}()")));
        }
        if null_treatment.is_some() {
            return Err(unsupported("IGNORE NULLS / RESPECT NULLS"));
        }
        let mut distinct = false;
        let mut star = false;
        let mut list = Vec::new();
        let mut order: &[OrderByExpr] = &[];
        match args {
            FunctionArguments::None => {}
            FunctionArguments::Subquery(_) => {
                return Err(unsupported(format!("a query inside {written}()")));
            }
            FunctionArguments::List(l) => {
                distinct = l.duplicate_treatment == Some(ast::DuplicateTreatment::Distinct);
                for a in &l.args {
                    match a {
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => list.push(e.clone()),
                        FunctionArg::Unnamed(FunctionArgExpr::Wildcard) => star = true,
                        a => return Err(unsupported(format!("`{a}` in {written}()"))),
                    }
                }
                for c in &l.clauses {
                    match c {
                        FunctionArgumentClause::OrderBy(o) => order = o,
                        c => return Err(unsupported(format!("`{c}` in {written}()"))),
                    }
                }
            }
        }
        let aggregate = AGGREGATES.contains(&name.as_str());
        let ranking = RANKING.contains(&name.as_str());
        if !aggregate && !ranking {
            if distinct || star || !order.is_empty() || filter.is_some() || over.is_some() {
                return Err(format!(
                    "{written}() is not an aggregate, so it takes only values"
                ));
            }
            let parts = self.exprs(&list)?;
            return self.scalar(&written, &name, parts, e);
        }
        if ranking && over.is_none() {
            return Err(format!(
                "{written}() needs OVER (...), for example {name}() OVER (ORDER BY ...)"
            ));
        }
        if star && name != "count" {
            return Err(format!("{written}(*): write the column"));
        }
        let plain_aggregate = over.is_none();
        if plain_aggregate {
            if self.level().in_aggregate {
                return Err(format!(
                    "{written}() inside another aggregate; calculate the inner one in a query in \
                     brackets first"
                ));
            }
            self.level().in_aggregate = true;
        }
        let r = self.aggregate(
            &written,
            &name,
            &list,
            star,
            distinct,
            order,
            filter.as_deref(),
        );
        if plain_aggregate {
            self.level().in_aggregate = false;
        }
        let mut p = r?;
        if p.window {
            return Err(format!(
                "{written}() of a window function; use a query in brackets"
            ));
        }
        let here = self.levels.len() - 1;
        match over {
            None => {
                p.bare.retain(|(l, _)| *l != here);
                p.aggregate = true;
            }
            Some(w) => {
                let (window, from) = self.window(w, &name)?;
                let sql = format!("{} OVER ({window})", self.text(&p)?);
                let from: Vec<&Part> = from.iter().collect();
                p.take(&from);
                p.code = Code::Sql(sql);
                p.window = true;
            }
        }
        Ok(p)
    }

    #[allow(clippy::too_many_arguments)]
    fn aggregate(
        &mut self,
        written: &str,
        name: &str,
        list: &[Expr],
        star: bool,
        distinct: bool,
        order: &[OrderByExpr],
        filter: Option<&Expr>,
    ) -> Res<Part> {
        let (min, max) = match name {
            "row_number" | "rank" | "dense_rank" | "percent_rank" | "cume_dist" => (0, 0),
            "lag" | "lead" => (1, 3),
            "nth_value" => (2, 2),
            "group_concat" => (1, 2),
            "string_agg" | "listagg" => (1, 2),
            "count" if star => (0, 0),
            _ => (1, 1),
        };
        if list.len() < min || list.len() > max {
            return Err(format!(
                "{written}() takes {}, not {}",
                match (min, max) {
                    (0, _) => "no values".to_string(),
                    (a, b) if a == b => format!("{a} value{}", if a == 1 { "" } else { "s" }),
                    (a, b) => format!("{a} to {b} values"),
                },
                list.len()
            ));
        }
        let mut parts = self.exprs(list)?;
        let d = if distinct { "DISTINCT " } else { "" };
        let mut extra = Vec::new();
        if !order.is_empty() && !matches!(name, "group_concat" | "string_agg" | "listagg") {
            return Err(unsupported(format!("ORDER BY in {written}()")));
        }
        let (sql, ty) = match name {
            "count" if star => ("count(*)".into(), Some(DataType::Integer)),
            "count" => {
                let v = self.text(&parts[0])?;
                (format!("count({d}{v})"), Some(DataType::Integer))
            }
            "sum" | "avg" => {
                parts[0] = self
                    .as_number(parts[0].clone())
                    .map_err(|e| format!("{written}(): {e}"))?;
                let v = self.text(&parts[0])?;
                let ty = parts[0].ty;
                match (name, ty) {
                    // Floats are not exact to begin with.
                    (_, Some(DataType::Float)) => (format!("{name}({d}{v})"), ty),
                    ("sum", _) => (
                        format!("hop_sum({d}{v})"),
                        Some(match ty {
                            Some(DataType::Decimal { scale, .. }) => DataType::Decimal {
                                precision: 38,
                                scale,
                            },
                            _ => DataType::Integer,
                        }),
                    ),
                    _ => (
                        format!("hop_avg({d}{v})"),
                        Some(DataType::Decimal {
                            precision: 38,
                            scale: crate::expr::DIV_SCALE as u8,
                        }),
                    ),
                }
            }
            "min" | "max" | "first_value" | "last_value" => {
                let v = self.text(&parts[0])?;
                (format!("{name}({d}{v})"), parts[0].ty)
            }
            "group_concat" | "string_agg" | "listagg" => {
                let v = self.as_text(&parts[0])?;
                let separator = match parts.get(1) {
                    None if name == "listagg" => "''".to_string(),
                    None => "','".to_string(),
                    Some(Part {
                        code: Code::Lit(Value::Text(s)),
                        ..
                    }) => text_literal(s)?,
                    Some(_) => {
                        return Err(format!("{written}(): the separator must be text in quotes"));
                    }
                };
                let (o, from) = self.order(order)?;
                extra = from;
                if distinct && separator != "','" {
                    return Err(format!(
                        "{written}(DISTINCT ...) can only join with a comma; remove the \
                         duplicates in a query in brackets first"
                    ));
                }
                (
                    if distinct {
                        format!("group_concat(DISTINCT {v}{o})")
                    } else {
                        format!("group_concat({v}, {separator}{o})")
                    },
                    Some(DataType::String),
                )
            }
            "row_number" | "rank" | "dense_rank" => (format!("{name}()"), Some(DataType::Integer)),
            "percent_rank" | "cume_dist" => (format!("{name}()"), Some(DataType::Float)),
            "ntile" => (
                format!("ntile({})", count(&list[0], "ntile()")?),
                Some(DataType::Integer),
            ),
            "nth_value" => {
                let v = self.text(&parts[0])?;
                let n = count(&list[1], "nth_value()")?;
                (format!("nth_value({v}, {n})"), parts[0].ty)
            }
            // lag, lead
            _ => {
                let n = match list.get(1) {
                    Some(n) => count(n, &format!("the offset of {written}()"))?,
                    None => 1,
                };
                let v = self.text(&parts[0])?;
                match parts.get(2).cloned() {
                    None => (format!("{name}({v}, {n})"), parts[0].ty),
                    Some(default) => {
                        let mut both = [parts[0].clone(), default];
                        let ty = self.one_type(&mut both, written)?;
                        let default = self.text(&both[1])?;
                        let v = self.text(&both[0])?;
                        (format!("{name}({v}, {n}, {default})"), ty)
                    }
                }
            }
        };
        if distinct && !AGGREGATES.contains(&name) {
            return Err(unsupported(format!("DISTINCT in {written}()")));
        }
        let sql = match filter {
            None => sql,
            Some(f) if AGGREGATES.contains(&name) => {
                let p = self.expr(f)?;
                let p = self.truth(p, f)?;
                let s = format!("{sql} FILTER (WHERE {})", self.text(&p)?);
                extra.push(p);
                s
            }
            Some(_) => return Err(unsupported(format!("FILTER with {written}()"))),
        };
        let from: Vec<&Part> = parts.iter().chain(&extra).collect();
        Ok(Part::sql(sql, ty, &from))
    }

    /// ` ORDER BY ...`, or nothing.
    fn order(&mut self, order: &[OrderByExpr]) -> Res<(String, Vec<Part>)> {
        let mut keys = Vec::new();
        let mut from = Vec::new();
        for o in order {
            if matches!(plain(&o.expr), Expr::Value(_)) {
                return Err(format!(
                    "ORDER BY {}: name the column (a position works only at the end of the query)",
                    o.expr
                ));
            }
            let p = self.expr(&o.expr)?;
            keys.push(format!("{}{}", self.text(&p)?, direction(o)?));
            from.push(p);
        }
        Ok((
            if keys.is_empty() {
                String::new()
            } else {
                format!(" ORDER BY {}", keys.join(", "))
            },
            from,
        ))
    }

    fn window(&mut self, w: &ast::WindowType, name: &str) -> Res<(String, Vec<Part>)> {
        let ast::WindowType::WindowSpec(w) = w else {
            return Err(unsupported("a named window"));
        };
        if w.window_name.is_some() {
            return Err(unsupported("a named window"));
        }
        let mut from = self.exprs(&w.partition_by)?;
        let mut sql = String::new();
        if !from.is_empty() {
            let keys = from.iter().map(|p| self.text(p)).collect::<Res<Vec<_>>>()?;
            sql = format!("PARTITION BY {}", keys.join(", "));
        }
        let (order, more) = self.order(&w.order_by)?;
        if more.is_empty() && matches!(name, "row_number" | "rank" | "dense_rank" | "lag" | "lead")
        {
            return Err(format!(
                "{name}() needs ORDER BY in its OVER (...); without it the result is arbitrary"
            ));
        }
        from.extend(more);
        sql += &order;
        if let Some(f) = &w.window_frame {
            let bound = |b: &ast::WindowFrameBound| -> Res<String> {
                use ast::WindowFrameBound::{CurrentRow, Following, Preceding};
                Ok(match b {
                    CurrentRow => "CURRENT ROW".into(),
                    Preceding(None) => "UNBOUNDED PRECEDING".into(),
                    Following(None) => "UNBOUNDED FOLLOWING".into(),
                    Preceding(Some(n)) => format!("{} PRECEDING", count(n, "a window frame")?),
                    Following(Some(n)) => format!("{} FOLLOWING", count(n, "a window frame")?),
                })
            };
            let offset = |b: &ast::WindowFrameBound| {
                use ast::WindowFrameBound::{Following, Preceding};
                matches!(b, Preceding(Some(_)) | Following(Some(_)))
            };
            if f.units.to_string() == "RANGE"
                && (offset(&f.start_bound) || f.end_bound.as_ref().is_some_and(offset))
                && from
                    .iter()
                    .any(|p| matches!(p.ty, Some(DataType::Decimal { .. })))
            {
                return Err(format!(
                    "{}; use ROWS, or ORDER BY CAST(... AS integer)",
                    unsupported("RANGE with a distance over decimals")
                ));
            }
            let start = bound(&f.start_bound)?;
            sql += &match &f.end_bound {
                Some(end) => format!(" {} BETWEEN {start} AND {}", f.units, bound(end)?),
                None => format!(" {} {start}", f.units),
            };
        }
        if from.iter().any(|p| p.window) {
            return Err("a window function inside OVER (...)".into());
        }
        Ok((sql, from))
    }

    fn scalar(&mut self, written: &str, name: &str, mut parts: Vec<Part>, e: &Expr) -> Res<Part> {
        match (name, parts.len()) {
            ("instr" | "strpos", 2) => return self.instr(&parts[0], &parts[1]),
            ("instr" | "strpos", n) => {
                return Err(format!("{written}() takes 2 values (text, part), not {n}"));
            }
            ("greatest" | "least", n) if n >= 2 => {
                let ty = self.one_type(&mut parts, written)?;
                let v = parts
                    .iter()
                    .map(|p| self.text(p))
                    .collect::<Res<Vec<_>>>()?;
                let f = if name == "greatest" { "max" } else { "min" };
                let from: Vec<&Part> = parts.iter().collect();
                return Ok(Part::sql(format!("{f}({})", v.join(", ")), ty, &from));
            }
            _ => {}
        }
        if !self.functions.has(written) && !crate::funcs::known(name) {
            let known: Vec<String> = own_functions()
                .chain(crate::funcs::names())
                .map(str::to_string)
                .chain(self.functions.names().map(str::to_string))
                .collect();
            let hint = closest(name, known.iter().map(String::as_str))
                .map(|c| format!(" (did you mean `{c}`?)"))
                .unwrap_or_default();
            return Err(format!(
                "unknown function `{written}`{hint}. Besides sum(), count() and the like, the \
                 functions of the calc step and those under [functions] can be used"
            ));
        }
        self.call(written, &parts, e)
    }
}

/// Conditions joined by AND or OR as a balanced tree: SQLite limits how deep
/// one may be.
fn balanced(mut tests: Vec<String>, word: &str) -> String {
    while tests.len() > 1 {
        tests = tests
            .chunks(2)
            .map(|p| match p {
                [a, b] => format!("({a} {word} {b})"),
                _ => p[0].clone(),
            })
            .collect();
    }
    tests.pop().unwrap_or_default()
}

fn names_of(args: &Args) -> Vec<(String, String)> {
    args.iter()
        .map(|a| (a.name.clone(), a.label.clone()))
        .collect()
}

fn schema_of(args: &Args) -> Schema {
    Schema::new(
        args.iter()
            .map(|a| hoppin_core::data::Field::new(a.name.clone(), a.ty))
            .collect(),
    )
}

fn typed(v: Value, ty: DataType) -> Part {
    Part {
        ty: Some(ty),
        ..Part::lit(v)
    }
}

fn two_tables(name: &str) -> String {
    format!("two tables are called `{name}` in FROM; give one of them another name with AS")
}

/// A piece of the query for a message.
fn short(s: &str) -> String {
    const MAX: usize = 80;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn position(columns: &[(String, Ty)], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|(n, _)| n == name)
        .or_else(|| columns.iter().position(|(n, _)| same(n, name)))
}

fn direction(o: &OrderByExpr) -> Res<&'static str> {
    if o.with_fill.is_some() || matches!(o.options.sort, Some(OrderBySort::Using(_))) {
        return Err(unsupported("this ORDER BY"));
    }
    let desc = matches!(o.options.sort, Some(OrderBySort::Desc));
    Ok(match (desc, o.options.nulls_first) {
        (false, None) => "",
        (true, None) => " DESC",
        (false, Some(true)) => " NULLS FIRST",
        (false, Some(false)) => " NULLS LAST",
        (true, Some(true)) => " DESC NULLS FIRST",
        (true, Some(false)) => " DESC NULLS LAST",
    })
}

/// The columns of a query as a table: `o0`, `o1`, ...
fn numbered(columns: &[(String, Ty)]) -> Vec<Found> {
    columns
        .iter()
        .enumerate()
        .map(|(i, (n, t))| (n.clone(), format!("o{i}"), *t, None))
        .collect()
}

/// `AS t (a, b)`: the columns under these names.
fn renamed(columns: Vec<(String, Ty)>, alias: Option<&ast::TableAlias>) -> Res<Vec<(String, Ty)>> {
    let Some(a) = alias.filter(|a| !a.columns.is_empty()) else {
        return Ok(columns);
    };
    if a.columns.len() != columns.len() {
        return Err(format!(
            "`{a}` names {} columns, but there are {}",
            a.columns.len(),
            columns.len()
        ));
    }
    Ok(columns
        .into_iter()
        .zip(&a.columns)
        .map(|((_, t), n)| (n.name.value.clone(), t))
        .collect())
}

fn literal(v: &Lit) -> Res<Part> {
    Ok(Part::lit(match v {
        Lit::Null => Value::Null,
        Lit::Boolean(b) => Value::Bool(*b),
        Lit::SingleQuotedString(s) | Lit::NationalStringLiteral(s) => Value::Text(s.clone()),
        Lit::Number(n, _) => {
            if let Ok(i) = n.parse::<i64>() {
                Value::Int(i)
            } else {
                let n = if n.contains(['e', 'E']) {
                    crate::transform::parse_scientific(n)
                } else {
                    // `.5` and `5.`
                    let n = n.trim_end_matches('.');
                    Some(match n.strip_prefix('.') {
                        Some(f) => format!("0.{f}"),
                        None => n.to_string(),
                    })
                };
                n.as_deref()
                    .and_then(Value::decimal)
                    .ok_or_else(|| format!("`{v}` is not a number the sql step can keep"))?
            }
        }
        Lit::Placeholder(p) => {
            return Err(format!(
                "`{p}`: use a parameter of the pipeline, for example ${{MONTH}}"
            ));
        }
        v => return Err(unsupported(format!("`{v}`"))),
    }))
}
