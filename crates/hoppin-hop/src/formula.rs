//! Apache Hop's Formula transform (OpenFormula, as in spreadsheets) turned
//! into Hoppin expressions: `[a] & " " & [b]` → `a || ' ' || b`,
//! `IF([x] > 0; "plus"; "minus")` → `if(x > 0, 'plus', 'minus')`.
//!
//! Common functions are converted; unsupported functions and cases whose
//! blank / #N/A behavior cannot be represented stop the import with a reason.

use crate::import::column;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Field(String),
    Text(String),
    Num(String),
    Name(String),
    Op(&'static str),
    Open,
    Close,
    Sep,
}

fn tokens(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let cs: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '[' => {
                let end = cs[i..]
                    .iter()
                    .position(|&c| c == ']')
                    .ok_or("a field name in [ ] is not closed")?;
                let name: String = cs[i + 1..i + end].iter().collect();
                // `[.field]` is the same field.
                out.push(Tok::Field(name.trim_start_matches('.').to_string()));
                i += end + 1;
            }
            '"' => {
                let mut t = String::new();
                i += 1;
                loop {
                    match cs.get(i) {
                        None => return Err("a text in \" \" is not closed".into()),
                        Some('"') if cs.get(i + 1) == Some(&'"') => {
                            t.push('"');
                            i += 2;
                        }
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some(&c) => {
                            t.push(c);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::Text(t));
            }
            '0'..='9' | '.' => {
                let start = i;
                while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.') {
                    i += 1;
                }
                if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                    i += 1;
                    if i < cs.len() && (cs[i] == '+' || cs[i] == '-') {
                        i += 1;
                    }
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                out.push(Tok::Num(cs[start..i].iter().collect()));
            }
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            ',' | ';' => {
                out.push(Tok::Sep);
                i += 1;
            }
            '<' | '>' | '=' | '+' | '-' | '*' | '/' | '^' | '&' | '%' => {
                let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
                let op = match two.as_str() {
                    "<=" => "<=",
                    ">=" => ">=",
                    "<>" => "<>",
                    _ => match c {
                        '<' => "<",
                        '>' => ">",
                        '=' => "=",
                        '+' => "+",
                        '-' => "-",
                        '*' => "*",
                        '/' => "/",
                        '^' => "^",
                        '&' => "&",
                        _ => "%",
                    },
                };
                i += op.len();
                out.push(Tok::Op(op));
            }
            c if c.is_alphabetic() || c == '_' || c == '$' || c == '{' => {
                let start = i;
                while i < cs.len() && (cs[i].is_alphanumeric() || "_.${}".contains(cs[i])) {
                    i += 1;
                }
                out.push(Tok::Name(cs[start..i].iter().collect()));
            }
            c => return Err(format!("the character `{c}` is not understood")),
        }
    }
    Ok(out)
}

struct P {
    t: Vec<Tok>,
    i: usize,
    set_na: bool,
    fields: std::collections::HashSet<String>,
    depth: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }

    fn op(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    /// A blank input field behaves as zero in Hop arithmetic unless the
    /// formula's #N/A option is enabled. NA() remains an error/NULL.
    fn numeric_operand(&self, value: String) -> String {
        let mut inner = value.as_str();
        while let Some(unwrapped) = inner.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
            inner = unwrapped.trim();
        }
        if !self.set_na && self.fields.contains(inner) {
            format!("coalesce({value}, 0)")
        } else {
            value
        }
    }

    /// Comparison: the lowest precedence.
    fn compare(&mut self) -> Result<String, String> {
        let left = self.concat()?;
        if let Some(o @ ("=" | "<>" | "<" | ">" | "<=" | ">=")) = self.op() {
            self.i += 1;
            let right = self.concat()?;
            let na = if self.set_na { ", true" } else { "" };
            return Ok(format!("hop_compare({left}, '{o}', {right}{na})"));
        }
        Ok(left)
    }

    fn concat(&mut self) -> Result<String, String> {
        let mut parts = vec![self.additive()?];
        while self.op() == Some("&") {
            self.i += 1;
            parts.push(self.additive()?);
        }
        Ok(if parts.len() == 1 {
            parts.pop().expect("one")
        } else {
            format!("concat({})", parts.join(", "))
        })
    }

    fn additive(&mut self) -> Result<String, String> {
        let mut left = self.term()?;
        while let Some(o @ ("+" | "-")) = self.op() {
            self.i += 1;
            let right = self.term()?;
            use hoppin_core::data::{DataType, Value};
            use hoppin_engine::expr::{Expr, parse};
            let a = parse(&left).ok();
            let b = parse(&right).ok();
            let date = |expr: &Option<Expr>| {
                expr.as_ref()
                    .is_some_and(|e| matches!(e.data_type(), DataType::Date | DataType::Timestamp))
            };
            let whole = |expr: &Option<Expr>| match expr {
                Some(Expr::Lit(Value::Int(n))) => Some(*n),
                _ => None,
            };
            left = if date(&a) || date(&b) {
                match (a.as_ref().map(Expr::data_type), b.as_ref().map(Expr::data_type), o) {
                    (Some(DataType::Date), Some(DataType::Date), "-") => format!("days_between({right}, {left})"),
                    (Some(DataType::Date), _, "+" | "-") if whole(&b).is_some() => {
                        let days = whole(&b).expect("checked");
                        let days = if o == "-" { days.checked_neg().ok_or("date offset is out of range")? } else { days };
                        format!("add_days({left}, {days})")
                    }
                    (_, Some(DataType::Date), "+") if whole(&a).is_some() => format!("add_days({right}, {})", whole(&a).expect("checked")),
                    _ => return Err("date arithmetic supports only whole-day literals and differences between dates".into()),
                }
            } else {
                format!(
                    "{} {o} {}",
                    self.numeric_operand(left),
                    self.numeric_operand(right)
                )
            };
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<String, String> {
        let mut left = self.power()?;
        while let Some(o @ ("*" | "/")) = self.op() {
            self.i += 1;
            let right = self.power()?;
            left = format!(
                "{} {o} {}",
                self.numeric_operand(left),
                self.numeric_operand(right)
            );
        }
        Ok(left)
    }

    fn power(&mut self) -> Result<String, String> {
        let mut left = self.unary()?;
        while self.op() == Some("^") {
            self.i += 1;
            let right = self.unary()?;
            left = format!(
                "power({}, {})",
                self.numeric_operand(left),
                self.numeric_operand(right)
            );
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<String, String> {
        // Every nesting (parentheses, calls, signs) passes through here.
        self.depth += 1;
        if self.depth > 100 {
            return Err("the formula is nested too deeply".into());
        }
        let e = self.signed();
        self.depth -= 1;
        e
    }

    fn signed(&mut self) -> Result<String, String> {
        match self.op() {
            Some("-") => {
                self.i += 1;
                // In parentheses: `2 * -3` must stay 2 * (0 - 3).
                let value = self.unary()?;
                Ok(format!("(0 - {})", self.numeric_operand(value)))
            }
            Some("+") => {
                self.i += 1;
                self.unary()
            }
            _ => self.percent(),
        }
    }

    fn percent(&mut self) -> Result<String, String> {
        let mut v = self.atom()?;
        while self.op() == Some("%") {
            self.i += 1;
            // In parentheses: `10 / 5%` must stay 10 / (5 / 100).
            v = format!("({} / 100)", self.numeric_operand(v));
        }
        Ok(v)
    }

    fn atom(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Field(f)) => Ok(column(&f)),
            Some(Tok::Text(t)) => Ok(format!("'{}'", t.replace('\'', "''"))),
            Some(Tok::Num(n)) => Ok(n),
            Some(Tok::Open) => {
                let inner = self.compare()?;
                match self.next() {
                    Some(Tok::Close) => Ok(format!("({inner})")),
                    _ => Err("a ( is not closed".into()),
                }
            }
            Some(Tok::Name(n)) => {
                if self.peek() != Some(&Tok::Open) {
                    return match n.to_ascii_uppercase().as_str() {
                        "TRUE" => Ok("true".into()),
                        "FALSE" => Ok("false".into()),
                        _ if n.starts_with("${") => Err(format!(
                            "the formula comes from the variable {n}; write the formula itself"
                        )),
                        _ => Err(format!(
                            "`{n}` is not understood (fields are written [name])"
                        )),
                    };
                }
                self.i += 1;
                let mut args = Vec::new();
                if self.peek() == Some(&Tok::Close) {
                    self.i += 1;
                } else {
                    loop {
                        args.push(self.compare()?);
                        match self.next() {
                            Some(Tok::Sep) => continue,
                            Some(Tok::Close) => break,
                            _ => return Err(format!("the arguments of {n}( are not closed")),
                        }
                    }
                }
                call(&n, args, self.set_na, &self.fields)
            }
            Some(t) => Err(format!("unexpected {t:?}")),
            None => Err("the formula ends too early".into()),
        }
    }
}

fn call(
    name: &str,
    a: Vec<String>,
    set_na: bool,
    fields: &std::collections::HashSet<String>,
) -> Result<String, String> {
    let upper = name.to_ascii_uppercase();
    let n = a.len();
    let want = |k: std::ops::RangeInclusive<usize>| -> Result<(), String> {
        if k.contains(&n) {
            Ok(())
        } else {
            Err(format!("{upper}() with {n} arguments"))
        }
    };
    let simple = |f: &str, k: std::ops::RangeInclusive<usize>| -> Result<String, String> {
        want(k)?;
        Ok(format!("{f}({})", a.join(", ")))
    };
    // A blank field is zero (or empty text), unless #N/A is on.
    let or = |value: &str, blank: &str| {
        let inner = value.trim_start_matches('(').trim_end_matches(')').trim();
        if !set_na && fields.contains(inner) {
            format!("coalesce({value}, {blank})")
        } else {
            value.to_string()
        }
    };
    let literal =
        |s: &str| s.starts_with('\'') || matches!(s, "true" | "false") || s.parse::<f64>().is_ok();
    match upper.as_str() {
        "IF" => {
            want(2..=3)?;
            let other = a.get(2).cloned().unwrap_or_else(|| "false".into());
            Ok(format!("if({}, {}, {other})", a[0], a[1]))
        }
        "AND" | "OR" => {
            want(1..=64)?;
            let op = if upper == "AND" { " and " } else { " or " };
            Ok(format!("({})", a.join(op)))
        }
        "IFERROR" => {
            want(2..=2)?;
            Ok(format!("if_error({}, {})", a[0], a[1]))
        }
        "NOT" => {
            want(1..=1)?;
            Ok(format!("not ({})", a[0]))
        }
        "TRUE" => want(0..=0).map(|_| "true".into()),
        "FALSE" => want(0..=0).map(|_| "false".into()),
        "CONCATENATE" => simple("concat", 1..=64),
        // An empty (NA) argument makes the sum empty, as in Hop.
        "SUM" => {
            want(1..=64)?;
            let values: Vec<String> = a
                .iter()
                .map(|value| {
                    if !set_na && fields.contains(value) {
                        format!("coalesce({value}, 0)")
                    } else {
                        value.clone()
                    }
                })
                .collect();
            Ok(format!("({})", values.join(" + ")))
        }
        "UPPER" => simple("upper", 1..=1),
        "LOWER" => simple("lower", 1..=1),
        "TRIM" => simple("trim", 1..=1),
        // A blank is 0 to Hop's formulas.
        "LEN" => {
            want(1..=1)?;
            Ok(format!("coalesce(length({}), 0)", or(&a[0], "''")))
        }
        "LEFT" => {
            want(1..=2)?;
            Ok(format!("left({}, {})", a[0], a.get(1).map_or("1", |s| s)))
        }
        "RIGHT" => {
            want(1..=2)?;
            Ok(format!("right({}, {})", a[0], a.get(1).map_or("1", |s| s)))
        }
        "MID" => simple("substr", 3..=3),
        "SUBSTITUTE" => simple("replace", 3..=3),
        "ROUND" => {
            want(1..=2)?;
            let places = a.get(1).map_or("0", |s| s);
            Ok(format!("round({}, {places})", or(&a[0], "0")))
        }
        "ABS" => {
            want(1..=1)?;
            Ok(format!("abs({})", or(&a[0], "0")))
        }
        "INT" => {
            want(1..=1)?;
            Ok(format!("floor({})", or(&a[0], "0")))
        }
        // The result takes the divisor's sign, as in a spreadsheet.
        "MOD" => {
            want(2..=2)?;
            let (x, y) = (or(&a[0], "0"), or(&a[1], "0"));
            Ok(format!("mod(mod({x}, {y}) + {y}, {y})"))
        }
        "POWER" => simple("power", 2..=2),
        "ISEVEN" => {
            want(1..=1)?;
            Ok(format!("mod(round_down({}, 0), 2) = 0", a[0]))
        }
        "ISODD" => {
            want(1..=1)?;
            Ok(format!("mod(round_down({}, 0), 2) <> 0", a[0]))
        }
        // Hop gives a NULL for #N/A.
        "NA" => want(0..=0).map(|_| "null".into()),
        "ISNA" => {
            want(1..=1)?;
            if a[0] == "null" {
                Ok("true".into())
            } else if fields.contains(&a[0]) {
                Ok(if set_na {
                    format!("{} is null", a[0])
                } else {
                    format!("(false and ({} is null))", a[0])
                })
            } else if literal(&a[0]) {
                Ok("false".into())
            } else {
                Err("ISNA of a computed value cannot distinguish blank from #N/A yet".into())
            }
        }
        "IFNA" => {
            want(2..=2)?;
            if a[0] == "null" {
                Ok(a[1].clone())
            } else if fields.contains(&a[0]) {
                Ok(if set_na {
                    format!("coalesce({}, {})", a[0], a[1])
                } else {
                    a[0].clone()
                })
            } else if literal(&a[0]) {
                Ok(a[0].clone())
            } else {
                Err("IFNA of a computed value cannot distinguish blank from #N/A yet".into())
            }
        }
        "ISBLANK" => {
            want(1..=1)?;
            if a[0] == "null" {
                Ok("false".into())
            } else if fields.contains(&a[0]) {
                Ok(if set_na {
                    format!("(false and ({} is null))", a[0])
                } else {
                    format!("{} is null", a[0])
                })
            } else if literal(&a[0]) {
                Ok("false".into())
            } else {
                Err("ISBLANK of a computed value is not supported yet".into())
            }
        }
        // Day 0 of a spreadsheet is 1900-01-00.
        "YEAR" | "MONTH" | "DAY" => {
            want(1..=1)?;
            let (function, blank) = match name {
                "YEAR" => ("year", "1900"),
                "MONTH" => ("month", "1"),
                _ => ("day", "0"),
            };
            Ok(if fields.contains(&a[0]) {
                format!("coalesce({function}({}), {blank})", a[0])
            } else {
                format!("{function}({})", a[0])
            })
        }
        "HOUR" => simple("hour", 1..=1),
        "MINUTE" => simple("minute", 1..=1),
        "SECOND" => simple("second", 1..=1),
        "TODAY" => simple("today", 0..=0),
        "NOW" => simple("now", 0..=0),
        "DATE" => simple("make_date", 3..=3),
        // Working days from start to end, both counted (no holiday list).
        "NETWORKDAYS" => simple("workdays_between", 2..=2),
        _ => Err(format!("function {upper}() is not supported yet")),
    }
}

/// One Formula expression as a Hoppin expression.
#[cfg(test)]
fn translate(src: &str) -> Result<String, String> {
    translate_with_na(src, true)
}

pub fn translate_with_na(src: &str, set_na: bool) -> Result<String, String> {
    let t = tokens(src)?;
    let fields = t
        .iter()
        .filter_map(|t| match t {
            Tok::Field(name) => Some(column(name)),
            _ => None,
        })
        .collect();
    let mut p = P {
        t,
        i: 0,
        set_na,
        fields,
        depth: 0,
    };
    let e = p.compare()?;
    if p.i < p.t.len() {
        return Err(format!("unexpected {:?} after the formula", p.t[p.i]));
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::translate;

    #[test]
    fn formulas() {
        let t = |s| translate(s).unwrap();
        assert_eq!(t("[foo] & \" - \" & [bar]"), "concat(foo, ' - ', bar)");
        assert_eq!(
            t("IF([one]=[two];[foo];[bar])"),
            "if(hop_compare(one, '=', two, true), foo, bar)"
        );
        assert_eq!(
            t("AND([one] <= [two], [foo] <> [bar])"),
            "(hop_compare(one, '<=', two, true) and hop_compare(foo, '<>', bar, true))"
        );
        assert_eq!(t("[one]+([ten]-[three])"), "one + (ten - three)");
        assert_eq!(t("[three]%"), "(three / 100)");
        assert_eq!(t("2^[n]"), "power(2, n)");
        assert_eq!(
            t("IF(1=2, DATE(2000,1,1), [d])"),
            "if(hop_compare(1, '=', 2, true), make_date(2000, 1, 1), d)"
        );
        assert_eq!(t("ISEVEN([n])"), "mod(round_down(n, 0), 2) = 0");
        assert_eq!(t("MONTH(TODAY())"), "month(today())");
        assert_eq!(t("[売上 金額]*2"), "`売上 金額` * 2");
        assert_eq!(t("IF(ISNA([p]); \"N\"; [p])"), "if(p is null, 'N', p)");
        assert_eq!(t("NA()"), "null");
        assert_eq!(t("NETWORKDAYS([a]; [b])"), "workdays_between(a, b)");
        assert_eq!(t("SUM(NA(),1)"), "(null + 1)");
        assert_eq!(t("IFERROR(1/0, -1)"), "if_error(1 / 0, (0 - 1))");
        assert!(translate("${FORMULA}").unwrap_err().contains("variable"));
    }

    #[test]
    fn even_and_odd_truncate_negative_fractions_toward_zero() {
        use hoppin_core::data::{DataType, Field, Schema, Value};
        let schema = Schema::new(vec![Field::new("n", DataType::Float)]);
        for (n, even) in [
            (-3.9, false),
            (-2.9, true),
            (-0.9, true),
            (0.9, true),
            (2.9, true),
            (3.9, false),
        ] {
            for (function, expected) in [("ISEVEN", even), ("ISODD", !even)] {
                let translated = translate(&format!("{function}([n])")).unwrap();
                let mut expr = hoppin_engine::expr::parse(&translated).unwrap();
                expr.resolve(&schema).unwrap();
                assert_eq!(
                    expr.value(&[Value::Float(n)]).unwrap().into_owned(),
                    Value::Bool(expected),
                    "{function}({n})"
                );
            }
        }
    }

    #[test]
    fn date_arithmetic_uses_calendar_days() {
        use hoppin_core::data::{DataType, Schema, Value};
        let evaluate = |source: &str| {
            let translated = translate(source).unwrap();
            let mut expression = hoppin_engine::expr::parse(&translated).unwrap();
            expression.resolve(&Schema::new(vec![])).unwrap();
            (
                expression.data_type(),
                expression.value(&[]).unwrap().into_owned(),
            )
        };
        assert_eq!(
            evaluate("DATE(2024,2,28)+1"),
            (
                DataType::Date,
                Value::Date(hoppin_core::date::Date::new(2024, 2, 29).unwrap())
            )
        );
        assert_eq!(
            evaluate("1+DATE(2024,2,28)").1,
            Value::Date(hoppin_core::date::Date::new(2024, 2, 29).unwrap())
        );
        assert_eq!(evaluate("DATE(2024,3,1)-DATE(2024,2,28)").1, Value::Int(2));
        assert!(translate("TODAY()+1.5").unwrap_err().contains("whole-day"));
        assert!(
            translate("NOW()-TODAY()")
                .unwrap_err()
                .contains("whole-day")
        );
        assert!(translate("TODAY()+[n]").unwrap_err().contains("whole-day"));
    }

    #[test]
    fn blank_fields_and_na_are_distinct_in_hop_formulas() {
        use super::translate_with_na;
        use hoppin_core::data::{DataType, Field, Schema, Value};
        let schema = Schema::new(vec![Field::new("n", DataType::Integer)]);
        let eval = |source: &str, set_na: bool| {
            let translated = translate_with_na(source, set_na).unwrap();
            let mut expr = hoppin_engine::expr::parse(&translated).unwrap();
            expr.resolve(&schema).unwrap();
            expr.value(&[Value::Null]).unwrap().into_owned()
        };
        assert_eq!(eval("([n]) / 2", false).to_string(), "0");
        assert_eq!(eval("([n]) / 2", true), Value::Null);
        assert_eq!(eval("ISNA([n])", false), Value::Bool(false));
        assert_eq!(eval("ISNA([n])", true), Value::Bool(true));
        assert_eq!(eval("ISNA(NA())", false), Value::Bool(true));
        assert_eq!(eval("ISBLANK([n])", false), Value::Bool(true));
        assert_eq!(eval("SUM([n], 2)", false).to_string(), "2");
        assert_eq!(eval("ISNA(1)", false), Value::Bool(false));
        let missing = translate_with_na("ISNA([missing])", false).unwrap();
        assert!(
            hoppin_engine::expr::parse(&missing)
                .unwrap()
                .resolve(&schema)
                .is_err()
        );
        assert!(translate_with_na("ISNA(IF([n] > 1, NA(), [n]))", false).is_err());
    }

    /// Unary minus and `%` keep their precedence: each translation is
    /// evaluated with Hoppin's expressions (price 100, quantity 3).
    #[test]
    fn unary_minus_and_percent_keep_precedence() {
        use hoppin_core::data::{DataType, Field, Schema, Value};
        let schema = Schema::new(vec![
            Field::new("単価", DataType::Integer),
            Field::new("数量", DataType::Integer),
        ]);
        let row = [Value::Int(100), Value::Int(3)];
        let eval = |f: &str| -> String {
            let e = translate(f).unwrap();
            let mut x = hoppin_engine::expr::parse(&e).unwrap();
            x.resolve(&schema).unwrap();
            let v = x.value(&row).unwrap().into_owned();
            let s = v.to_string();
            // 200.00 and 200 are the same number.
            let s = if s.contains('.') {
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            } else {
                s
            };
            format!("{f} = {s} ({e})")
        };
        for (f, want) in [
            ("2 * -3", "-6"),
            ("2 - -3", "5"),
            ("10 / 5%", "200"),
            ("2 * (-3)", "-6"),
            ("10 / (5%)", "200"),
            ("[単価] * -[数量]", "-300"),
            ("-2 * 3", "-6"),
            ("-2^2", "4"),
            ("50% * 4", "2"),
            ("-[単価]%", "-1"),
            ("1 - -[数量] * 2", "7"),
        ] {
            let got = eval(f);
            assert!(
                got.starts_with(&format!("{f} = {want} (")),
                "{got}, want {want}"
            );
        }
    }

    #[test]
    fn formulas_nested_too_deeply_are_refused() {
        let deep = |n| format!("{}1{}", "(".repeat(n), ")".repeat(n));
        assert!(translate(&deep(100_000)).is_err());
        assert!(translate(&deep(50)).is_ok());
    }
}
