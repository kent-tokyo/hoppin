//! Whether an expression converted earlier lost brackets: it reads the same,
//! operator by operator, but groups differently. What a later converter
//! writes around the operators (`hop_js('mul', ..)`, conversions of types)
//! is looked through.

use hoppin_engine::expr::{Arith, Expr, Op, TextOp};

#[derive(Debug, PartialEq)]
enum Node {
    /// A column or a value.
    Leaf(String),
    /// An operator between its parts.
    Infix(&'static str, Vec<Node>),
    /// A function, `not`, a `case` and so on.
    Apply(String, Vec<Node>),
}

impl Node {
    /// The parts in the order they are written, without the grouping.
    fn flat(&self, out: &mut Vec<String>) {
        match self {
            Node::Leaf(s) => out.push(s.clone()),
            Node::Infix(op, parts) => {
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        out.push((*op).to_string());
                    }
                    p.flat(out);
                }
            }
            Node::Apply(name, parts) => {
                out.push(format!("{name}("));
                for p in parts {
                    p.flat(out);
                    out.push(",".into());
                }
                out.push(")".into());
            }
        }
    }
}

/// Parts joined by `op`, with those of the same operator taken up: brackets
/// that only regroup `and`, `or` or `+` are not told apart.
fn joined(op: &'static str, parts: impl IntoIterator<Item = Node>) -> Node {
    let mut all = Vec::new();
    for p in parts {
        match p {
            Node::Infix(o, inner) if o == op => all.extend(inner),
            p => all.push(p),
        }
    }
    Node::Infix(op, all)
}

fn operator(op: &'static str, a: Node, b: Node) -> Node {
    if matches!(op, "+" | "and" | "or") {
        joined(op, [a, b])
    } else {
        Node::Infix(op, vec![a, b])
    }
}

fn arithmetic(op: Arith) -> &'static str {
    match op {
        Arith::Add => "+",
        Arith::Sub => "-",
        Arith::Mul => "*",
        Arith::Div => "/",
        Arith::Rem => "%",
    }
}

fn comparison(op: Op) -> &'static str {
    match op {
        Op::Eq => "=",
        Op::Ne => "!=",
        Op::Lt => "<",
        Op::Le => "<=",
        Op::Gt => ">",
        Op::Ge => ">=",
    }
}

fn node(e: &Expr) -> Node {
    let all = |es: &[Expr]| es.iter().map(node).collect::<Vec<_>>();
    match e {
        Expr::Lit(v) => Node::Leaf(format!("{v:?}")),
        Expr::Col(name) | Expr::Idx(_, name, _) => Node::Leaf(format!("`{name}`")),
        Expr::Neg(x) => Node::Apply("-".into(), vec![node(x)]),
        Expr::Not(x) => Node::Apply("not".into(), vec![node(x)]),
        Expr::Arith(a, op, b) => operator(arithmetic(*op), node(a), node(b)),
        Expr::Concat(es) => joined("+", all(es)),
        Expr::Compare(a, op, b) => operator(comparison(*op), node(a), node(b)),
        Expr::And(es) => joined("and", all(es)),
        Expr::Or(es) => joined("or", all(es)),
        Expr::IsNull(x, not) => Node::Apply(format!("is null {not}"), vec![node(x)]),
        Expr::In(x, list, not) => {
            let mut parts = vec![node(x)];
            parts.extend(all(list));
            Node::Apply(format!("in {not}"), parts)
        }
        Expr::Text(a, op, b, not) => {
            let op: &TextOp = op;
            Node::Apply(format!("{op:?} {not}"), vec![node(a), node(b)])
        }
        Expr::Call(f, args) => call(f.name(), args),
        Expr::Case(arms, other) => {
            // `String(x)` of 0.8.16: `case when x is null then 'null' else
            // to_text(x) end`.
            if let ([(Expr::IsNull(x, false), _)], Some(other)) = (arms.as_slice(), other)
                && node(x) == node(other)
            {
                return node(x);
            }
            let mut parts = Vec::new();
            for (when, then) in arms {
                parts.push(node(when));
                parts.push(node(then));
            }
            parts.extend(other.as_deref().map(node));
            Node::Apply("case".into(), parts)
        }
    }
}

fn call(name: &str, args: &[Expr]) -> Node {
    match (name, args) {
        ("hop_empty_to_null" | "to_number" | "to_text", [x]) => node(x),
        // An Integer field of 0.8.16: `round(to_number(x), 0)`.
        ("round", [x @ Expr::Call(f, _), _]) if f.name() == "to_number" => node(x),
        ("hop_js", [Expr::Lit(op), rest @ ..]) => hop_js(&op.to_string(), rest),
        _ => Node::Apply(name.into(), args.iter().map(node).collect()),
    }
}

fn hop_js(op: &str, args: &[Expr]) -> Node {
    let infix = match op {
        "add" => "+",
        "sub" => "-",
        "mul" => "*",
        "div" => "/",
        "mod" => "%",
        "eq" | "seq" => "=",
        "ne" | "sne" => "!=",
        "lt" => "<",
        "le" => "<=",
        "gt" => ">",
        "ge" => ">=",
        "and" => "and",
        "or" => "or",
        _ => "",
    };
    match (infix, args) {
        ("", [x, ..]) => match op {
            "neg" => Node::Apply("-".into(), vec![node(x)]),
            "round" | "floor" | "ceil" | "abs" => Node::Apply(op.into(), vec![node(x)]),
            // Conversions of types and `truthy`.
            _ => node(x),
        },
        (_, [a, b, ..]) => operator(infix, node(a), node(b)),
        _ => Node::Apply(op.into(), args.iter().map(node).collect()),
    }
}

/// Whether `new` is `old` with brackets that `old` does not have.
pub(super) fn lost(old: &str, new: &str) -> bool {
    let parse = |s: &str| hoppin_engine::expr::parse(s).ok().map(|e| node(&e));
    let (Some(old), Some(new)) = (parse(old), parse(new)) else {
        return false;
    };
    let (mut a, mut b) = (Vec::new(), Vec::new());
    old.flat(&mut a);
    new.flat(&mut b);
    old != new && a == b
}

/// Whether any setting of the line `new` of a definition lost brackets in
/// the line `old`.
pub(super) fn lost_in_line(old: &str, new: &str) -> bool {
    let (Ok(old), Ok(new)) = (
        toml::from_str::<toml::Table>(old),
        toml::from_str::<toml::Table>(new),
    ) else {
        return false;
    };
    tables(&old, &new)
}

fn tables(old: &toml::Table, new: &toml::Table) -> bool {
    new.iter().any(|(key, new)| match (old.get(key), new) {
        (Some(toml::Value::String(a)), toml::Value::String(b)) => lost(a, b),
        (Some(toml::Value::Table(a)), toml::Value::Table(b)) => tables(a, b),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::lost;

    #[test]
    fn only_grouping_that_went_away_counts() {
        for (old, new) in [
            ("a + 1 * 2", "(a + 1) * 2"),
            (
                "round(to_number(a + 0 * b), 0)",
                "hop_js('to_integer', hop_js('mul', hop_js('add', hop_empty_to_null(a), 0), b))",
            ),
            (
                "round(a - 1 / 2)",
                "hop_js('round', hop_js('div', hop_js('sub', a, 1), 2))",
            ),
            ("a > 1 or b > 2 and a < 9", "(a > 1 or b > 2) and a < 9"),
        ] {
            assert!(lost(old, new), "{old} / {new}");
        }
        for (old, new) in [
            // Brackets that were kept, in either form of the converter.
            ("(a + 1) * 2", "hop_js('mul', hop_js('add', a, 1), 2)"),
            ("a || ' ' || b", "hop_js('add', a, hop_js('add', ' ', b))"),
            (
                "case when a is null then 'null' else to_text(a) end",
                "hop_js('str', a)",
            ),
            // Another formula is not a lost bracket.
            ("a + 1 * 2", "a + 3"),
        ] {
            assert!(!lost(old, new), "{old} / {new}");
        }
    }
}
