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
mod tests {
    use super::*;
    use hoppin_core::data::Field;

    fn t(s: &str) -> Value {
        if s.is_empty() {
            Value::Null
        } else {
            Value::Text(s.into())
        }
    }

    fn run(rules: Vec<Rule>, all: bool, rows: &[&[&str]]) -> Vec<Option<String>> {
        let schema = Schema::new(
            ["伝票", "金額", "区分", "日付"]
                .iter()
                .map(|n| Field::new(*n, DataType::String))
                .collect(),
        );
        let mut v = Validate::new(rules, all);
        v.output_schema(&schema).unwrap();
        rows.iter()
            .map(|r| {
                let row = Row {
                    row: 1,
                    values: r.iter().map(|s| t(s)).collect(),
                };
                match v.apply(row).unwrap() {
                    Outcome::Keep(_) => None,
                    Outcome::Reject { reason, .. } => Some(reason),
                    _ => panic!(),
                }
            })
            .collect()
    }

    #[test]
    fn forbidden_boundaries_are_literal_and_preserve_whitespace() {
        let rules = vec![Rule {
            column: "区分".into(),
            not_starts_with: Some("仮.".into()),
            not_ends_with: Some("[x]".into()),
            ..Rule::default()
        }];
        let result = run(
            rules,
            false,
            &[
                &["", "", "仮.費用", ""],
                &["", "", "売上[x]", ""],
                &["", "", "仮A費用", ""],
                &["", "", "売上", ""],
                &["", "", "", ""],
            ],
        );
        assert!(result[0].is_some());
        assert!(result[1].is_some());
        assert!(result[2..].iter().all(Option::is_none));
        let schema = Schema::new(vec![Field::new("key", DataType::String)]);
        let mut step = Validate::new(
            vec![Rule {
                column: "key".into(),
                not_starts_with: Some(" ".into()),
                ..Rule::default()
            }],
            false,
        );
        step.output_schema(&schema).unwrap();
        assert!(matches!(
            step.apply(Row {
                row: 1,
                values: vec![Value::Text(" ".into())]
            })
            .unwrap(),
            Outcome::Reject { .. }
        ));
        assert!(matches!(
            step.apply(Row {
                row: 2,
                values: vec![Value::Null]
            })
            .unwrap(),
            Outcome::Keep(_)
        ));
    }

    #[test]
    fn only_null_honors_empty_string_but_not_whitespace() {
        let rule = Rule {
            column: "金額".into(),
            only_null: true,
            ..Rule::default()
        };
        let schema = Schema::new(vec![Field::new("金額", DataType::String)]);
        let mut validate = Validate::new(vec![rule.clone()], false);
        validate.output_schema(&schema).unwrap();
        let row = |v| Row {
            row: 1,
            values: vec![v],
        };
        for value in [Value::Null, Value::Text("".into())] {
            assert!(matches!(
                validate.apply(row(value)).unwrap(),
                Outcome::Keep(_)
            ));
        }
        for value in [
            Value::Text(" ".into()),
            Value::Text("42".into()),
            Value::Int(0),
        ] {
            assert!(matches!(
                validate.apply(row(value)).unwrap(),
                Outcome::Reject { .. }
            ));
        }
        let mut contradictory = Validate::new(
            vec![Rule {
                required: true,
                ..rule
            }],
            false,
        );
        contradictory.output_schema(&schema).unwrap();
        for value in [Value::Null, Value::Text(" ".into())] {
            assert!(matches!(
                contradictory.apply(row(value)).unwrap(),
                Outcome::Reject { .. }
            ));
        }
    }

    #[test]
    fn own_message() {
        let rules = vec![Rule {
            column: "金額".into(),
            min: Some("0".into()),
            max: Some("100".into()),
            message: Some("金額は 0〜100".into()),
            ..Rule::default()
        }];
        let got = run(
            rules,
            true,
            &[
                &["", "50", "", ""],
                &["", "-1", "", ""],
                &["", "101", "", ""],
            ],
        );
        assert_eq!(
            got,
            [
                None,
                Some("金額は 0〜100".into()),
                Some("金額は 0〜100".into())
            ]
        );
    }

    #[test]
    fn rules() {
        let rules = vec![
            Rule {
                column: "伝票".into(),
                required: true,
                pattern: Some(r"S-\d{4}".into()),
                ..Rule::default()
            },
            Rule {
                column: "金額".into(),
                min: Some("0".into()),
                max: Some("10,000".into()),
                ..Rule::default()
            },
            Rule {
                column: "区分".into(),
                allowed: vec!["通常".into(), "返品".into()],
                max_length: Some(2),
                ..Rule::default()
            },
            Rule {
                column: "日付".into(),
                ty: Some(DataType::Date),
                min: Some("2026-11-01".into()),
                ..Rule::default()
            },
        ];
        let got = run(
            rules.clone(),
            false,
            &[
                &["S-0001", "1,200", "通常", "2026/11/04"],
                &["", "1", "通常", ""],
                &["S-1", "1", "通常", ""],
                &["S-0002", "▲300", "通常", ""],
                &["S-0003", "12000", "返品", ""],
                &["S-0004", "abc", "", ""],
                &["S-0005", "", "サンプル", "2026/10/31"],
                &["S-0006", "", "", "2026/13/01"],
            ],
        );
        let want = [
            None,
            Some("伝票: is empty"),
            Some("伝票: `S-1` does not match S-\\d{4}"),
            Some("金額: `▲300` is less than 0"),
            Some("金額: `12000` is more than 10,000"),
            Some(
                "金額: `abc` cannot be compared with 0 (add `type` to the rule, for example type = \"decimal\")",
            ),
            Some("区分: `サンプル` is longer than 2 characters"),
            None,
        ];
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            if i == 7 {
                assert!(g.as_deref().unwrap().starts_with("日付: "), "{g:?}");
                continue;
            }
            assert_eq!(g.as_deref(), w, "row {i}");
        }
        let got = run(rules, true, &[&["", "-1", "x", "2026/10/31"]]);
        assert_eq!(
            got[0].as_deref(),
            Some(
                "伝票: is empty; 金額: `-1` is less than 0; 区分: `x` is not one of: 通常, 返品; 日付: `2026-10-31` is less than 2026-11-01"
            )
        );
    }
}
