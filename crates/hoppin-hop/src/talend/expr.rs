//! The small part of Talend's Java expressions that has an exact Hoppin
//! equivalent. Anything else is refused by name, never approximated.

/// What a column reference in an expression stands for.
pub(super) struct Refs<'a> {
    /// `row.column` to the Hoppin column holding it, or `None` if unknown.
    pub column: &'a dyn Fn(&str, &str) -> Option<String>,
    /// Whether `row.column` holds text (Java `+` joins text).
    pub is_text: &'a dyn Fn(&str, &str) -> bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Number(String),
    Name(String),
    Symbol(char),
}

fn tokens(src: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut text = String::new();
            loop {
                match chars.next().ok_or("unterminated text")? {
                    '"' => break,
                    '\\' => text.push(match chars.next().ok_or("unterminated text")? {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        c @ ('\\' | '"' | '\'') => c,
                        c => return Err(format!("the escape \\{c} is not supported")),
                    }),
                    c => text.push(c),
                }
            }
            out.push(Token::Text(text));
        } else if c.is_ascii_digit() {
            let mut n = String::new();
            while let Some(&c) = chars.peek() {
                if !(c.is_ascii_alphanumeric() || c == '.') {
                    break;
                }
                n.push(c);
                chars.next();
            }
            if !n.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return Err(format!("the number `{n}` is not supported"));
            }
            out.push(Token::Number(n));
        } else if c.is_alphabetic() || c == '_' {
            let mut n = String::new();
            while let Some(&c) = chars.peek() {
                if !(c.is_alphanumeric() || c == '_') {
                    break;
                }
                n.push(c);
                chars.next();
            }
            out.push(Token::Name(n));
        } else {
            chars.next();
            out.push(Token::Symbol(c));
        }
    }
    Ok(out)
}

/// A converted expression and whether it is text.
struct Value {
    code: String,
    text: bool,
}

struct Parser<'a, 'r> {
    tokens: Vec<Token>,
    at: usize,
    refs: &'a Refs<'r>,
    depth: usize,
}

fn quote_text(text: &str) -> Result<String, String> {
    if text.contains("${") {
        return Err("text holding `${` is not supported".into());
    }
    Ok(format!("'{}'", text.replace('\'', "''")))
}

impl Parser<'_, '_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn eat(&mut self, symbol: char) -> bool {
        if self.peek() == Some(&Token::Symbol(symbol)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    /// Two symbols written together (`==`, `&&`).
    fn eat2(&mut self, a: char, b: char) -> bool {
        if self.peek() == Some(&Token::Symbol(a))
            && self.tokens.get(self.at + 1) == Some(&Token::Symbol(b))
        {
            self.at += 2;
            true
        } else {
            false
        }
    }

    /// `cond ? a : b`, the loosest binding.
    fn ternary(&mut self) -> Result<Value, String> {
        let condition = self.any()?;
        if !self.eat('?') {
            return Ok(condition);
        }
        let yes = self.ternary()?;
        if !self.eat(':') {
            return Err("`:` is missing".into());
        }
        let no = self.ternary()?;
        Ok(Value {
            code: format!(
                "case when {} then {} else {} end",
                condition.code, yes.code, no.code
            ),
            text: yes.text || no.text,
        })
    }

    fn any(&mut self) -> Result<Value, String> {
        let mut left = self.all()?;
        while self.eat2('|', '|') {
            let right = self.all()?;
            left = truth(format!("{} or {}", left.code, right.code));
        }
        Ok(left)
    }

    fn all(&mut self) -> Result<Value, String> {
        let mut left = self.comparison()?;
        while self.eat2('&', '&') {
            let right = self.comparison()?;
            left = truth(format!("{} and {}", left.code, right.code));
        }
        Ok(left)
    }

    fn comparison(&mut self) -> Result<Value, String> {
        let left = self.sum()?;
        let op = if self.eat2('=', '=') {
            "="
        } else if self.eat2('!', '=') {
            "!="
        } else if self.eat2('<', '=') {
            "<="
        } else if self.eat2('>', '=') {
            ">="
        } else if self.eat('<') {
            "<"
        } else if self.eat('>') {
            ">"
        } else {
            return Ok(left);
        };
        let right = self.sum()?;
        let (code, null) = (left.code.clone(), right.code == "null");
        Ok(truth(match op {
            "=" if null => format!("{code} is null"),
            "!=" if null => format!("{code} is not null"),
            // `==` on Java objects compares references, not values.
            "=" | "!=" if left.text || right.text => {
                return Err("`==` on text compares objects in Java; use equals".into());
            }
            "!=" => format!("({code} != {} or {code} is null)", right.code),
            _ => format!("{code} {op} {}", right.code),
        }))
    }

    fn sum(&mut self) -> Result<Value, String> {
        let mut left = self.product()?;
        loop {
            let op = if self.eat('+') {
                '+'
            } else if self.eat('-') {
                '-'
            } else {
                return Ok(left);
            };
            let right = self.product()?;
            left = if op == '+' && (left.text || right.text) {
                // Java writes a missing value as the text `null`.
                let part = |v: &Value| format!("coalesce(to_text({}), 'null')", v.code);
                Value {
                    code: format!("{} || {}", part(&left), part(&right)),
                    text: true,
                }
            } else if left.text || right.text {
                return Err("`-` on text is not supported".into());
            } else {
                Value {
                    code: format!("{} {op} {}", left.code, right.code),
                    text: false,
                }
            };
        }
    }

    fn product(&mut self) -> Result<Value, String> {
        let mut left = self.unary()?;
        loop {
            if self.eat('*') {
                let right = self.unary()?;
                if left.text || right.text {
                    return Err("`*` on text is not supported".into());
                }
                left = Value {
                    code: format!("{} * {}", left.code, right.code),
                    text: false,
                };
            } else if self.peek() == Some(&Token::Symbol('/')) {
                return Err(
                    "division is not converted: Java's integer and decimal division differ".into(),
                );
            } else {
                return Ok(left);
            }
        }
    }

    fn unary(&mut self) -> Result<Value, String> {
        // Every nesting (parentheses, signs, arguments) passes through here.
        self.depth += 1;
        if self.depth > 100 {
            return Err("the expression is nested too deeply".into());
        }
        let value = self.methods();
        self.depth -= 1;
        value
    }

    fn methods(&mut self) -> Result<Value, String> {
        let mut value = self.atom()?;
        // Methods of Java strings.
        while self.eat('.') {
            let Some(Token::Name(method)) = self.take() else {
                return Err("a method name was expected after `.`".into());
            };
            if !self.eat('(') {
                return Err(format!("the method `{method}` is not supported"));
            }
            if matches!(method.as_str(), "equals" | "equalsIgnoreCase") {
                let other = self.ternary()?;
                if !self.eat(')') {
                    return Err("`)` is missing".into());
                }
                value = truth(if method == "equals" {
                    format!("{} = {}", value.code, other.code)
                } else {
                    format!("lower({}) = lower({})", value.code, other.code)
                });
                continue;
            }
            if method == "startsWith" {
                let other = self.ternary()?;
                if !self.eat(')') {
                    return Err("`)` is missing".into());
                }
                if !value.text || !other.text {
                    return Err(format!("`{method}` needs a text value"));
                }
                value = truth(format!(
                    "left({0}, length({1})) = {1}",
                    value.code, other.code
                ));
                continue;
            }
            let function = match method.as_str() {
                "toUpperCase" => "upper",
                "toLowerCase" => "lower",
                "trim" => "trim",
                _ => return Err(format!("the method `{method}` is not supported")),
            };
            if !self.eat(')') {
                return Err(format!("the method `{method}` is not supported"));
            }
            if !value.text {
                return Err(format!("`{method}` needs a text value"));
            }
            value.code = format!("{function}({})", value.code);
        }
        Ok(value)
    }

    fn atom(&mut self) -> Result<Value, String> {
        match self.take().ok_or("the expression ends early")? {
            Token::Text(t) => Ok(Value {
                code: quote_text(&t)?,
                text: true,
            }),
            Token::Number(n) => Ok(Value {
                code: n,
                text: false,
            }),
            Token::Symbol('(') => {
                let inner = self.ternary()?;
                if !self.eat(')') {
                    return Err("`)` is missing".into());
                }
                Ok(Value {
                    code: format!("({})", inner.code),
                    text: inner.text,
                })
            }
            Token::Symbol('!') => {
                let inner = self.unary()?;
                Ok(truth(format!("not ({})", inner.code)))
            }
            Token::Symbol('-') => {
                let inner = self.unary()?;
                if inner.text {
                    return Err("`-` on text is not supported".into());
                }
                Ok(Value {
                    code: format!("0 - ({})", inner.code),
                    text: false,
                })
            }
            Token::Name(first) if first == "true" || first == "false" => Ok(truth(first)),
            Token::Name(first) if first == "null" => Ok(Value {
                code: "null".into(),
                text: false,
            }),
            Token::Name(first) => {
                if !self.eat('.') {
                    return Err(format!("`{first}` is not supported"));
                }
                let Some(Token::Name(second)) = self.take() else {
                    return Err(format!("`{first}.` needs a name"));
                };
                if self.eat('(') {
                    return self.routine(&first, &second);
                }
                if first == "context" {
                    return Ok(Value {
                        code: format!("'${{{second}}}'"),
                        text: true,
                    });
                }
                let column = (self.refs.column)(&first, &second)
                    .ok_or_else(|| format!("`{first}.{second}` is not an input column"))?;
                Ok(Value {
                    code: column,
                    text: (self.refs.is_text)(&first, &second),
                })
            }
            Token::Symbol(c) => Err(format!("`{c}` is not supported")),
        }
    }
}

fn truth(code: String) -> Value {
    Value { code, text: false }
}

impl Parser<'_, '_> {
    /// The Talend routines with an exact equivalent, after their `(`.
    fn routine(&mut self, class: &str, name: &str) -> Result<Value, String> {
        let refused = || format!("`{class}.{name}(...)` is not supported");
        // Only the parts Java counts as Hoppin does: months start at 0 there.
        if (class, name) == ("TalendDate", "getPartOfDate") {
            let Some(Token::Text(part)) = self.take() else {
                return Err(refused());
            };
            let function = match part.as_str() {
                "YEAR" => "year",
                "DAY_OF_MONTH" => "day",
                _ => return Err(refused()),
            };
            if !self.eat(',') {
                return Err(refused());
            }
            let argument = self.ternary()?;
            if !self.eat(')') {
                return Err(refused());
            }
            return Ok(Value {
                code: format!("{function}({})", argument.code),
                text: false,
            });
        }
        let function = match (class, name) {
            ("StringHandling", "UPCASE") => "upper",
            ("StringHandling", "DOWNCASE") => "lower",
            ("StringHandling", "TRIM") => "trim",
            ("Relational", "ISNULL") => "",
            _ => return Err(refused()),
        };
        let argument = self.ternary()?;
        if !self.eat(')') {
            return Err(refused());
        }
        Ok(if function.is_empty() {
            truth(format!("{} is null", argument.code))
        } else {
            Value {
                code: format!("{function}({})", argument.code),
                text: true,
            }
        })
    }
}

/// Converts a Java expression to a Hoppin expression.
pub(super) fn convert(src: &str, refs: &Refs) -> Result<String, String> {
    let mut parser = Parser {
        tokens: tokens(src)?,
        at: 0,
        refs,
        depth: 0,
    };
    let value = parser.ternary()?;
    if parser.at < parser.tokens.len() {
        return Err("only column values, text, numbers, +, -, *, comparisons and simple text functions are converted".into());
    }
    Ok(value.code)
}

/// A setting written as a Java expression (`"C:/in/" + context.name`),
/// with context values as `${name}` parameters.
pub(super) fn setting(src: &str) -> Result<String, String> {
    let tokens = tokens(src)?;
    let mut out = String::new();
    let mut at = 0;
    loop {
        match tokens.get(at) {
            Some(Token::Text(t)) => {
                if t.contains("${") {
                    return Err("text holding `${` is not supported".into());
                }
                out.push_str(t);
                at += 1;
            }
            Some(Token::Number(n)) => {
                out.push_str(n);
                at += 1;
            }
            Some(Token::Name(n)) if n == "context" => {
                let (Some(Token::Symbol('.')), Some(Token::Name(name))) =
                    (tokens.get(at + 1), tokens.get(at + 2))
                else {
                    return Err("`context` needs a variable name".into());
                };
                out.push_str("${");
                out.push_str(name);
                out.push('}');
                at += 3;
            }
            _ => return Err(format!("`{src}` is Java code that Hoppin cannot work out")),
        }
        match tokens.get(at) {
            None => return Ok(out),
            Some(Token::Symbol('+')) => at += 1,
            _ => return Err(format!("`{src}` is Java code that Hoppin cannot work out")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<String, String> {
        let column = |row: &str, name: &str| (row == "row1").then(|| format!("`{name}`"));
        let is_text = |_: &str, name: &str| name == "name";
        convert(
            src,
            &Refs {
                column: &column,
                is_text: &is_text,
            },
        )
    }

    #[test]
    fn converts_the_safe_subset() {
        assert_eq!(run("row1.qty * 2 + 1").unwrap(), "`qty` * 2 + 1");
        assert_eq!(run("row1.name.toUpperCase()").unwrap(), "upper(`name`)");
        assert_eq!(
            run("row1.name+\"_x\"").unwrap(),
            "coalesce(to_text(`name`), 'null') || coalesce(to_text('_x'), 'null')"
        );
    }

    #[test]
    fn converts_conditions() {
        assert_eq!(
            run("row1.name.equals(\"UK\") && !Relational.ISNULL(row1.qty) ? 1 : 2").unwrap(),
            "case when `name` = 'UK' and not (`qty` is null) then 1 else 2 end"
        );
    }

    #[test]
    fn refuses_what_it_cannot_match() {
        for src in [
            "row1.qty / 2",
            "TalendDate.getCurrentDate()",
            "row2.name",
            "row1.name == \"a\"",
            "Var.total",
        ] {
            assert!(run(src).is_err(), "{src}");
        }
    }

    #[test]
    fn settings_join_text_and_context() {
        assert_eq!(
            setting("\"a/\"+context.dir+\".csv\"").unwrap(),
            "a/${dir}.csv"
        );
        assert!(setting("(String)globalMap.get(\"x\")").is_err());
    }
}
