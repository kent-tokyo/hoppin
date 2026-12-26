//! The pipeline editor's API: definition files (`*.hoppin.toml`) to an
//! editable model and back, the settings each step type takes, and Apache
//! Hop pipelines imported for editing.
//!
//! The model keeps each setting as an inline TOML value (`"a.csv"`,
//! `["店舗", "金額"]`, `{ "金額" = "数量 * 単価" }`), so every setting of
//! every step type can be edited without the UI knowing its shape; the
//! engine's own parser checks the result.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use hoppin_engine::definition::{self, STEP_TYPES, step_keys};
use hoppin_engine::workflow::{self, ACTION_COMMON_KEYS, ACTION_TYPES, action_keys};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

/// A pipeline as the editor sees it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    /// `pipeline` (also when empty) or `workflow` (its steps are actions).
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// `accept-findings`, kept as the file has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept_findings: Vec<String>,
    #[serde(default)]
    pub parameters: Vec<(String, String)>,
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Every link, also when the file relies on the order written.
    #[serde(default)]
    pub hops: Vec<Hop>,
    /// Step name → `[x, y]` on the canvas.
    #[serde(default)]
    pub layout: BTreeMap<String, [i64; 2]>,
    #[serde(default)]
    pub canvas_notes: Vec<definition::CanvasNote>,
    #[serde(default)]
    pub setting_notes: Vec<definition::SettingNote>,
    #[serde(default)]
    pub source_comments: Vec<definition::SourceComment>,
    /// Pipelines: `fail-on-rejected = true`; workflows:
    /// `keep-failures = true`. Kept as the file has them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fail_on_rejected: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_failures: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    /// Settings in file order, each value as inline TOML.
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hop {
    pub from: String,
    pub to: String,
    /// `rows`, `true`, `false` or `error`.
    #[serde(default = "rows")]
    pub when: String,
}

fn rows() -> String {
    "rows".into()
}

/// What is wrong, and where when it can be told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub message: String,
    /// The step the message is about.
    pub step: Option<String>,
    /// The setting, for a value that is not valid TOML.
    pub key: Option<String>,
    /// 0-based position of the hop the message is about.
    pub hop: Option<usize>,
}

impl Pipeline {
    pub fn is_workflow(&self) -> bool {
        self.kind == "workflow"
    }
}

impl Problem {
    /// Finds the step or hop an engine message names (`step 3 (`名前`)`,
    /// `hop 2`).
    pub(crate) fn from_engine(message: String, p: Option<&Pipeline>) -> Problem {
        let step = message
            .find("step ")
            .and_then(|i| message[i..].find("(`").map(|j| i + j + 2))
            .and_then(|s| {
                message[s..]
                    .find("`)")
                    .map(|e| message[s..s + e].to_string())
            })
            .or_else(|| {
                // `step `名前`: ...` from the runner, `action `名前`: ...`
                // from workflows.
                let s = message
                    .strip_prefix("step `")
                    .or_else(|| message.split_once("action `").map(|(_, r)| r))?;
                Some(s[..s.find('`')?].to_string())
            })
            .filter(|n| p.is_none_or(|p| p.steps.iter().any(|s| &s.name == n)));
        let hop = message
            .strip_prefix("hop ")
            .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1));
        Problem {
            message,
            step,
            key: None,
            hop,
        }
    }
}

/// Answer of `parse`, `compose` and `import`.
#[derive(Debug, Serialize)]
pub struct Answer {
    /// `None` when the text is not TOML at all.
    pub pipeline: Option<Pipeline>,
    /// The definition file: tidied by Hoppin when it is valid.
    pub toml: String,
    pub problem: Option<Problem>,
    /// What an import could not carry over.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// One step type for the palette.
#[derive(Debug, Serialize)]
pub struct StepType {
    #[serde(rename = "type")]
    pub ty: &'static str,
    /// `pipeline` or `workflow`.
    pub kind: &'static str,
    /// `input`, `transform` or `output`; `action` in workflows.
    pub role: &'static str,
    pub keys: Vec<&'static str>,
}

pub fn step_types() -> Vec<StepType> {
    STEP_TYPES
        .iter()
        .map(|&ty| StepType {
            ty,
            kind: "pipeline",
            // Inputs without the `-input` suffix read no rows from a hop.
            role: if ty.ends_with("-input")
                || matches!(ty, "data-grid" | "file-list" | "from-result")
            {
                "input"
            } else if ty.ends_with("-output") || ty == "db-sync" {
                "output"
            } else {
                "transform"
            },
            keys: step_keys(ty)
                .unwrap_or_default()
                .iter()
                .copied()
                .chain(["send", "note"])
                .collect(),
        })
        .chain(ACTION_TYPES.iter().map(|&ty| {
            StepType {
                ty,
                kind: "workflow",
                role: "action",
                keys: action_keys(ty)
                    .unwrap_or_default()
                    .iter()
                    .chain(ACTION_COMMON_KEYS)
                    .copied()
                    .collect(),
            }
        }))
        .collect()
}

// Keep strings in a single-line TOML basic-string representation. The web
// editor can then edit newlines as text instead of exposing TOML delimiters.
fn inline_value(value: &Value) -> String {
    match value {
        Value::String(text) => serde_json::to_string(text)
            .expect("strings are JSON serializable")
            .replace('\u{7f}', "\\u007f"),
        other => other.to_string(),
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The model of a TOML table, as written (hops from the order written when
/// there are none).
fn model(root: &Table) -> Pipeline {
    let wf = root.contains_key("actions");
    let mut p = Pipeline {
        kind: if wf { "workflow" } else { "pipeline" }.into(),
        name: root.get("name").map(text_of).unwrap_or_default(),
        description: root.get("description").map(text_of),
        fail_on_rejected: root.get("fail-on-rejected") == Some(&Value::Boolean(true)),
        keep_failures: root.get("keep-failures") == Some(&Value::Boolean(true)),
        tags: root
            .get("tags")
            .and_then(|v| definition::parse_tags(v).ok())
            .unwrap_or_default(),
        accept_findings: root
            .get("accept-findings")
            .and_then(|v| definition::parse_accept_findings(v).ok())
            .unwrap_or_default(),
        ..Pipeline::default()
    };
    if let Some(Value::Table(t)) = root.get("parameters") {
        p.parameters = t.iter().map(|(k, v)| (k.clone(), text_of(v))).collect();
    }
    if let Some(Value::Array(a)) = root.get(if wf { "actions" } else { "steps" }) {
        for (i, s) in a.iter().enumerate() {
            let Some(t) = s.as_table() else { continue };
            p.steps.push(Step {
                name: t
                    .get("name")
                    .map(text_of)
                    .unwrap_or_else(|| format!("step {}", i + 1)),
                ty: t.get("type").map(text_of).unwrap_or_default(),
                fields: t
                    .iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "name" | "type"))
                    .map(|(k, v)| Field {
                        key: k.clone(),
                        value: inline_value(v),
                    })
                    .collect(),
            });
        }
    }
    if let Some(Value::Array(a)) = root.get("hops") {
        for h in a.iter().filter_map(Value::as_table) {
            p.hops.push(Hop {
                from: h.get("from").map(text_of).unwrap_or_default(),
                to: h.get("to").map(text_of).unwrap_or_default(),
                when: h
                    .get("when")
                    .map(text_of)
                    .unwrap_or_else(|| if wf { "success".into() } else { rows() }),
            });
        }
    } else if !wf {
        p.hops = p
            .steps
            .windows(2)
            .map(|w| Hop {
                from: w[0].name.clone(),
                to: w[1].name.clone(),
                when: rows(),
            })
            .collect();
    }
    if let Some(comments) = root.get("source_comments") {
        p.source_comments = definition::parse_source_comments(comments).unwrap_or_default();
    }
    if let Some(notes) = root.get("setting_notes") {
        p.setting_notes = definition::parse_setting_notes(notes).unwrap_or_default();
    }
    if let Some(notes) = root.get("canvas_notes") {
        p.canvas_notes = definition::parse_canvas_notes(notes).unwrap_or_default();
    }
    if let Some(Value::Table(t)) = root.get("layout") {
        for (k, v) in t {
            if let Some([x, y]) = v.as_array().map(Vec::as_slice) {
                let n = |v: &Value| {
                    v.as_integer()
                        .or_else(|| v.as_float().map(|f| f.round() as i64))
                };
                if let (Some(x), Some(y)) = (n(x), n(y)) {
                    p.layout.insert(k.clone(), [x, y]);
                }
            }
        }
    }
    p
}

/// Reads a definition file's text.
pub fn parse_text(src: &str) -> Answer {
    let root: Table = match src.parse() {
        Ok(t) => t,
        Err(e) => {
            return Answer {
                pipeline: None,
                toml: src.to_string(),
                problem: Some(Problem {
                    message: format!("not a valid definition file: {}", e.to_string().trim()),
                    step: None,
                    key: None,
                    hop: None,
                }),
                notes: Vec::new(),
            };
        }
    };
    if let Some(value) = root.get("source_comments")
        && let Err(message) = definition::parse_source_comments(value)
    {
        return Answer {
            pipeline: None,
            toml: src.to_string(),
            problem: Some(Problem::from_engine(message, None)),
            notes: Vec::new(),
        };
    }
    if let Some(value) = root.get("setting_notes")
        && let Err(message) = definition::parse_setting_notes(value)
    {
        return Answer {
            pipeline: None,
            toml: src.to_string(),
            problem: Some(Problem::from_engine(message, None)),
            notes: Vec::new(),
        };
    }
    if let Some(value) = root.get("canvas_notes")
        && let Err(message) = definition::parse_canvas_notes(value)
    {
        return Answer {
            pipeline: None,
            toml: src.to_string(),
            problem: Some(Problem::from_engine(message, None)),
            notes: Vec::new(),
        };
    }
    if root.contains_key("actions") {
        return match workflow::parse(src) {
            Ok(def) => {
                let toml = def.to_toml();
                let p = toml.parse::<Table>().map(|t| model(&t)).unwrap_or_default();
                Answer {
                    pipeline: Some(p),
                    toml,
                    problem: None,
                    notes: Vec::new(),
                }
            }
            Err(e) => {
                let p = model(&root);
                Answer {
                    problem: Some(Problem::from_engine(e, Some(&p))),
                    pipeline: Some(p),
                    toml: src.to_string(),
                    notes: Vec::new(),
                }
            }
        };
    }
    match definition::parse(src) {
        Ok(def) => {
            let toml = def.to_toml();
            let mut p = toml.parse::<Table>().map(|t| model(&t)).unwrap_or_default();
            // Every link, so the canvas can draw them.
            p.hops = def
                .links()
                .into_iter()
                .map(|h| Hop {
                    from: h.from,
                    to: h.to,
                    when: h.when.name().to_string(),
                })
                .collect();
            Answer {
                pipeline: Some(p),
                toml,
                problem: None,
                notes: Vec::new(),
            }
        }
        Err(e) => {
            let p = model(&root);
            Answer {
                problem: Some(Problem::from_engine(e, Some(&p))),
                pipeline: Some(p),
                toml: src.to_string(),
                notes: Vec::new(),
            }
        }
    }
}

fn quote(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

fn key(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.to_string()
    } else {
        quote(s)
    }
}

/// Writes the model as a definition file and checks it.
pub fn compose(p: &Pipeline) -> Answer {
    let problem = |message: String, step: Option<&str>, key: Option<&str>| Problem {
        message,
        step: step.map(str::to_string),
        key: key.map(str::to_string),
        hop: None,
    };
    let mut o = String::new();
    let _ = writeln!(o, "format = 1");
    let _ = writeln!(o, "name = {}", quote(&p.name));
    if let Some(d) = p.description.as_deref().filter(|d| !d.is_empty()) {
        let _ = writeln!(o, "description = {}", quote(d));
    }
    if p.fail_on_rejected {
        let _ = writeln!(o, "fail-on-rejected = true");
    }
    if p.keep_failures {
        let _ = writeln!(o, "keep-failures = true");
    }
    definition::write_tags(&mut o, &p.tags);
    definition::write_accept_findings(&mut o, &p.accept_findings);
    if !p.parameters.is_empty() {
        let _ = writeln!(o, "\n[parameters]");
        for (k, v) in &p.parameters {
            let _ = writeln!(o, "{} = {}", key(k), quote(v));
        }
    }
    let mut first_problem = None;
    let wf = p.is_workflow();
    for s in &p.steps {
        let _ = writeln!(o, "\n[[{}]]", if wf { "actions" } else { "steps" });
        let _ = writeln!(o, "name = {}", quote(&s.name));
        let _ = writeln!(o, "type = {}", quote(&s.ty));
        for f in &s.fields {
            let v = f.value.trim();
            if v.is_empty() {
                continue;
            }
            // Each value on its own first, to say which one is wrong.
            if let Err(e) = format!("x = {v}").parse::<Table>()
                && first_problem.is_none()
            {
                let msg = e.message().to_string();
                first_problem = Some(problem(
                    format!("`{}` of step `{}`: not a valid value: {msg}", f.key, s.name),
                    Some(&s.name),
                    Some(&f.key),
                ));
            }
            let _ = writeln!(o, "{} = {v}", key(&f.key));
        }
    }
    for h in &p.hops {
        let _ = writeln!(
            o,
            "\n[[hops]]\nfrom = {}\nto = {}",
            quote(&h.from),
            quote(&h.to)
        );
        if !matches!(h.when.as_str(), "" | "rows" | "success") || (wf && h.when == "rows") {
            let _ = writeln!(o, "when = {}", quote(&h.when));
        }
    }
    definition::write_canvas_notes(&mut o, &p.canvas_notes);
    definition::write_setting_notes(&mut o, &p.setting_notes);
    definition::write_source_comments(&mut o, &p.source_comments);
    let placed: Vec<_> = p
        .steps
        .iter()
        .filter_map(|s| p.layout.get(&s.name).map(|xy| (&s.name, xy)))
        .collect();
    if !placed.is_empty() {
        let _ = writeln!(o, "\n[layout]");
        for (n, [x, y]) in placed {
            let _ = writeln!(o, "{} = [{x}, {y}]", key(n));
        }
    }
    if let Some(pr) = first_problem {
        return Answer {
            pipeline: None,
            toml: o,
            problem: Some(pr),
            notes: Vec::new(),
        };
    }
    if wf {
        return match workflow::parse(&o) {
            Ok(def) => Answer {
                pipeline: None,
                toml: def.to_toml(),
                problem: None,
                notes: Vec::new(),
            },
            Err(e) => Answer {
                pipeline: None,
                problem: Some(Problem::from_engine(e, Some(p))),
                toml: o,
                notes: Vec::new(),
            },
        };
    }
    match definition::parse(&o) {
        Ok(def) => Answer {
            pipeline: None,
            toml: def.to_toml(),
            problem: None,
            notes: Vec::new(),
        },
        Err(e) => Answer {
            pipeline: None,
            problem: Some(Problem::from_engine(e, Some(p))),
            toml: o,
            notes: Vec::new(),
        },
    }
}

/// Imports an Apache Hop pipeline or workflow saved at `path`.
pub fn import_hop(path: &Path) -> Answer {
    let imported = (|| -> Result<(String, Vec<String>), String> {
        let file = hoppin_hop::model::HopFile::read(path)?;
        match file.kind {
            hoppin_hop::model::Kind::Pipeline => {
                let imported = hoppin_hop::import::import(path, &[])?;
                Ok((imported.definition.to_toml(), imported.notes))
            }
            hoppin_hop::model::Kind::Workflow => {
                let imported = hoppin_hop::import_wf::import_workflow(path, &[])?;
                let mut notes = imported.notes;
                if !imported.runs.is_empty() || file.steps.iter().any(|step| !step.runs.is_empty())
                {
                    notes.push("Referenced child pipelines, workflows or tests are not imported here; import and save them separately before running".into());
                }
                Ok((imported.definition.to_toml(), notes))
            }
        }
    })();
    match imported {
        Ok((toml, notes)) => {
            let mut a = parse_text(&toml);
            a.notes = notes;
            a
        }
        Err(e) => Answer {
            pipeline: None,
            toml: String::new(),
            problem: Some(Problem::from_engine(e, None)),
            notes: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"
name = "売上"

[parameters]
YM = "202611"

[[steps]]
name = "明細"
type = "csv-input"
file = "売上_${YM}.csv"

[[steps]]
name = "列"
type = "rename"
columns = { "金額" = "売上金額" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

    #[test]
    fn parse_gives_every_link_and_inline_values() {
        let a = parse_text(SRC);
        assert_eq!(a.problem, None);
        let p = a.pipeline.unwrap();
        assert_eq!(p.parameters, [("YM".to_string(), "202611".to_string())]);
        assert_eq!(p.steps[0].fields[0].value, "\"売上_${YM}.csv\"");
        assert_eq!(p.steps[1].fields[0].key, "columns");
        assert_eq!(p.steps[1].fields[0].value, "{ \"金額\" = \"売上金額\" }");
        // The order written becomes explicit hops.
        assert_eq!(p.hops.len(), 2);
        assert_eq!(
            (p.hops[1].from.as_str(), p.hops[1].to.as_str()),
            ("列", "出力")
        );
    }

    #[test]
    fn settings_of_the_whole_file_are_kept() {
        let wf = "keep-failures = true\n[[actions]]\nname = \"a\"\ntype = \"success\"\n";
        for (src, line) in [
            (
                format!("fail-on-rejected = true\n{SRC}"),
                "fail-on-rejected = true",
            ),
            (wf.to_string(), "keep-failures = true"),
        ] {
            let p = parse_text(&src).pipeline.unwrap();
            // As it goes to the page and back.
            let p: Pipeline = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
            let saved = compose(&p);
            assert_eq!(saved.problem, None);
            assert!(saved.toml.contains(line), "{}", saved.toml);
        }
    }

    #[test]
    fn importing_hop_then_editor_save_retains_annotations() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/hop/convert/売上変換.hpl");
        let xml = std::fs::read_to_string(fixture).unwrap().replace("<notepads>", "<notepads><notepad><note>注釈\n改行</note><xloc>14</xloc><yloc>20</yloc><fontname>日本語</fontname></notepad>");
        let path =
            std::env::temp_dir().join(format!("hoppin-notes-api-{}.hpl", std::process::id()));
        std::fs::write(&path, xml).unwrap();
        let answer = import_hop(&path);
        std::fs::remove_file(path).unwrap();
        assert!(answer.problem.is_none(), "{:?}", answer.problem);
        assert!(!answer.notes.iter().any(|n| n.contains("canvas note")));
        let pipeline = answer.pipeline.unwrap();
        let saved = compose(&pipeline);
        assert!(saved.problem.is_none(), "{:?}", saved.problem);
        let reopened = parse_text(&saved.toml).pipeline.unwrap();
        assert_eq!(reopened.canvas_notes, pipeline.canvas_notes);
        assert_eq!(reopened.canvas_notes[0].text, "注釈\n改行");
        assert!(
            reopened.canvas_notes[0]
                .hop_source
                .as_ref()
                .unwrap()
                .contains("日本語")
        );
    }

    #[test]
    fn source_comments_round_trip_without_changing_line_endings() {
        for src in [
            "[[steps]]\nname='input'\ntype='csv-input'\nfile='in.csv'\n",
            "[[actions]]\nname='done'\ntype='success'\n",
        ] {
            let mut pipeline = parse_text(src).pipeline.unwrap();
            pipeline.source_comments.push(definition::SourceComment {
                parent: "/pipeline[1]/transform[2]".into(),
                before_child: 2,
                text_offset: 5,
                text: "日本語\r\n2行目 & <説明>".into(),
                generated_header: true,
            });
            let saved = compose(&pipeline);
            assert!(saved.problem.is_none(), "{:?}", saved.problem);
            let again = parse_text(&saved.toml);
            assert!(again.problem.is_none(), "{:?}", again.problem);
            assert_eq!(
                again.pipeline.unwrap().source_comments,
                pipeline.source_comments
            );
            let invalid = format!(
                "{src}\n[[source_comments]]\nparent='/'\nbefore_child=-1\ntext_offset=0\ntext='x'\n"
            );
            assert!(parse_text(&invalid).pipeline.is_none());
        }
    }

    #[test]
    fn setting_descriptions_round_trip_and_invalid_data_is_not_discarded() {
        for src in [
            "[[steps]]\nname='入力'\ntype='csv-input'\nfile='in.csv'\n",
            "[[actions]]\nname='入力'\ntype='log'\ntext='x'\n",
        ] {
            let mut model = parse_text(src).pipeline.unwrap();
            model.setting_notes.push(definition::SettingNote {
                step: "入力".into(),
                key: "file".into(),
                text: "一行目\n二行目 ".into(),
            });
            model.setting_notes.push(definition::SettingNote {
                step: "後で追加".into(),
                key: "unknown".into(),
                text: "保存する".into(),
            });
            let saved = compose(&model);
            assert!(saved.problem.is_none(), "{:?}", saved.problem);
            let reopened = parse_text(&saved.toml);
            assert!(reopened.problem.is_none(), "{:?}", reopened.problem);
            assert_eq!(
                reopened.pipeline.unwrap().setting_notes,
                model.setting_notes
            );
            let duplicate = format!(
                "{src}\n[[setting_notes]]\nstep='入力'\nkey='file'\ntext='a'\n[[setting_notes]]\nstep='入力'\nkey='file'\ntext='b'\n"
            );
            let invalid = parse_text(&duplicate);
            assert!(invalid.pipeline.is_none());
            assert!(invalid.problem.unwrap().message.contains("duplicate"));
        }
    }

    #[test]
    fn canvas_notes_survive_editor_roundtrip_for_both_kinds() {
        for src in [
            "[[steps]]\nname='input'\ntype='csv-input'\nfile='in.csv'\n",
            "[[actions]]\nname='done'\ntype='success'\n",
        ] {
            let note = definition::CanvasNote {
                text: "一行目\n二行目 ".into(),
                x: Some(80),
                y: Some(30),
                width: Some(200),
                height: Some(42),
                hop_source: Some("{\"fontname\":\"Noto Sans\"}".into()),
            };
            let mut pipeline = parse_text(src).pipeline.unwrap();
            pipeline.canvas_notes.push(note.clone());
            pipeline.canvas_notes.push(definition::CanvasNote {
                text: "もう一つ".into(),
                ..Default::default()
            });
            let written = compose(&pipeline);
            assert!(
                written.problem.is_none(),
                "{:?} {}",
                written.problem,
                written.toml
            );
            let reopened = parse_text(&written.toml);
            assert!(reopened.problem.is_none(), "{:?}", reopened.problem);
            let notes = reopened.pipeline.unwrap().canvas_notes;
            assert_eq!(notes, pipeline.canvas_notes);
            assert_eq!(notes[0], note);
        }
        let invalid = format!("{SRC}\n[[canvas_notes]]\ntext='x'\nwidth='invalid'\n");
        let answer = parse_text(&invalid);
        assert!(answer.pipeline.is_none());
        assert!(answer.problem.unwrap().message.contains("canvas_notes"));
    }

    #[test]
    fn multiline_action_description_is_editable_and_round_trips() {
        let src = "[[actions]]\nname='取込'\ntype='success'\nnote=\"行1\\n行2\\t注意\"\n";
        let first = parse_text(src);
        assert!(first.problem.is_none());
        let model = first.pipeline.unwrap();
        let note = model.steps[0]
            .fields
            .iter()
            .find(|f| f.key == "note")
            .unwrap();
        assert_eq!(note.value, "\"行1\\n行2\\t注意\"");
        let saved = compose(&model);
        assert!(saved.problem.is_none(), "{:?}", saved.problem);
        let again = parse_text(&saved.toml).pipeline.unwrap();
        assert_eq!(again.steps[0].fields, model.steps[0].fields);
    }

    #[test]
    fn compose_round_trips() {
        let mut p = parse_text(SRC).pipeline.unwrap();
        p.layout.insert("明細".into(), [40, 80]);
        let a = compose(&p);
        assert_eq!(a.problem, None, "{}", a.toml);
        assert!(a.toml.contains("[layout]"), "{}", a.toml);
        let again = parse_text(&a.toml).pipeline.unwrap();
        assert_eq!(again.steps, p.steps);
        assert_eq!(again.hops, p.hops);
        assert_eq!(again.layout["明細"], [40, 80]);
    }

    #[test]
    fn problems_name_the_step_and_key() {
        let mut p = parse_text(SRC).pipeline.unwrap();
        p.steps[1].fields[0].value = "{ \"金額\" = ".into();
        let pr = compose(&p).problem.unwrap();
        assert_eq!(pr.step.as_deref(), Some("列"));
        assert_eq!(pr.key.as_deref(), Some("columns"));

        let mut p = parse_text(SRC).pipeline.unwrap();
        p.steps[2].fields.clear();
        let pr = compose(&p).problem.unwrap();
        assert_eq!(pr.step.as_deref(), Some("出力"), "{}", pr.message);
        assert!(pr.message.contains("needs `file`"), "{}", pr.message);

        let mut p = parse_text(SRC).pipeline.unwrap();
        p.hops[1].to = "無い".into();
        let pr = compose(&p).problem.unwrap();
        assert_eq!(pr.hop, Some(1), "{}", pr.message);
    }

    #[test]
    fn invalid_files_still_open() {
        let a = parse_text(&SRC.replace("csv-output", "csv-outptu"));
        let pr = a.problem.unwrap();
        assert!(
            pr.message.contains("did you mean `csv-output`"),
            "{}",
            pr.message
        );
        assert_eq!(pr.step.as_deref(), Some("出力"));
        assert_eq!(a.pipeline.unwrap().steps.len(), 3);
        assert!(parse_text("name = ").pipeline.is_none());
    }

    #[test]
    fn hop_pipeline_imports_with_positions() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert/売上変換.hpl");
        let a = import_hop(&path);
        assert_eq!(a.problem, None);
        let p = a.pipeline.unwrap();
        assert!(!p.steps.is_empty());
        assert!(p.steps.iter().all(|s| p.layout.contains_key(&s.name)));
    }

    #[test]
    fn every_setting_has_a_name_in_the_web_ui() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web/src/lib/editor/settingLabels.ts"
        );
        // Not part of the published crate.
        let Ok(labels) = std::fs::read_to_string(path) else {
            return;
        };
        let missing: Vec<String> = step_types()
            .iter()
            .flat_map(|s| s.keys.iter().map(move |k| (s.ty, *k)))
            .filter(|(ty, k)| {
                !labels.contains(&format!("  '{k}': ["))
                    && !labels.contains(&format!("  '{ty}.{k}': ["))
            })
            .map(|(ty, k)| format!("{ty}.{k}"))
            .collect();
        assert!(
            missing.is_empty(),
            "add these to settingLabels.ts: {missing:?}"
        );
    }

    #[test]
    fn step_types_have_keys() {
        let t = step_types();
        let excel = t.iter().find(|t| t.ty == "excel-input").unwrap();
        assert_eq!(excel.role, "input");
        assert!(excel.keys.contains(&"range"));
        assert_eq!(
            t.iter().find(|t| t.ty == "filter").unwrap().role,
            "transform"
        );
        assert_eq!(t.iter().find(|t| t.ty == "db-sync").unwrap().role, "output");
        let grid = t.iter().find(|t| t.ty == "data-grid").unwrap();
        assert_eq!(grid.role, "input");
        assert!(grid.keys.contains(&"rows"));
    }

    /// Every Hop pipeline and workflow in `fixtures/hop`, imported.
    fn fixture_definitions() -> Vec<(std::path::PathBuf, String)> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if matches!(p.extension().and_then(|e| e.to_str()), Some("hpl" | "hwf")) {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop"),
            &mut files,
        );
        files.sort();
        assert!(files.len() > 20, "{files:?}");
        files
            .into_iter()
            .filter_map(|f| {
                let toml = if f.extension().is_some_and(|e| e == "hwf") {
                    hoppin_hop::import_wf::import_workflow(&f, &[])
                        .ok()?
                        .definition
                        .to_toml()
                } else {
                    hoppin_hop::import::import(&f, &[])
                        .ok()?
                        .definition
                        .to_toml()
                };
                Some((f, toml))
            })
            .collect()
    }

    /// The steps in the order written, as explicit hops.
    fn explicit(
        mut d: hoppin_engine::definition::PipelineDef,
    ) -> hoppin_engine::definition::PipelineDef {
        if d.hops.is_empty() {
            d.hops = d
                .steps
                .windows(2)
                .map(|w| hoppin_engine::definition::HopDef {
                    from: w[0].name.clone(),
                    to: w[1].name.clone(),
                    when: Default::default(),
                })
                .collect();
        }
        d
    }

    #[test]
    fn opening_and_saving_keeps_the_meaning() {
        // Open in the editor, save, open the saved file and save again: the
        // definition the engine reads stays the same and the second save
        // writes the same text as the first.
        let defs = fixture_definitions();
        assert!(defs.len() >= 20, "{}", defs.len());
        assert!(defs.iter().any(|(_, t)| t.contains("[[actions]]")));
        for (file, toml) in defs {
            let opened = parse_text(&toml);
            assert_eq!(opened.problem, None, "{}", file.display());
            let saved = compose(&opened.pipeline.unwrap());
            assert_eq!(saved.problem, None, "{}", file.display());
            let again = compose(&parse_text(&saved.toml).pipeline.unwrap());
            assert_eq!(again.toml, saved.toml, "{}", file.display());
            if toml.contains("[[actions]]") {
                let before = hoppin_engine::workflow::parse(&toml).unwrap();
                let after = hoppin_engine::workflow::parse(&saved.toml).unwrap();
                assert_eq!(after, before, "{}", file.display());
            } else {
                let before = explicit(hoppin_engine::definition::parse(&toml).unwrap());
                let after = explicit(hoppin_engine::definition::parse(&saved.toml).unwrap());
                assert_eq!(after, before, "{}", file.display());
            }
        }
    }
}
