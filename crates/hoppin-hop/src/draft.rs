//! Drafts: definitions where the parts that could not be converted are kept
//! as `type = "todo"` steps, which do not run until replaced by hand.

use crate::talend::quote;

/// The start of the note of a step that was not converted.
pub(crate) const UNCONVERTED: &str = "UNCONVERTED: ";

/// The settings that replace those of a step that was not converted.
pub(crate) fn todo(reason: &str) -> [String; 1] {
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    [format!(
        "note = {}",
        quote(&format!("{UNCONVERTED}{reason}"))
    )]
}

/// The `.hpl` or `.hwf` file at `path` as a draft, for looking at a file
/// that cannot be imported: each part that cannot be converted is a `todo`
/// step saying why. Returns the definition and the import's notes.
pub fn of_hop(path: &std::path::Path) -> Result<(String, Vec<String>), String> {
    let mut file = crate::model::HopFile::read(path)?;
    file.draft = true;
    let project = crate::project::Project::find(path);
    let folder = hoppin_core::paths::canonicalize(path)
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    let (definition, notes) = match file.kind {
        crate::model::Kind::Pipeline => {
            let imported = crate::import::convert(&file, &project, &folder, &[])?;
            (imported.definition.to_toml(), imported.notes)
        }
        crate::model::Kind::Workflow => {
            let imported = crate::import_wf::convert(&file, &project, &folder, &[])?;
            (imported.definition.to_toml(), imported.notes)
        }
    };
    let mut definition = mark(&definition);
    guard(&mut definition);
    Ok((definition, notes))
}

/// Marks the steps and actions that stand for something not converted.
pub fn mark(definition: &str) -> String {
    let marker = format!("note = \"{UNCONVERTED}");
    let mut out = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let flush = |block: &mut Vec<&str>, out: &mut Vec<String>| {
        let unconverted = block.iter().any(|l| l.starts_with(&marker));
        for line in block.drain(..) {
            if unconverted && line.starts_with("type = ") {
                out.push("type = \"todo\"".to_string());
            } else {
                out.push(line.to_string());
            }
        }
    };
    for line in definition.split('\n') {
        if line.starts_with('[') {
            flush(&mut block, &mut out);
        }
        block.push(line);
    }
    flush(&mut block, &mut out);
    out.join("\n")
}

/// Makes sure a draft does not run: a problem with no step of its own (a
/// trigger, say) gets one at the end of the main definition.
pub fn guard(definition: &mut String) {
    if definition.contains("\ntype = \"todo\"") {
        return;
    }
    let table = if definition.contains("\n[[actions]]") {
        "actions"
    } else {
        "steps"
    };
    definition.push_str(&format!(
        "\n[[{table}]]\nname = \"not converted\"\ntype = \"todo\"\n{}\n",
        todo("see the notes at the top of this file")[0]
    ));
}

#[cfg(test)]
#[path = "../tests/unit/draft_tests.rs"]
mod tests;
