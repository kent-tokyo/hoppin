//! Imports with year guards.

use super::*;

pub fn import_with_year_guards(
    path: &Path,
    env_files: &[std::path::PathBuf],
    generator_values: bool,
    guards: &[YearGuardOverride],
) -> Result<Imported, String> {
    let mut file = HopFile::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if file.kind != Kind::Pipeline {
        return Err(format!(
            "{} is a workflow; workflows come with the workflow engine (roadmap Phase 4). Import its pipelines one by one",
            path.display()
        ));
    }
    let mut project = Project::find(path);
    let mut env_vars = Vec::new();
    for f in env_files {
        env_vars.extend(environment_values(f)?);
        project.add_environment_file(f)?;
    }
    let folder = hoppin_core::paths::canonicalize(path)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let mut notes = Vec::new();
    if generator_values {
        for step in &mut file.steps {
            if step.type_id != "RowGenerator" {
                continue;
            }
            let Some(fields) = step
                .element
                .children
                .iter_mut()
                .find(|e| e.name == "fields")
            else {
                continue;
            };
            for field in fields.children.iter_mut().filter(|e| e.name == "field") {
                let Some(value) = field.raw_text_of("value").map(str::to_owned) else {
                    continue;
                };
                let name = field.text_of("name").unwrap_or("(unnamed)").to_owned();
                if !matches!(field.text_of("type"), None | Some("String") | Some("None")) {
                    return Err(format!(
                        "{}: field `{name}` uses value with a non-string type; review the source",
                        step.name
                    ));
                }
                let explicit_empty = field.text_of("set_empty_string").is_some_and(|v| {
                    matches!(v.to_ascii_lowercase().as_str(), "y" | "yes" | "true")
                });
                let existing = field.raw_text_of("nullif");
                if explicit_empty || existing.is_some_and(|v| v != value) {
                    return Err(format!(
                        "{}: field `{name}` has conflicting value, nullif or set_empty_string settings; review the source",
                        step.name
                    ));
                }
                if existing.is_none() {
                    if let Some(nullif) = field.children.iter_mut().find(|e| e.name == "nullif") {
                        nullif.text = value;
                    } else {
                        field.children.push(Element {
                            name: "nullif".into(),
                            text: value,
                            ..Default::default()
                        });
                    }
                    notes.push(format!(
                        "{}: field `{name}` uses the legacy value element",
                        step.name
                    ));
                }
                field.children.retain(|e| e.name != "value");
            }
        }
    }
    validate_year_guards(&file, guards)?;
    let mut imported = convert_with_year_guards(&file, &project, &folder, &env_vars, guards)?;
    imported.notes.extend(notes);
    Ok(imported)
}

/// Return only the fingerprint of the reviewed row script; never its contents.
pub fn year_guard_fingerprint(file: &HopFile, step_name: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let steps: Vec<_> = file
        .steps
        .iter()
        .filter(|step| step.name == step_name)
        .collect();
    if steps.len() != 1 || steps[0].type_id != "ScriptValueMod" {
        return Err(format!(
            "{}: year guard needs exactly one ScriptValueMod",
            step_name
        ));
    }
    if file.steps.len() > 1
        && !file
            .enabled_hops()
            .any(|hop| hop.from == step_name || hop.to == step_name)
    {
        return Err(format!(
            "{}: year guard targets an unconnected step",
            step_name
        ));
    }
    let step = steps[0];
    if step.element.children_named("jsScripts").count() != 1
        || step.element.children_named("fields").count() > 1
    {
        return Err(format!(
            "{}: year guard needs unique script and field sections",
            step_name
        ));
    }
    if !step.element.child("fields").is_none_or(|fields| {
        fields.children_named("field").all(|field| {
            let name = field.text_of("name");
            ["name", "type", "replace", "rename", "length", "precision"]
                .iter()
                .all(|key| field.children_named(key).count() <= 1)
                && name.is_some()
                && ["length", "precision"]
                    .iter()
                    .all(|key| field.text_of(key).is_none_or(|value| value == "-1"))
                && yes(field, "replace") == Some(true)
                && field
                    .text_of("rename")
                    .is_none_or(|rename| Some(rename) == name)
                && matches!(field.text_of("type"), None | Some("String") | Some("None"))
        })
    }) {
        return Err(format!(
            "{}: year guard does not support field additions, renames or casts",
            step_name
        ));
    }
    if step
        .element
        .child("jsScripts")
        .is_some_and(|group| group.children.iter().any(|child| child.name != "jsScript"))
    {
        return Err(format!(
            "{}: year guard has an unknown script entry",
            step_name
        ));
    }
    let scripts: Vec<_> = step
        .element
        .child("jsScripts")
        .into_iter()
        .flat_map(|group| group.children_named("jsScript"))
        .collect();
    let rows: Vec<_> = scripts
        .iter()
        .filter(|script| script.text_of("jsScript_type") == Some("0"))
        .collect();
    if rows.len() != 1
        || scripts.iter().any(|script| {
            script.children_named("jsScript_type").count() != 1
                || script.children_named("jsScript_script").count() > 1
                || script
                    .child("jsScript_script")
                    .is_some_and(|node| !node.children.is_empty())
                || !matches!(script.text_of("jsScript_type"), Some("0" | "1" | "2"))
                || (matches!(script.text_of("jsScript_type"), Some("1" | "2"))
                    && script
                        .raw_text_of("jsScript_script")
                        .is_some_and(|text| !text.trim().is_empty()))
        })
    {
        return Err(format!(
            "{}: year guard needs one row script and no start/end scripts",
            step_name
        ));
    }
    let script = rows[0]
        .raw_text_of("jsScript_script")
        .ok_or_else(|| format!("{}: year guard row script is empty", step_name))?;
    let digest = Sha256::digest(script.as_bytes());
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(digest)
}

pub(super) fn validate_year_guards(
    file: &HopFile,
    guards: &[YearGuardOverride],
) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for guard in guards {
        if !names.insert(&guard.step) {
            return Err("duplicate year guard step".into());
        }
        let digest = year_guard_fingerprint(file, &guard.step)?;
        if !digest.eq_ignore_ascii_case(&guard.script_sha256) {
            return Err(format!(
                "{}: year guard script fingerprint does not match",
                guard.step
            ));
        }
        if guard.field.is_empty() || guard.field.contains("${") {
            return Err("year guard field must be a fixed column name".into());
        }
        hoppin_engine::hop_year_guard::validate_year_spec(&guard.year)?;
        let unique: std::collections::BTreeSet<_> = guard.footer_values.iter().collect();
        if unique.len() != guard.footer_values.len()
            || guard
                .footer_values
                .iter()
                .any(|v| v.is_empty() || v.contains("${"))
        {
            return Err("year guard footer values must be distinct nonempty literals".into());
        }
    }
    Ok(())
}
