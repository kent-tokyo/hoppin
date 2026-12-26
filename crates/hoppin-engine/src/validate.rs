//! The `validate` step: rules per column; a row that breaks one is
//! rejected with the column and the reason (to the error route, if there
//! is one).

use std::cmp::Ordering;
use std::str::FromStr;

use hoppin_core::data::{DataError, DataType, Location, Row, Schema, Value};
use hoppin_core::number::parse_number;
use regex::Regex;
use rust_decimal::Decimal;

use crate::spill::cmp_values;
use crate::transform::{Outcome, Transform, cast};

/// The rules for one column, as written in the definition.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rule {
    pub column: String,
    /// The value must not be empty.
    pub required: bool,
    /// Only NULL (or an empty string, as in Hop) is allowed.
    pub only_null: bool,
    /// The value must convert to this type.
    pub ty: Option<DataType>,
    pub min: Option<String>,
    pub max: Option<String>,
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
    /// Regular expression the whole value must match.
    pub pattern: Option<String>,
    /// Reject values beginning or ending with these literal strings.
    /// Regular expression the whole value must not match.
    pub not_pattern: Option<String>,
    pub not_starts_with: Option<String>,
    pub not_ends_with: Option<String>,
    /// The value must be one of these.
    pub allowed: Vec<String>,
    /// The reason given when the value breaks a rule, instead of one that
    /// names the rule.
    pub message: Option<String>,
}

/// A bound, ready to compare.
enum Bound {
    Number(Decimal),
    Value(Value),
}

struct Checked {
    rule: Rule,
    index: usize,
    min: Option<Bound>,
    max: Option<Bound>,
    pattern: Option<Regex>,
    not_pattern: Option<Regex>,
}

pub struct Validate {
    rules: Vec<Rule>,
    /// Report every broken rule of a row, not only the first.
    all: bool,
    checked: Vec<Checked>,
}

impl Validate {
    pub fn new(rules: Vec<Rule>, all: bool) -> Validate {
        Validate {
            rules,
            all,
            checked: Vec::new(),
        }
    }
}

fn number(s: &str) -> Option<Decimal> {
    Decimal::from_str(&parse_number(s.trim())?).ok()
}

fn bound(text: &str, rule: &Rule, column_ty: DataType) -> Result<Bound, String> {
    let ty = rule.ty.unwrap_or(column_ty);
    if ty == DataType::String {
        return Ok(match number(text) {
            Some(n) => Bound::Number(n),
            None => Bound::Value(Value::Text(text.to_string())),
        });
    }
    let v = cast(&Value::Text(text.to_string()), ty)?;
    Ok(match &v {
        Value::Int(_) | Value::Decimal(_) | Value::Float(_) => {
            Bound::Number(number(&v.to_string()).ok_or("is not a number")?)
        }
        _ => Bound::Value(v),
    })
}

fn compare(v: &Value, b: &Bound) -> Option<Ordering> {
    match b {
        Bound::Number(n) => {
            let x = match v {
                Value::Text(t) => number(t)?,
                Value::Int(_) | Value::Decimal(_) | Value::Float(_) => number(&v.to_string())?,
                _ => return None,
            };
            Some(x.cmp(n))
        }
        Bound::Value(b) => {
            let same = std::mem::discriminant(v) == std::mem::discriminant(b);
            same.then(|| cmp_values(v, b))
        }
    }
}

impl Checked {
    /// Why `v` breaks the rules, or `None`.
    fn check(&self, v: &Value) -> Vec<String> {
        let r = &self.rule;
        let mut why = Vec::new();
        // Hop treats an empty string as NULL but does not trim whitespace here.
        let hop_null = matches!(v, Value::Null) || matches!(v, Value::Text(t) if t.is_empty());
        if r.only_null && !hop_null {
            why.push("must be null".to_string());
        }
        let empty = if r.only_null
            || r.not_starts_with.as_deref().is_some_and(|s| !s.is_empty())
            || r.not_ends_with.as_deref().is_some_and(|s| !s.is_empty())
        {
            hop_null
        } else {
            matches!(v, Value::Null) || matches!(v, Value::Text(t) if t.trim().is_empty())
        };
        if empty {
            if r.required {
                why.push("is empty".to_string());
            }
            return why;
        }
        let mut v = v.clone();
        if let Some(ty) = r.ty {
            match cast(&v, ty) {
                Ok(c) => v = c,
                Err(e) => {
                    why.push(e);
                    return why;
                }
            }
        }
        let text = v.to_string();
        for (b, src, less) in [(&self.min, &r.min, true), (&self.max, &r.max, false)] {
            let (Some(b), Some(src)) = (b, src) else {
                continue;
            };
            match compare(&v, b) {
                Some(Ordering::Less) if less => why.push(format!("`{text}` is less than {src}")),
                Some(Ordering::Greater) if !less => {
                    why.push(format!("`{text}` is more than {src}"))
                }
                Some(_) => {}
                None => why.push(format!(
                    "`{text}` cannot be compared with {src} (add `type` to the rule, for example type = \"decimal\")"
                )),
            }
        }
        let len = text.chars().count();
        if let Some(n) = r.min_length
            && len < n
        {
            why.push(format!("`{text}` is shorter than {n} characters"));
        }
        if let Some(n) = r.max_length
            && len > n
        {
            why.push(format!("`{text}` is longer than {n} characters"));
        }
        if let Some(prefix) = r.not_starts_with.as_deref().filter(|s| !s.is_empty())
            && text.starts_with(prefix)
        {
            why.push(format!("`{text}` starts with forbidden prefix `{prefix}`"));
        }
        if let Some(suffix) = r.not_ends_with.as_deref().filter(|s| !s.is_empty())
            && text.ends_with(suffix)
        {
            why.push(format!("`{text}` ends with forbidden suffix `{suffix}`"));
        }
        if let Some(p) = &self.pattern
            && !p.is_match(&text)
        {
            why.push(format!(
                "`{text}` does not match {}",
                r.pattern.as_deref().unwrap_or("")
            ));
        }
        if let Some(p) = &self.not_pattern
            && p.is_match(&text)
        {
            why.push(format!(
                "`{text}` matches the forbidden pattern {}",
                r.not_pattern.as_deref().unwrap_or("")
            ));
        }
        if !r.allowed.is_empty() && !r.allowed.contains(&text) {
            why.push(format!("`{text}` is not one of: {}", r.allowed.join(", ")));
        }
        why
    }
}

impl Transform for Validate {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let err = |m: String| DataError::new(Location::default(), m);
        self.checked.clear();
        for r in &self.rules {
            let index = input
                .index_of(&r.column)
                .ok_or_else(|| err(crate::suggest::unknown_column(&r.column, input)))?;
            let ty = input.fields[index].ty;
            let b = |t: &Option<String>, k: &str| -> Result<Option<Bound>, DataError> {
                t.as_deref()
                    .map(|t| bound(t, r, ty))
                    .transpose()
                    .map_err(|e| {
                        err(format!(
                            "rule for `{}`: {k} `{}` {e}",
                            r.column,
                            t.as_deref().unwrap_or("")
                        ))
                    })
            };
            let regex = |p: &Option<String>, k: &str| -> Result<Option<Regex>, DataError> {
                p.as_ref()
                    .map(|p| {
                        Regex::new(&format!("^(?:{p})$"))
                            .map_err(|e| err(format!("rule for `{}`: {k} `{p}`: {e}", r.column)))
                    })
                    .transpose()
            };
            let pattern = regex(&r.pattern, "pattern")?;
            let not_pattern = regex(&r.not_pattern, "not-pattern")?;
            self.checked.push(Checked {
                min: b(&r.min, "min")?,
                max: b(&r.max, "max")?,
                rule: r.clone(),
                index,
                pattern,
                not_pattern,
            });
        }
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut reasons = Vec::new();
        let mut column = None;
        for c in &self.checked {
            let why = c.check(&row.values[c.index]);
            if why.is_empty() {
                continue;
            }
            column.get_or_insert_with(|| c.rule.column.clone());
            if let Some(m) = &c.rule.message {
                reasons.push(m.clone());
                if !self.all {
                    break;
                }
                continue;
            }
            for w in why {
                reasons.push(format!("{}: {w}", c.rule.column));
                if !self.all {
                    break;
                }
            }
            if !self.all {
                break;
            }
        }
        if reasons.is_empty() {
            return Ok(Outcome::Keep(row));
        }
        Ok(Outcome::Reject {
            row,
            reason: reasons.join("; "),
            column,
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/validate_tests.rs"]
mod tests;
