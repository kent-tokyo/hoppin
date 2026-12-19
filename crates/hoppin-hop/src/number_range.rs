//! Import Hop's Number Range as a calculated column.
use crate::import::{column, literal};
use crate::model::Step;
use hoppin_engine::definition::{StepDef, StepKind};

pub(crate) fn import(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let input = e.text_of("inputField").ok_or("no input field")?;
    let output = e.text_of("outputField").ok_or("no output field")?;
    if input == output {
        return Err("Number Range output must be a new field".into());
    }
    let fallback = e
        .raw_text_of("fallBackValue")
        .map(|s| literal(s, "String"))
        .unwrap_or_else(|| "null".into());
    let mut args = vec![column(input), fallback];
    if let Some(rules) = e.child("rules") {
        for (index, rule) in rules.children_named("rule").enumerate() {
            if index >= 1000 {
                return Err("Number Range supports at most 1000 rules".into());
            }
            for bound in ["lower_bound", "upper_bound"] {
                let value = rule.text_of(bound).unwrap_or("");
                if !value.is_empty() && value.parse::<f64>().is_err() {
                    return Err(format!("rule {} has invalid {bound} `{value}`", index + 1));
                }
                args.push(literal(value, "String"));
            }
            args.push(
                rule.raw_text_of("value")
                    .map(|s| literal(s, "String"))
                    .unwrap_or_else(|| "null".into()),
            );
        }
    }
    notes.push(format!("{}: Number Range uses floating-point comparisons; its output field must be new, and string-to-number formats should be checked against Hop", s.name));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Calc {
            columns: vec![(
                output.into(),
                format!("hop_number_range({})", args.join(", ")),
            )],
        },
        note: None,
    }])
}
