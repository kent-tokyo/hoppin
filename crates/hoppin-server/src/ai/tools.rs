//! What the model can do: read the guides, look up step settings, and edit
//! a copy of the definition. Nothing runs and nothing is written.

use serde_json::{Value, json};

use super::Proposal;
use super::mask::{self, Mask};
use crate::Ui;
use crate::pipeline::{self, Pipeline};

/// The longest piece of a guide given at once, in bytes.
const MAX_DOC: usize = 16_000;

pub(super) struct Definition {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

/// Always the same: the conversation depends on them staying unchanged.
pub(super) fn definitions() -> Vec<Definition> {
    let object = |properties: Value, required: &[&str]| {
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    };
    vec![
        Definition {
            name: "read_docs",
            description: "Read Hoppin's guide. Without `section`, lists the section titles.",
            schema: object(
                json!({
                    "guide": {"type": "string", "enum": ["pipelines", "workflows"]},
                    "section": {"type": "string", "description": "A section title"},
                }),
                &["guide"],
            ),
        },
        Definition {
            name: "step_settings",
            description: "The setting names of step or action types. With no types, lists all types.",
            schema: object(
                json!({"types": {"type": "array", "items": {"type": "string"}}}),
                &[],
            ),
        },
        Definition {
            name: "edit_definition",
            description: "Replace one exact piece of the definition text with another. `old` must occur exactly once.",
            schema: object(
                json!({"old": {"type": "string"}, "new": {"type": "string"}}),
                &["old", "new"],
            ),
        },
        Definition {
            name: "write_definition",
            description: "Replace the whole definition text.",
            schema: object(json!({"toml": {"type": "string"}}), &["toml"]),
        },
    ]
}

/// A tool call of the model.
pub(super) struct Call {
    pub id: String,
    pub name: String,
    /// `None` when the input was not a JSON object.
    pub input: Option<Value>,
}

pub(super) struct Outcome {
    pub text: String,
    pub error: bool,
}

impl Outcome {
    fn ok(text: impl Into<String>) -> Outcome {
        Outcome {
            text: text.into(),
            error: false,
        }
    }

    pub(super) fn error(text: impl Into<String>) -> Outcome {
        Outcome {
            text: text.into(),
            error: true,
        }
    }
}

/// The copy of the definition being worked on.
pub(super) struct Work {
    original: Pipeline,
    mask: Mask,
    before: String,
    now: String,
}

/// The definition text without what only the editor uses.
fn definition_text(p: &Pipeline) -> String {
    let mut p = p.clone();
    p.layout.clear();
    p.canvas_notes.clear();
    p.setting_notes.clear();
    p.source_comments.clear();
    pipeline::compose(&p).toml
}

impl Work {
    pub(super) fn new(p: &Pipeline) -> Work {
        let (mask, before) = Mask::new(p, &definition_text(p));
        Work {
            original: p.clone(),
            mask,
            now: before.clone(),
            before,
        }
    }

    /// The masked definition as it stands.
    pub(super) fn current(&self) -> &str {
        &self.now
    }

    pub(super) fn run(&mut self, call: &Call) -> Outcome {
        let Some(input) = &call.input else {
            return Outcome::error("the input was not a JSON object");
        };
        let text = |k: &str| input[k].as_str();
        match call.name.as_str() {
            "read_docs" => read_docs(text("guide").unwrap_or_default(), text("section")),
            "step_settings" => step_settings(input["types"].as_array()),
            "edit_definition" => match (text("old"), text("new")) {
                (Some(old), Some(new)) => match self.now.matches(old).count() {
                    1 if !old.is_empty() => {
                        let next = self.now.replacen(old, new, 1);
                        self.set(next)
                    }
                    n => Outcome::error(format!(
                        "`old` must occur exactly once; it occurs {n} times"
                    )),
                },
                _ => Outcome::error("give `old` and `new`"),
            },
            "write_definition" => match text("toml") {
                Some(t) => self.set(t.to_string()),
                None => Outcome::error("give `toml`"),
            },
            other => Outcome::error(format!("there is no tool `{other}`")),
        }
    }

    fn set(&mut self, next: String) -> Outcome {
        if !mask::secrets_unmoved(&self.before, &next) {
            return Outcome::error(
                "not changed: lines holding __HOPPIN_SECRET_n__ must stay exactly as they were",
            );
        }
        let answer = pipeline::parse_text(&self.mask.restore(&next));
        if answer.pipeline.is_none() {
            return Outcome::error(format!(
                "not changed: {}",
                answer.problem.map(|p| p.message).unwrap_or_default()
            ));
        }
        self.now = next;
        match answer.problem {
            None => Outcome::ok("Changed; Hoppin finds the definition valid."),
            Some(p) => Outcome::ok(format!(
                "Changed, but Hoppin reports a problem to fix: {}",
                p.message
            )),
        }
    }

    /// The change to offer, if the text changed.
    pub(super) fn proposal(&self) -> Option<Proposal> {
        if self.now == self.before {
            return None;
        }
        let answer = pipeline::parse_text(&self.mask.restore(&self.now));
        let mut next = answer.pipeline?;
        let kept = |name: &str| next.steps.iter().any(|s| s.name == name);
        let layout = self
            .original
            .layout
            .iter()
            .filter(|(k, _)| kept(k))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let setting_notes = self
            .original
            .setting_notes
            .iter()
            .filter(|n| kept(&n.step))
            .cloned()
            .collect();
        next.layout = layout;
        next.setting_notes = setting_notes;
        next.canvas_notes = self.original.canvas_notes.clone();
        next.source_comments = self.original.source_comments.clone();
        Some(Proposal {
            pipeline: next,
            before: self.before.clone(),
            after: self.now.clone(),
            problem: answer.problem.map(|p| p.message),
            review: needs_care(&self.before, &self.now),
        })
    }
}

/// Whether new lines reach outside: addresses, references to secrets, SQL
/// or commands.
fn needs_care(before: &str, after: &str) -> bool {
    let old: std::collections::HashSet<&str> = before.lines().map(str::trim).collect();
    after.lines().map(str::trim).any(|l| {
        !old.contains(l)
            && (l.contains("://")
                || l.contains("${")
                || [
                    "sql",
                    "query",
                    "command",
                    "program",
                    "arguments",
                    "url",
                    "host",
                ]
                .iter()
                .any(|w| l.starts_with(w))
                || (l.starts_with("type")
                    && ["shell", "delete", "move-files", "sftp"]
                        .iter()
                        .any(|w| l.contains(w))))
    })
}

fn step_settings(types: Option<&Vec<Value>>) -> Outcome {
    let all = pipeline::step_types();
    let wanted: Vec<&str> = types
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut out = String::new();
    for t in &all {
        if wanted.is_empty() {
            out.push_str(&format!("{} ({}, {})\n", t.ty, t.kind, t.role));
        } else if wanted.contains(&t.ty) {
            out.push_str(&format!(
                "{} ({}, {}): {}\n",
                t.ty,
                t.kind,
                t.role,
                t.keys.join(", ")
            ));
        }
    }
    if out.is_empty() {
        Outcome::error("no such type; call step_settings without types to list them")
    } else {
        Outcome::ok(out)
    }
}

/// The guides are copied next to the web UI when it is built.
fn read_docs(guide: &str, section: Option<&str>) -> Outcome {
    if !matches!(guide, "pipelines" | "workflows") {
        return Outcome::error("guide is `pipelines` or `workflows`");
    }
    let Some(file) = Ui::get(&format!("ai-docs/{guide}.md")) else {
        return Outcome::error("this build of Hoppin carries no guides");
    };
    let text = String::from_utf8_lossy(&file.data);
    match section_of(&text, section) {
        Some(s) => Outcome::ok(s),
        None => Outcome::error("no such section; call read_docs without `section` to list them"),
    }
}

fn section_of(text: &str, section: Option<&str>) -> Option<String> {
    let heading = |l: &str| {
        let level = l.chars().take_while(|&c| c == '#').count();
        (level > 0 && l[level..].starts_with(' ')).then(|| (level, l[level..].trim().to_string()))
    };
    let mut fenced = false;
    let lines: Vec<(&str, Option<(usize, String)>)> = text
        .lines()
        .map(|l| {
            if l.starts_with("```") {
                fenced = !fenced;
            }
            (l, if fenced { None } else { heading(l) })
        })
        .collect();
    let Some(section) = section else {
        return Some(
            lines
                .iter()
                .filter_map(|(_, h)| h.as_ref().map(|(_, t)| format!("{t}\n")))
                .collect(),
        );
    };
    let start = lines.iter().position(|(_, h)| {
        h.as_ref()
            .is_some_and(|(_, t)| t.eq_ignore_ascii_case(section.trim()))
    })?;
    let level = lines[start].1.as_ref()?.0;
    let mut out = String::new();
    for (i, (l, h)) in lines.iter().enumerate().skip(start) {
        if i > start && h.as_ref().is_some_and(|(n, _)| *n <= level) {
            break;
        }
        if out.len() + l.len() > MAX_DOC {
            out.push_str("(cut here; ask for a subsection)\n");
            break;
        }
        out.push_str(l);
        out.push('\n');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_that_reach_outside_ask_for_care() {
        for line in [
            "type = 'shell'",
            "type = \"delete-files\"",
            "program = \"x.exe\"",
        ] {
            assert!(needs_care("a = 1", line), "{line}");
        }
        assert!(!needs_care("a = 1", "type = \"sort\""));
    }

    #[test]
    fn sections_stop_at_the_next_heading_of_the_same_level() {
        let doc = "# A\n## B\nb\n```\n# not a heading\n```\n### C\nc\n## D\nd\n";
        assert_eq!(section_of(doc, None).unwrap(), "A\nB\nC\nD\n");
        assert_eq!(
            section_of(doc, Some("b")).unwrap(),
            "## B\nb\n```\n# not a heading\n```\n### C\nc\n"
        );
        assert!(section_of(doc, Some("Z")).is_none());
    }
}
