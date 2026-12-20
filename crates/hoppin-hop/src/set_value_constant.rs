//! Import Hop Set Value Constant using the existing fields' types.
use crate::{import::named, model::Step};
use hoppin_engine::definition::{StepDef, StepKind};

pub(crate) fn import(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let fields = s
        .element
        .child("fields")
        .map(|e| e.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default();
    if fields.is_empty() {
        // Hop initializes this transform on the first input row and fails
        // when no fields are configured; an empty stream succeeds.
        notes.push(format!("{}: no constant fields are configured; execution fails if a row arrives (metadata injection is not supported)", s.name));
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Abort {
                threshold: 0,
                message: Some("Set Value Constant has no fields selected".into()),
            },
            note: None,
        }]);
    }
    let resolve = s
        .element
        .text_of("usevar")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true"));
    let count = fields.len();
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (i, field) in fields.into_iter().enumerate() {
        let name = field.text_of("name").ok_or("a field without a name")?;
        if seen.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(format!("field `{name}` is specified more than once"));
        }
        seen.push(name.into());
        if field.text_of("mask").is_some() {
            return Err(format!(
                "field `{name}`: conversion masks are not supported yet"
            ));
        }
        let empty = field
            .text_of("set_empty_string")
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true"));
        let value = if empty {
            Some(String::new())
        } else {
            field.raw_text_of("value").map(str::to_string)
        };
        out.push(StepDef {
            name: if i + 1 == count {
                s.name.clone()
            } else {
                named(&s.name, &format!("constant {}", i + 1))
            },
            kind: StepKind::SetConstant {
                column: name.into(),
                value,
                resolve,
            },
            note: None,
        });
    }
    notes.push(format!("{}: constant conversion uses Hoppin's input types and formats; verify date, number and null conversions against Hop", s.name));
    Ok(out)
}
