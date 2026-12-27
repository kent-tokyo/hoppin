//! Rule Engine, Rule-based Row Filter, column resorting and number / string
//! conversion.

use super::*;

/// One part of a rule's condition or outcome.
#[derive(Clone, Debug, PartialEq)]
enum Token {
    Column(String),
    Text(String),
    Number(String),
    Word(String),
    Symbol(&'static str),
}

fn refused(rule: &str) -> String {
    format!("the rule `{rule}` is not converted")
}

fn tokens(rule: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = rule.trim_start();
    while let Some(c) = rest.chars().next() {
        let used = if c == '$' || c == '"' {
            let end = rest[1..].find(c).ok_or_else(|| refused(rule))?;
            let inner = rest[1..=end].to_string();
            out.push(if c == '$' {
                // `$${var}$$` is a flow variable.
                if inner.is_empty() || inner.starts_with('{') {
                    return Err(refused(rule));
                }
                Token::Column(inner)
            } else {
                Token::Text(inner)
            });
            end + 2
        } else if let Some(symbol) = ["=>", "<=", ">=", "=", "<", ">", "(", ")"]
            .into_iter()
            .find(|s| rest.starts_with(s))
        {
            out.push(Token::Symbol(symbol));
            symbol.len()
        } else if c.is_ascii_digit() || c == '-' {
            let end = rest[1..]
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .map_or(rest.len(), |i| i + 1);
            let number = &rest[..end];
            number.parse::<f64>().map_err(|_| refused(rule))?;
            out.push(Token::Number(number.to_string()));
            end
        } else if c.is_ascii_alphabetic() {
            let end = rest
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len());
            out.push(Token::Word(rest[..end].to_string()));
            end
        } else {
            return Err(refused(rule));
        };
        rest = rest[used..].trim_start();
    }
    Ok(out)
}

struct Condition<'a> {
    rule: &'a str,
    tokens: &'a [Token],
    at: usize,
    schema: &'a Schema,
}

impl Condition<'_> {
    fn next(&mut self) -> Result<Token, String> {
        let t = self
            .tokens
            .get(self.at)
            .cloned()
            .ok_or_else(|| refused(self.rule))?;
        self.at += 1;
        Ok(t)
    }

    fn word(&mut self, word: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Word(w)) if w == word);
        if found {
            self.at += 1;
        }
        found
    }

    fn any(&mut self) -> Result<String, String> {
        let mut parts = vec![self.all()?];
        while self.word("OR") {
            parts.push(self.all()?);
        }
        Ok(parts.join(" or "))
    }

    fn all(&mut self) -> Result<String, String> {
        let mut parts = vec![self.one()?];
        while self.word("AND") {
            parts.push(self.one()?);
        }
        Ok(parts.join(" and "))
    }

    fn one(&mut self) -> Result<String, String> {
        if self.word("NOT") {
            return Ok(format!("(not {})", self.one()?));
        }
        if self.word("MISSING") {
            let Token::Column(c) = self.next()? else {
                return Err(refused(self.rule));
            };
            return Ok(format!("({} is null)", backtick(&c)?));
        }
        if self.tokens.get(self.at) == Some(&Token::Symbol("(")) {
            self.at += 1;
            let inner = self.any()?;
            if self.next()? != Token::Symbol(")") {
                return Err(refused(self.rule));
            }
            return Ok(format!("({inner})"));
        }
        if self.word("TRUE") && !matches!(self.tokens.get(self.at), Some(Token::Symbol("="))) {
            return Ok("true".into());
        }
        let (left, left_type) = self.operand()?;
        let Token::Symbol(op @ ("=" | "<" | ">" | "<=" | ">=")) = self.next()? else {
            return Err(refused(self.rule));
        };
        let (right, right_type) = self.operand()?;
        let number = |t: Type| matches!(t, Type::Integer | Type::Float);
        if number(left_type) != number(right_type) || left_type == Type::Other {
            return Err(format!(
                "the rule `{}` compares values of different or unknown types",
                self.rule
            ));
        }
        // In the Rule Engine a comparison with a missing value is false.
        Ok(format!("coalesce({left} {op} {right}, false)"))
    }

    fn operand(&mut self) -> Result<(String, Type), String> {
        match self.next()? {
            Token::Column(c) => Ok((backtick(&c)?, column_type(self.schema, &c)?)),
            Token::Text(t) => Ok((format!("'{}'", t.replace('\'', "''")), Type::Text)),
            Token::Number(n) => Ok((n, Type::Float)),
            _ => Err(refused(self.rule)),
        }
    }
}

/// The rules as conditions with their outcomes and the outcomes' type.
fn rules(model: Config, schema: &Schema) -> Result<(Vec<(String, String)>, Type), String> {
    let mut out = Vec::new();
    let mut kind = None;
    for rule in model.array("rules") {
        let rule = rule.trim();
        if rule.is_empty() || rule.starts_with("//") {
            continue;
        }
        let tokens = tokens(rule)?;
        let arrow = tokens
            .iter()
            .position(|t| *t == Token::Symbol("=>"))
            .ok_or_else(|| refused(rule))?;
        let mut condition = Condition {
            rule,
            tokens: &tokens[..arrow],
            at: 0,
            schema,
        };
        let when = condition.any()?;
        if condition.at != arrow {
            return Err(refused(rule));
        }
        let (value, ty) = match &tokens[arrow + 1..] {
            [Token::Column(c)] => (backtick(c)?, column_type(schema, c)?),
            [Token::Text(t)] => (format!("'{}'", t.replace('\'', "''")), Type::Text),
            [Token::Number(n)] if n.contains('.') => (n.clone(), Type::Float),
            [Token::Number(n)] => (n.clone(), Type::Integer),
            [Token::Word(w)] if w == "TRUE" || w == "FALSE" => (w.to_lowercase(), Type::Boolean),
            _ => return Err(refused(rule)),
        };
        if kind.is_some_and(|k| k != ty) {
            return Err("rules with outcomes of different types are not converted".into());
        }
        kind = Some(ty);
        out.push((when, value));
    }
    let kind = kind.ok_or("it has no rules")?;
    Ok((out, kind))
}

fn case(rules: &[(String, String)], otherwise: &str) -> String {
    let whens: Vec<String> = rules
        .iter()
        .map(|(when, value)| format!("when {when} then {value}"))
        .collect();
    format!("case {} else {otherwise} end", whens.join(" "))
}

pub(super) fn rule_engine(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let (rules, ty) = rules(model, &input.schema)?;
    let key = if model.value("append-column").as_deref() == Some("false") {
        "replace-column-name"
    } else {
        "new-column-name"
    };
    let name = model
        .value(key)
        .filter(|n| !n.is_empty())
        .ok_or("the result column has no name")?;
    let code = case(&rules, "null");
    let schema = input.schema.map(|mut s| {
        match s.iter_mut().find(|c| c.0 == name) {
            Some(c) => c.1 = ty,
            None => s.push((name.clone(), ty)),
        }
        s
    });
    let step = out.after(
        &input.step,
        &node.name,
        "calc",
        &[format!("columns = {}", table(&[(name, code)]))],
    );
    Ok((Some(step), schema))
}

pub(super) fn rule_filter(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let (rules, ty) = rules(model, &input.schema)?;
    if ty != Type::Boolean {
        return Err("a row filter's rules must give TRUE or FALSE".into());
    }
    let marker = format!("{} keep", node.name);
    let test = format!("{} test", node.name);
    let matched = case(&rules, "false");
    let keep = if model.value("include").as_deref() == Some("false") {
        format!("case when {matched} then 'n' else 'y' end")
    } else {
        format!("case when {matched} then 'y' else 'n' end")
    };
    let test = out.after(
        &input.step,
        &test,
        "calc",
        &[format!("columns = {}", table(&[(marker.clone(), keep)]))],
    );
    let filtered = format!("{} filter", node.name);
    let filtered = out.after(
        &test,
        &filtered,
        "filter",
        &[format!(
            "condition = {}",
            quote(&format!("{} = 'y'", backtick(&marker)?))
        )],
    );
    let step = out.after(
        &filtered,
        &node.name,
        "remove",
        &[format!("columns = {}", list(&[marker]))],
    );
    Ok((Some(step), input.schema))
}

pub(super) fn resorter(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let schema = input.schema.ok_or("the input's columns are unknown")?;
    let order = model.array("ColumnOrder");
    const REST: &str = "<any unknown new column>";
    let listed = |n: &str| order.iter().any(|o| o == n);
    let mut columns: Vec<(String, Type)> = Vec::new();
    for name in &order {
        if name == REST {
            columns.extend(schema.iter().filter(|c| !listed(&c.0)).cloned());
        } else if let Some(c) = schema.iter().find(|c| c.0 == *name) {
            columns.push(c.clone());
        }
    }
    if !listed(REST) {
        columns.extend(schema.iter().filter(|c| !listed(&c.0)).cloned());
    }
    let names: Vec<String> = columns.iter().map(|c| c.0.clone()).collect();
    let step = out.after(
        &input.step,
        &node.name,
        "select",
        &[format!("columns = {}", list(&names))],
    );
    Ok((Some(step), Some(columns)))
}

/// The columns a conversion node works on: a manual choice among those of
/// the types it accepts.
fn chosen(
    model: Config,
    schema: &[(String, Type)],
    accepts: &[Type],
) -> Result<Vec<String>, String> {
    let filter = model.at("include").ok_or("it has no column choice")?;
    if filter.value("filter-type").is_some_and(|t| t != "STANDARD") {
        return Err("choosing columns by name pattern or type is not converted".into());
    }
    let exclusion = filter.value("enforce_option").as_deref() == Some("EnforceExclusion");
    let included = filter.array("included_names");
    let excluded = filter.array("excluded_names");
    Ok(schema
        .iter()
        .filter(|c| accepts.contains(&c.1))
        .map(|c| c.0.clone())
        .filter(|n| {
            if exclusion {
                !excluded.contains(n)
            } else {
                included.contains(n)
            }
        })
        .collect())
}

pub(super) fn number_to_string(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    let mut schema = input.schema.ok_or("the input's columns are unknown")?;
    let names = chosen(model, &schema, &[Type::Integer, Type::Float])?;
    let mut columns = Vec::new();
    for c in schema.iter_mut().filter(|c| names.contains(&c.0)) {
        // KNIME writes a Double as Java does (`10.0`).
        let code = if c.1 == Type::Float {
            format!("hop_to_string({}, 'java')", backtick(&c.0)?)
        } else {
            format!("to_text({})", backtick(&c.0)?)
        };
        columns.push((c.0.clone(), code));
        c.1 = Type::Text;
    }
    if columns.is_empty() {
        return Ok((Some(input.step), Some(schema)));
    }
    let step = out.after(
        &input.step,
        &node.name,
        "calc",
        &[format!("columns = {}", table(&columns))],
    );
    Ok((Some(step), Some(schema)))
}

pub(super) fn string_to_number(
    node: &Node,
    model: Config,
    input: Input,
    out: &mut Pipeline,
) -> Result<Output, String> {
    if model.value("decimal_separator").is_some_and(|s| s != ".")
        || model
            .value("thousands_separator")
            .is_some_and(|s| !s.is_empty())
        || model.flag("generic_parse")
    {
        return Err("parsing with other number symbols is not converted".into());
    }
    let ty = match model.value("parse_type.cell_class") {
        Some(c) => java_type(&c),
        None => return Err("the target type is missing".into()),
    };
    // As in Java, spaces around a decimal are allowed, around a whole number
    // not.
    let (function, pattern) = match ty {
        Type::Integer => ("to_integer", "^[+-]?[0-9]+$"),
        Type::Float => (
            "to_float",
            "^\\s*[+-]?([0-9]+(\\.[0-9]*)?|\\.[0-9]+)([eE][+-]?[0-9]+)?\\s*$",
        ),
        _ => return Err("this target type is not converted".into()),
    };
    let mut schema = input.schema.ok_or("the input's columns are unknown")?;
    let names = chosen(model, &schema, &[Type::Text])?;
    let fail = model.flag("fail_on_error");
    let mut columns = Vec::new();
    for c in schema.iter_mut().filter(|c| names.contains(&c.0)) {
        let value = backtick(&c.0)?;
        // Hoppin keeps leading zeros as codes; KNIME reads `007` as 7.
        let parsed = format!(
            "{function}(regex_replace({value}, '^([+-]?)0+([0-9])', '${{1}}${{2}}'))",
            value = if ty == Type::Integer {
                value.clone()
            } else {
                format!("trim({value})")
            }
        );
        let code = if fail {
            parsed
        } else {
            format!("case when regexp_like({value}, '{pattern}') then {parsed} else null end")
        };
        columns.push((c.0.clone(), code));
        c.1 = ty;
    }
    if columns.is_empty() {
        return Ok((Some(input.step), Some(schema)));
    }
    let step = out.after(
        &input.step,
        &node.name,
        "calc",
        &[format!("columns = {}", table(&columns))],
    );
    Ok((Some(step), Some(schema)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn condition(rule: &str) -> Result<String, String> {
        let schema = Some(vec![("n".to_string(), Type::Integer)]);
        let all = tokens(rule)?;
        Condition {
            rule,
            tokens: &all,
            at: 0,
            schema: &schema,
        }
        .any()
    }

    #[test]
    fn a_comparison_with_a_missing_value_is_false() {
        assert_eq!(
            condition("NOT $n$ > 2 AND MISSING $n$").unwrap(),
            "(not coalesce(`n` > 2, false)) and (`n` is null)"
        );
    }

    #[test]
    fn refuses_what_is_not_converted() {
        assert!(condition("$n$ LIKE \"a*\"").is_err());
        assert!(condition("$n$ != 1").is_err());
        assert!(condition("$n$ = \"a\"").is_err());
    }
}
