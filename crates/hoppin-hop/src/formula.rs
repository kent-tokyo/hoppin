//! Apache Hop's Formula transform (OpenFormula, as in spreadsheets) turned
//! into Hoppin expressions: `[a] & " " & [b]` → `a || ' ' || b`,
//! `IF([x] > 0; "plus"; "minus")` → `if(x > 0, 'plus', 'minus')`.
//!
//! The common functions are converted; others (NA, IFERROR, REPT, ...)
//! stop the import with their name, so nothing changes meaning silently.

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

    /// Comparison: the lowest precedence.
    fn compare(&mut self) -> Result<String, String> {
        let left = self.concat()?;
        if let Some(o @ ("=" | "<>" | "<" | ">" | "<=" | ">=")) = self.op() {
            self.i += 1;
            let right = self.concat()?;
            return Ok(format!("{left} {o} {right}"));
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
            left = format!("{left} {o} {right}");
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<String, String> {
        let mut left = self.power()?;
        while let Some(o @ ("*" | "/")) = self.op() {
            self.i += 1;
            let right = self.power()?;
            left = format!("{left} {o} {right}");
        }
        Ok(left)
    }

    fn power(&mut self) -> Result<String, String> {
        let mut left = self.unary()?;
        while self.op() == Some("^") {
            self.i += 1;
            let right = self.unary()?;
            left = format!("power({left}, {right})");
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<String, String> {
        match self.op() {
            Some("-") => {
                self.i += 1;
                // In parentheses: `2 * -3` must stay 2 * (0 - 3).
                Ok(format!("(0 - {})", self.unary()?))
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
            v = format!("({v} / 100)");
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
                call(&n, args)
            }
            Some(t) => Err(format!("unexpected {t:?}")),
            None => Err("the formula ends too early".into()),
        }
    }
}

fn call(name: &str, a: Vec<String>) -> Result<String, String> {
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
            Ok(format!("({})", a.join(" + ")))
        }
        "UPPER" => simple("upper", 1..=1),
        "LOWER" => simple("lower", 1..=1),
        "TRIM" => simple("trim", 1..=1),
        "LEN" => simple("length", 1..=1),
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
            Ok(format!("round({}, {})", a[0], a.get(1).map_or("0", |s| s)))
        }
        "ABS" => simple("abs", 1..=1),
        "INT" => simple("floor", 1..=1),
        "MOD" => simple("mod", 2..=2),
        "POWER" => simple("power", 2..=2),
        "ISEVEN" => {
            want(1..=1)?;
            Ok(format!("mod(floor({}), 2) = 0", a[0]))
        }
        "ISODD" => {
            want(1..=1)?;
            Ok(format!("mod(floor({}), 2) <> 0", a[0]))
        }
        // Hop gives a NULL for #N/A.
        "NA" => want(0..=0).map(|_| "null".into()),
        "ISNA" => {
            want(1..=1)?;
            Ok(format!("{} is null", a[0]))
        }
        "IFNA" => simple("coalesce", 2..=2),
        "ISBLANK" => {
            want(1..=1)?;
            Ok(format!("{} is null", a[0]))
        }
        "YEAR" => simple("year", 1..=1),
        "MONTH" => simple("month", 1..=1),
        "DAY" => simple("day", 1..=1),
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
pub fn translate(src: &str) -> Result<String, String> {
    let t = tokens(src)?;
    let mut p = P { t, i: 0 };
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
        assert_eq!(t("IF([one]=[two];[foo];[bar])"), "if(one = two, foo, bar)");
        assert_eq!(
            t("AND([one] <= [two], [foo] <> [bar])"),
            "(one <= two and foo <> bar)"
        );
        assert_eq!(t("[one]+([ten]-[three])"), "one + (ten - three)");
        assert_eq!(t("[three]%"), "(three / 100)");
        assert_eq!(t("2^[n]"), "power(2, n)");
        assert_eq!(
            t("IF(1=2, DATE(2000,1,1), [d])"),
            "if(1 = 2, make_date(2000, 1, 1), d)"
        );
        assert_eq!(t("ISEVEN([n])"), "mod(floor(n), 2) = 0");
        assert_eq!(t("MONTH(TODAY())"), "month(today())");
        assert_eq!(t("[売上 金額]*2"), "`売上 金額` * 2");
        assert_eq!(t("IF(ISNA([p]); \"N\"; [p])"), "if(p is null, 'N', p)");
        assert_eq!(t("NA()"), "null");
        assert_eq!(t("NETWORKDAYS([a]; [b])"), "workdays_between(a, b)");
        assert_eq!(t("SUM(NA(),1)"), "(null + 1)");
        assert!(
            translate("IFERROR(1/0, -1)")
                .unwrap_err()
                .contains("IFERROR")
        );
        assert!(translate("${FORMULA}").unwrap_err().contains("variable"));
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
}
