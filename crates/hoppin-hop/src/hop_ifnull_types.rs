//! Import Hop If Null's type-specific replacement mode.
use crate::model::Step;
use hoppin_engine::definition::{StepDef, StepKind};

pub(crate) fn import(s: &Step, notes: &mut Vec<String>) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let yes = |tag: &str| {
        e.text_of(tag)
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true"))
    };
    if yes("selectFields") {
        return Err("cannot combine selectFields and selectValuesType".into());
    }
    let types = e
        .child("valuetypes")
        .map(|v| v.children_named("valuetype").collect::<Vec<_>>())
        .unwrap_or_default();
    if types.is_empty() {
        return Err("no value types selected".into());
    }
    let mut values: Vec<(String, String)> = Vec::new();
    for t in types {
        let name = t.text_of("name").ok_or("a value type has no name")?;
        if ![
            "String",
            "Integer",
            "Number",
            "BigNumber",
            "Boolean",
            "Date",
            "Timestamp",
        ]
        .contains(&name)
        {
            return Err(format!("value type `{name}` is not supported"));
        }
        let empty = t
            .text_of("set_type_empty_string")
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true"));
        if empty && name != "String" {
            return Err(format!(
                "empty string replacement is only supported for String, not {name}"
            ));
        }
        if t.text_of("mask").is_some() {
            notes.push(format!("{}: If Null conversion masks are not reproduced; verify the replacement for {name}", s.name));
        }
        values.retain(|(k, _)| k != name);
        if empty {
            values.push((name.into(), String::new()));
        } else if let Some(value) = t.raw_text_of("value") {
            values.push((name.into(), value.into()));
        }
    }
    notes.push(format!(
        "{}: type matching uses Hoppin input types; Hop types mapped to text may differ",
        s.name
    ));
    let kind = if values.is_empty() {
        StepKind::Pass
    } else {
        StepKind::IfNullType { values }
    };
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind,
        note: None,
    }])
}
