//! Apache Hop Number Range rules use Java double comparisons and may overlap.
use crate::expr::Expr;
use hoppin_core::data::{DataType, Value};

#[derive(Debug, Clone)]
pub(super) struct Rule {
    lower: f64,
    upper: f64,
    label: Option<String>,
}

pub(super) fn compile(args: &[Expr]) -> Result<Vec<Rule>, String> {
    let args = args
        .get(2..)
        .ok_or("hop_number_range(): expected a value and fallback")?;
    let (chunks, remainder) = args.as_chunks::<3>();
    if !remainder.is_empty() {
        return Err("hop_number_range(): rules require lower, upper and value".into());
    }
    let mut rules = Vec::new();
    for r in chunks {
        let bound = |expr: &Expr, default: f64| -> Result<f64, String> {
            match expr {
                Expr::Lit(Value::Text(s)) if s.is_empty() => Ok(default),
                Expr::Lit(Value::Text(s)) => s
                    .parse::<f64>()
                    .map_err(|_| format!("hop_number_range(): invalid bound `{s}`")),
                _ => Err("hop_number_range(): bounds must be quoted text".into()),
            }
        };
        let label = match &r[2] {
            Expr::Lit(Value::Text(s)) => Some(s.clone()),
            Expr::Lit(Value::Null) => None,
            _ => return Err("hop_number_range(): rule values must be quoted text or null".into()),
        };
        rules.push(Rule {
            lower: bound(&r[0], -f64::MAX)?,
            upper: bound(&r[1], f64::MAX)?,
            label,
        });
    }
    Ok(rules)
}

pub(super) fn evaluate(value: &Value, fallback: Value, rules: &[Rule]) -> Result<Value, String> {
    if value.is_null() || matches!(value, Value::Text(s) if s.is_empty()) {
        return Ok(fallback);
    }
    let Value::Float(value) = crate::transform::cast(value, DataType::Float)? else {
        unreachable!()
    };
    let mut result = String::new();
    for r in rules {
        if value >= r.lower
            && value < r.upper
            && let Some(label) = &r.label
        {
            if !result.is_empty() {
                result.push(',');
            }
            result.push_str(label);
        }
    }
    if result.is_empty() {
        Ok(fallback)
    } else {
        Ok(Value::Text(result))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/funcs_hop_number_range_tests.rs"]
mod tests;
