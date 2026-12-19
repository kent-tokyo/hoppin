//! Import Hop Set Value Field as ordered, schema-preserving copies.
use crate::import::named;
use crate::model::Step;
use hoppin_engine::definition::{StepDef, StepKind};

pub(crate) fn supports(type_id: &str) -> bool {
    type_id == "SetValueField"
}

pub(crate) fn import(s: &Step) -> Result<Vec<StepDef>, String> {
    let fields = s
        .element
        .child("fields")
        .map(|e| e.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default();
    if fields.is_empty() {
        return Ok(vec![StepDef {
            name: s.name.clone(),
            kind: StepKind::Pass,
            note: None,
        }]);
    }
    let count = fields.len();
    fields
        .into_iter()
        .enumerate()
        .map(|(i, field)| {
            let to = field
                .text_of("name")
                .ok_or_else(|| format!("field {} has no name", i + 1))?;
            let from = field
                .text_of("replaceby")
                .ok_or_else(|| format!("field `{to}` has no replacement field"))?;
            Ok(StepDef {
                name: if i + 1 == count {
                    s.name.clone()
                } else {
                    named(&s.name, &format!("copy {}", i + 1))
                },
                kind: StepKind::CopyField {
                    from: from.into(),
                    to: to.into(),
                },
                note: None,
            })
        })
        .collect()
}
