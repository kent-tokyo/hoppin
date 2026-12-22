//! Canvas notes, setting notes and source comments kept in a definition.

use super::*;

/// A canvas annotation. The original Hop element is retained as JSON so
/// display settings Hoppin does not yet render are not discarded.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasNote {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Snapshot of the imported Hop element. `text` and geometry above are
    /// authoritative after editing; this retains otherwise unsupported settings.
    pub hop_source: Option<String>,
}

/// Parse notes strictly so malformed annotations cannot be silently lost.
pub fn parse_canvas_notes(value: &Value) -> Result<Vec<CanvasNote>, String> {
    value
        .clone()
        .try_into()
        .map_err(|e| format!("canvas_notes: {e}"))
}

/// Write notes outside the preceding TOML table.
pub fn write_canvas_notes(out: &mut String, notes: &[CanvasNote]) {
    for note in notes {
        let _ = writeln!(out, "\n[[canvas_notes]]");
        let _ = writeln!(out, "text = {}", q(&note.text));
        for (key, value) in [
            ("x", note.x),
            ("y", note.y),
            ("width", note.width),
            ("height", note.height),
        ] {
            if let Some(value) = value {
                let _ = writeln!(out, "{key} = {value}");
            }
        }
        if let Some(source) = &note.hop_source {
            let _ = writeln!(out, "hop_source = {}", q(source));
        }
    }
}

/// A description attached to a step or action setting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingNote {
    pub step: String,
    pub key: String,
    pub text: String,
}

pub fn parse_setting_notes(value: &Value) -> Result<Vec<SettingNote>, String> {
    let notes: Vec<SettingNote> = value
        .clone()
        .try_into()
        .map_err(|e| format!("setting_notes: {e}"))?;
    let mut seen = BTreeSet::new();
    for note in &notes {
        if note.step.is_empty() || note.key.is_empty() {
            return Err("setting_notes: step and key must not be empty".into());
        }
        if !seen.insert((&note.step, &note.key)) {
            return Err(format!(
                "setting_notes: duplicate description for `{}` / `{}`",
                note.step, note.key
            ));
        }
    }
    Ok(notes)
}

pub fn write_setting_notes(out: &mut String, notes: &[SettingNote]) {
    for note in notes {
        let _ = writeln!(
            out,
            "\n[[setting_notes]]\nstep = {}\nkey = {}\ntext = {}",
            q(&note.step),
            q(&note.key),
            q(&note.text)
        );
    }
}

/// An XML source comment and its approximate position in the original tree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceComment {
    pub parent: String,
    pub before_child: usize,
    pub text_offset: usize,
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_header: bool,
}

pub fn parse_source_comments(value: &Value) -> Result<Vec<SourceComment>, String> {
    value
        .clone()
        .try_into()
        .map_err(|e| format!("source_comments: {e}"))
}

pub fn write_source_comments(out: &mut String, comments: &[SourceComment]) {
    for comment in comments {
        let _ = writeln!(
            out,
            "\n[[source_comments]]\nparent = {}\nbefore_child = {}\ntext_offset = {}\ntext = {}",
            q(&comment.parent),
            comment.before_child,
            comment.text_offset,
            serde_json::to_string(&comment.text)
                .expect("strings are JSON serializable")
                .replace('\u{7f}', "\\u007f")
        );
        if comment.generated_header {
            out.push_str("generated_header = true\n");
        }
    }
}
