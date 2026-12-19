//! Import Hop's fixed-width row flattener.
use crate::model::Step;
use hoppin_engine::definition::{StepDef, StepKind};

pub(crate) fn supports(id: &str) -> bool {
    id == "Flattener"
}

pub(crate) fn import(s: &Step) -> Result<Vec<StepDef>, String> {
    let column = s
        .element
        .text_of("field_name")
        .ok_or("no field to flatten")?;
    let fields = s
        .element
        .child("fields")
        .map(|e| e.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default();
    if fields.is_empty() {
        return Err("flatten needs at least one target field".into());
    }
    let into = fields
        .into_iter()
        .map(|f| {
            f.text_of("name")
                .map(str::to_string)
                .ok_or("a target without a name")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Flatten {
            column: column.into(),
            into,
        },
        note: None,
    }])
}
