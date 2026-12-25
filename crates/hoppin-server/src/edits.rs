//! What a definition looks like to users who are not administrators, and
//! which changes to it are taken from them.
//!
//! Secrets written into a definition are hidden from everyone but
//! administrators and put back when it is saved.
//!
//! A definition can read and write any file, use every connection and run
//! commands, all as the user `hoppin serve` runs as. Someone who may change
//! any of that has the rights of an administrator, whatever their role
//! says. So, unless the role is trusted, a change is limited to what
//! happens to the rows and to the order of the steps ([`check`]): steps
//! that only work on rows can be added, changed and removed, all others
//! can only be moved, renamed or removed. A definition with a step that
//! takes a statement, an address or a file name from the rows cannot be
//! changed at all, as the steps before it decide what it does.

use serde_json::Value;

use crate::ai::mask::secrets;
use crate::pipeline::{Pipeline, Step};

/// Stands for a hidden secret.
pub(crate) const HIDDEN: &str = "__HIDDEN__";

/// Steps that do nothing but work on the rows they get. A type missing
/// here cannot be added or changed, so a new one starts out closed.
const ROW_STEPS: &[&str] = &[
    "select",
    "remove",
    "copy-field",
    "set-constant",
    "rename",
    "constant",
    "cast",
    "filter",
    "calc",
    "map",
    "if-null",
    "if-null-type",
    "sort",
    "group-by",
    "group-by-all",
    "unique",
    "unique-consecutive",
    "join",
    "lookup",
    "switch",
    "append",
    "validate",
    "sequence",
    "mask",
    "split",
    "split-rows",
    "flatten",
    "clone-rows",
    "detect-last-row",
    "json-explode",
    "yaml-fields",
    "csv-fields",
    "hop-field-split",
    "json-group",
    "pivot",
    "hop-pivot",
    "unpivot",
    "window",
    "repeat",
    "diff",
    "pass",
    "data-grid",
    "abort",
    "log",
    "detect-empty",
];

/// The same for the actions of a workflow.
const PLAIN_ACTIONS: &[&str] = &["success", "fail", "log", "wait"];

/// Steps that can take from the rows what they run, call or write to.
const LED_BY_ROWS: &[&str] = &[
    "db-query",
    "http",
    "run-each",
    "sftp-upload",
    "kafka-output",
    "set-variables",
    "to-result",
];

/// Replaces `secrets` in every text of `p`.
fn hide(p: &Pipeline, secrets: &[String]) -> Pipeline {
    fn walk(v: &mut Value, secrets: &[(String, String)]) {
        match v {
            Value::String(s) => {
                for (plain, escaped) in secrets {
                    for form in [escaped, plain] {
                        if s.contains(form.as_str()) {
                            *s = s.replace(form.as_str(), HIDDEN);
                        }
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| walk(v, secrets)),
            Value::Object(o) => o.values_mut().for_each(|v| walk(v, secrets)),
            _ => {}
        }
    }
    // As written, and as inside a TOML string.
    let forms: Vec<(String, String)> = secrets
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let quoted = Value::from(s.as_str()).to_string();
            (s.clone(), quoted[1..quoted.len() - 1].to_string())
        })
        .collect();
    let mut p = p.clone();
    for (_, v) in &mut p.parameters {
        let mut value = Value::from(std::mem::take(v));
        walk(&mut value, &forms);
        *v = value.as_str().unwrap_or_default().to_string();
    }
    for f in p.steps.iter_mut().flat_map(|s| &mut s.fields) {
        let mut value = Value::from(std::mem::take(&mut f.value));
        walk(&mut value, &forms);
        f.value = value.as_str().unwrap_or_default().to_string();
    }
    let mut texts = Value::from(vec![
        serde_json::to_value(&p.description).unwrap_or_default(),
        serde_json::to_value(&p.canvas_notes).unwrap_or_default(),
        serde_json::to_value(&p.setting_notes).unwrap_or_default(),
        serde_json::to_value(&p.source_comments).unwrap_or_default(),
    ]);
    walk(&mut texts, &forms);
    let mut take = |i: usize| texts[i].take();
    p.description = serde_json::from_value(take(0)).unwrap_or_default();
    p.canvas_notes = serde_json::from_value(take(1)).unwrap_or_default();
    p.setting_notes = serde_json::from_value(take(2)).unwrap_or_default();
    p.source_comments = serde_json::from_value(take(3)).unwrap_or_default();
    p
}

/// `p` without the secrets written into it.
pub(crate) fn shown(p: &Pipeline) -> Pipeline {
    hide(p, &secrets(p))
}

fn same_settings(a: &Step, b: &Step) -> bool {
    a.ty == b.ty && a.fields == b.fields
}

/// `new`, made from what [`shown`] gave of `old`, with the secrets back in.
pub(crate) fn restored(old: &Pipeline, new: &Pipeline) -> Result<Pipeline, String> {
    let seen = shown(old);
    let mut p = new.clone();
    for (k, v) in &mut p.parameters {
        let kept = seen.parameters.iter().position(|(n, s)| n == k && s == v);
        if let Some(i) = kept {
            *v = old.parameters[i].1.clone();
        }
    }
    for s in &mut p.steps {
        // The whole step, also when it was renamed; else setting by setting.
        let whole = seen
            .steps
            .iter()
            .position(|x| x.name == s.name && same_settings(x, s))
            .or_else(|| seen.steps.iter().position(|x| same_settings(x, s)));
        if let Some(i) = whole {
            s.fields = old.steps[i].fields.clone();
        } else if let Some(i) = seen.steps.iter().position(|x| x.name == s.name) {
            for f in &mut s.fields {
                if let Some(j) = seen.steps[i].fields.iter().position(|x| x == f) {
                    *f = old.steps[i].fields[j].clone();
                }
            }
        }
    }
    let notes = |now: &Pipeline| {
        (
            now.description.clone(),
            now.canvas_notes.clone(),
            now.setting_notes.clone(),
            now.source_comments.clone(),
        )
    };
    let (description, canvas, setting, source) = notes(&seen);
    if p.description == description {
        p.description.clone_from(&old.description);
    }
    if p.canvas_notes == canvas {
        p.canvas_notes.clone_from(&old.canvas_notes);
    }
    if p.setting_notes == setting {
        p.setting_notes.clone_from(&old.setting_notes);
    }
    if p.source_comments == source {
        p.source_comments.clone_from(&old.source_comments);
    }
    let left = serde_json::to_string(&p).unwrap_or_default();
    let before = serde_json::to_string(old).unwrap_or_default();
    if left.matches(HIDDEN).count() > before.matches(HIDDEN).count() {
        return Err(format!(
            "a setting still holds {HIDDEN}, which stands for a hidden password: leave the setting as it was, or write it anew"
        ));
    }
    Ok(p)
}

/// The step types such a user may add to `p` and change.
pub(crate) fn free_types(p: &Pipeline) -> &'static [&'static str] {
    if p.is_workflow() {
        PLAIN_ACTIONS
    } else {
        ROW_STEPS
    }
}

/// Whether someone whose role is not trusted may change `p` at all.
pub(crate) fn open_to_changes(p: &Pipeline) -> Result<(), String> {
    match p
        .steps
        .iter()
        .find(|s| !p.is_workflow() && LED_BY_ROWS.contains(&s.ty.as_str()))
    {
        Some(s) => Err(format!(
            "step `{}` ({}) can take what it does from the rows, so only an administrator, or a role that may change files, connections and commands, can change this definition",
            s.name, s.ty
        )),
        None => Ok(()),
    }
}

/// Refuses changes from `old` to `new` that reach beyond the rows.
pub(crate) fn check(old: &Pipeline, new: &Pipeline) -> Result<(), String> {
    open_to_changes(old)?;
    if old.is_workflow() != new.is_workflow() {
        return Err("a pipeline cannot be made a workflow, nor the other way round".into());
    }
    if old.parameters != new.parameters {
        return Err("your role does not let you change the parameters".into());
    }
    let free = free_types(new);
    let mut left: Vec<&Step> = old.steps.iter().collect();
    for s in &new.steps {
        // Every step of before counts once: a second copy is a new step.
        let kept = left
            .iter()
            .position(|o| o.name == s.name && same_settings(o, s))
            .or_else(|| left.iter().position(|o| same_settings(o, s)));
        if let Some(i) = kept {
            left.remove(i);
            continue;
        }
        if !free.contains(&s.ty.as_str()) {
            return Err(format!(
                "`{}` ({}): your role does not let you add or change steps that use files, connections or commands",
                s.name, s.ty
            ));
        }
        for f in &s.fields {
            let was = old
                .steps
                .iter()
                .filter(|o| o.ty == s.ty)
                .any(|o| o.fields.contains(f));
            // `${NAME}` can be a password of the environment.
            if !was && (f.value.contains("${") || f.key == "resolve") {
                return Err(format!(
                    "`{}`, setting {}: your role does not let you add `${{...}}`",
                    s.name, f.key
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::parse_text;

    fn def(text: &str) -> Pipeline {
        let a = parse_text(text);
        assert!(a.problem.is_none(), "{:?}", a.problem);
        a.pipeline.unwrap()
    }

    const OLD: &str = r#"
name = "sales"
[parameters]
DB = "postgres://app:s3cret@db/x"
[[steps]]
name = "in"
type = "db-input"
url = "${DB}"
query = "SELECT * FROM sales"
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 0"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#;

    fn field<'a>(p: &'a mut Pipeline, step: usize, key: &str) -> &'a mut String {
        let f = p.steps[step].fields.iter_mut().find(|f| f.key == key);
        &mut f.unwrap().value
    }

    #[test]
    fn secrets_are_hidden_and_put_back() {
        let old = def(OLD);
        let mut p = shown(&old);
        assert_eq!(p.parameters[0].1, "postgres://app:__HIDDEN__@db/x");
        assert!(!serde_json::to_string(&p).unwrap().contains("cret"));
        *field(&mut p, 1, "condition") = "\"amount > 5\"".into();
        let back = restored(&old, &p).unwrap();
        assert_eq!(back.parameters, old.parameters);
        assert!(check(&old, &back).is_ok());
        // A hidden password cannot be sent to another host.
        p.parameters[0].1 = "postgres://app:__HIDDEN__@evil/x".into();
        assert!(restored(&old, &p).is_err());
    }

    #[test]
    fn only_steps_on_rows_change() {
        let old = def(OLD);
        assert!(check(&old, &old).is_ok());

        let mut p = old.clone();
        p.steps[2].name = "renamed".into();
        p.steps.remove(1);
        assert!(check(&old, &p).is_ok(), "removing and renaming");

        type Change = fn(&mut Pipeline);
        let refused: [(&str, Change); 7] = [
            ("a file", |p| *field(p, 2, "file") = "\"../x.csv\"".into()),
            ("a query", |p| {
                *field(p, 0, "query") = "\"DROP TABLE x\"".into()
            }),
            ("a parameter", |p| p.parameters[0].1 = "x".into()),
            ("a copy", |p| p.steps.push(p.steps[2].clone())),
            ("a type", |p| p.steps[1].ty = "http".into()),
            ("the environment", |p| {
                *field(p, 1, "condition") = "\"a = '${HOME}'\"".into()
            }),
            ("the kind", |p| p.kind = "workflow".into()),
        ];
        for (what, change) in refused {
            let mut p = old.clone();
            change(&mut p);
            assert!(check(&old, &p).is_err(), "{what}");
        }
    }

    #[test]
    fn steps_led_by_rows_close_the_definition() {
        let mut old = def(OLD);
        old.steps[0].ty = "db-query".into();
        assert!(check(&old, &old).is_err());
    }

    #[test]
    fn listed_types_exist() {
        use hoppin_engine::{definition::STEP_TYPES, workflow::ACTION_TYPES};
        for t in ROW_STEPS.iter().chain(LED_BY_ROWS) {
            assert!(STEP_TYPES.contains(t), "{t}");
        }
        for t in PLAIN_ACTIONS {
            assert!(ACTION_TYPES.contains(t), "{t}");
        }
    }
}
