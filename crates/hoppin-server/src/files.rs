//! Finding pipeline and workflow files in the folder `hoppin serve` was
//! started in, to search them and open them in the editor.
//!
//! Hoppin definitions (`*.toml` with `[[steps]]` or `[[actions]]`) and
//! Apache Hop pipelines and workflows (`*.hpl`, `*.hwf`) are listed, up to [`MAX_FILES`], skipping
//! hidden folders and build folders. Only files under the folder can be
//! opened.

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::pipeline::{Answer, import_hop, parse_text};

/// Most files listed.
pub const MAX_FILES: usize = 500;
/// Most folder levels searched below the start folder.
pub(crate) const MAX_DEPTH: usize = 6;
/// Folders never searched.
pub(crate) const SKIP: &[&str] = &["node_modules", "target", "__pycache__"];

/// One file found.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    /// Relative to the folder, with `/`.
    pub path: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    /// `pipeline` or `workflow`.
    pub kind: String,
    /// `hoppin` or `hop`.
    pub format: String,
    pub steps: Vec<String>,
    pub types: Vec<String>,
    /// Milliseconds since 1970.
    pub modified: u64,
    /// The file could not be read as a pipeline.
    pub problem: Option<String>,
}

/// Answer of `GET /api/pipeline/files`.
#[derive(Debug, Serialize)]
pub struct FindAnswer {
    pub folder: String,
    pub files: Vec<Found>,
    /// More files than [`MAX_FILES`] matched.
    pub more: bool,
}

pub(crate) fn candidates_all(dir: &Path, out: &mut Vec<PathBuf>) {
    candidates(dir, 0, out);
}

fn candidates(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if depth < MAX_DEPTH && !name.starts_with('.') && !SKIP.contains(&name.as_ref()) {
                candidates(&e.path(), depth + 1, out);
            }
        } else if ft.is_file() {
            let lower = name.to_ascii_lowercase();
            if (lower.ends_with(".toml") && lower != "cargo.toml")
                || lower.ends_with(".hpl")
                || lower.ends_with(".hwf")
            {
                out.push(e.path());
            }
        }
    }
}

pub(crate) fn is_hop(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".hpl") || lower.ends_with(".hwf")
}

/// Whether `text` is a definition: other TOML files (settings, lock files)
/// are not listed.
pub(crate) fn is_definition(text: &str) -> bool {
    text.parse::<toml::Table>()
        .is_ok_and(|t| t.contains_key("steps") || t.contains_key("actions"))
}

pub(crate) fn describe(base: &Path, path: &Path) -> Option<Found> {
    let rel = path.strip_prefix(base).ok()?;
    let rel = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    let hop = is_hop(&rel);
    let answer = if hop {
        import_hop(path)
    } else {
        let text = std::fs::read_to_string(path).ok()?;
        if !is_definition(&text) {
            return None;
        }
        parse_text(&text)
    };
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = stem
        .strip_suffix(".hoppin.toml")
        .or_else(|| stem.strip_suffix(".toml"))
        .or_else(|| stem.strip_suffix(".hpl"))
        .or_else(|| stem.strip_suffix(".hwf"))
        .unwrap_or(&stem)
        .to_string();
    let p = answer.pipeline.unwrap_or_default();
    let workflow_file = rel.to_ascii_lowercase().ends_with(".hwf");
    Some(Found {
        path: rel,
        name: if p.name.is_empty() {
            stem
        } else {
            p.name.clone()
        },
        description: p.description.clone().unwrap_or_default(),
        tags: p.tags.clone(),
        kind: if p.is_workflow() || (p.kind.is_empty() && workflow_file) {
            "workflow"
        } else {
            "pipeline"
        }
        .into(),
        format: if hop { "hop" } else { "hoppin" }.into(),
        steps: p.steps.iter().map(|s| s.name.clone()).collect(),
        types: {
            let mut t: Vec<String> = p.steps.iter().map(|s| s.ty.clone()).collect();
            t.sort();
            t.dedup();
            t
        },
        modified,
        problem: answer.problem.map(|pr| pr.message),
    })
}

/// Text for matching: NFKC (full-width letters and digits, half-width
/// katakana), lower case, hiragana as katakana.
fn fold(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfkc()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{3041}'..='\u{3096}' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// Whether every word of `q` is in the file's path, name, description, tags,
/// step names or step types (case, width and kana do not matter).
fn matches(f: &Found, q: &str) -> bool {
    let hay = [
        f.path.as_str(),
        f.name.as_str(),
        f.description.as_str(),
        &f.tags.join("\n"),
        &f.steps.join("\n"),
        &f.types.join("\n"),
    ]
    .join("\n");
    let hay = fold(&hay);
    fold(q).split_whitespace().all(|w| hay.contains(w))
}

/// Pipelines and workflows under `base` matching `q` (all when empty),
/// newest first.
pub fn find(base: &Path, q: &str) -> FindAnswer {
    find_upto(base, q, MAX_FILES)
}

/// Like [`find`], with at most `limit` files.
pub(crate) fn find_upto(base: &Path, q: &str, limit: usize) -> FindAnswer {
    let mut paths = Vec::new();
    candidates(base, 0, &mut paths);
    let mut files: Vec<Found> = paths
        .iter()
        .filter_map(|p| describe(base, p))
        .filter(|f| matches(f, q))
        .collect();
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    let more = files.len() > limit;
    files.truncate(limit);
    FindAnswer {
        folder: base.display().to_string(),
        files,
        more,
    }
}

/// Opens `rel` (as listed by [`find`]) in the editor.
pub fn open(base: &Path, rel: &str) -> Result<Answer, String> {
    let p = Path::new(rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!(
            "{rel}: only files in the folder hoppin serve was started in can be opened"
        ));
    }
    let path = base.join(p);
    if !path.is_file() {
        return Err(format!("{rel}: no such file"));
    }
    if is_hop(rel) {
        Ok(import_hop(&path))
    } else {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{rel}: {e}"))?;
        Ok(parse_text(&text))
    }
}

/// Held while a definition is read, compared and replaced or moved, so that
/// two changes at once do not undo each other.
pub(crate) fn changing() -> std::sync::MutexGuard<'static, ()> {
    static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    CHANGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The version of a definition, to notice that it was changed since opened.
pub(crate) fn fingerprint(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Replaces the file `path` with `text`: written next to it first, so a
/// stop in the middle leaves the old one.
/// Writes a file that was not there, never over one.
pub(crate) fn create_text(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let what = |e: std::io::Error| e.to_string();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(what)?;
    file.write_all(text.as_bytes()).map_err(what)?;
    file.sync_all().map_err(what)
}

pub(crate) fn save_text(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let what = |e: std::io::Error| format!("{}: {e}", path.display());
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut new = tempfile::Builder::new()
        .prefix(".hoppin-")
        .tempfile_in(dir)
        .map_err(what)?;
    new.write_all(text.as_bytes()).map_err(what)?;
    // Temporary files are private; the definition keeps who may read it.
    let old = std::fs::metadata(path).map_err(what)?;
    std::fs::set_permissions(new.path(), old.permissions()).map_err(what)?;
    new.as_file().sync_all().map_err(what)?;
    new.persist(path).map(|_| ()).map_err(|e| what(e.error))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: &str = r#"
name = "東京の売上"
description = "店舗別の月次集計"

[[steps]]
name = "売上"
type = "csv-input"
file = "売上.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

    #[test]
    fn hop_workflows_are_found_and_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert/月次処理.hwf");
        std::fs::copy(fixture, dir.path().join("月次.HWF")).unwrap();
        std::fs::write(dir.path().join("broken.hwf"), "<broken/>").unwrap();
        let listing = find(dir.path(), "");
        let workflow = listing.files.iter().find(|f| f.path == "月次.HWF").unwrap();
        assert_eq!(workflow.kind, "workflow");
        assert_eq!(workflow.format, "hop");
        assert!(workflow.problem.is_none(), "{:?}", workflow.problem);
        assert!(workflow.steps.iter().any(|name| name == "売上変換"));
        let broken = listing
            .files
            .iter()
            .find(|f| f.path == "broken.hwf")
            .unwrap();
        assert_eq!(broken.kind, "workflow");
        assert!(broken.problem.is_some());
        let opened = open(dir.path(), "月次.HWF").unwrap();
        assert!(
            opened
                .notes
                .iter()
                .any(|note| note.contains("child pipelines"))
        );
        let pipeline = opened.pipeline.unwrap();
        assert!(pipeline.is_workflow());
        assert_eq!(pipeline.layout.get("売上変換"), Some(&[500, 75]));
        assert!(
            pipeline
                .steps
                .iter()
                .find(|s| s.name == "売上変換")
                .unwrap()
                .fields
                .iter()
                .any(|f| f.value.contains("売上変換.hoppin.toml"))
        );
    }

    #[test]
    fn pipelines_are_found_and_searched() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("月次");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(dir.path().join(".hoppin")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules")).unwrap();
        std::fs::write(sub.join("tokyo.hoppin.toml"), DEF).unwrap();
        std::fs::write(dir.path().join(".hoppin/hidden.toml"), DEF).unwrap();
        std::fs::write(dir.path().join("node_modules/x.toml"), DEF).unwrap();
        std::fs::write(dir.path().join("settings.toml"), "a = 1\n").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), DEF).unwrap();

        let all = find(dir.path(), "");
        let paths: Vec<_> = all.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["月次/tokyo.hoppin.toml"]);
        let f = &all.files[0];
        assert_eq!(f.name, "東京の売上");
        assert_eq!(f.steps, ["売上", "出力"]);
        assert_eq!(f.types, ["csv-input", "csv-output"]);
        assert_eq!(f.problem, None);

        assert_eq!(find(dir.path(), "月次 集計").files.len(), 1);
        assert_eq!(find(dir.path(), "CSV-OUTPUT").files.len(), 1);
        assert_eq!(find(dir.path(), "大阪").files.len(), 0);
        // Width, case and kana do not matter.
        assert_eq!(find(dir.path(), "ＣＳＶ－ＩＮＰＵＴ　集計").files.len(), 1);
        assert_eq!(fold("ＣＳＶ　ｳﾘｱｹﾞ うりあげ"), "csv ウリアゲ ウリアゲ");

        let a = open(dir.path(), "月次/tokyo.hoppin.toml").unwrap();
        assert_eq!(a.pipeline.unwrap().name, "東京の売上");
        assert!(open(dir.path(), "../x.toml").is_err());
        assert!(open(dir.path(), "/etc/passwd").is_err());
        assert!(open(dir.path(), "無い.toml").is_err());
    }
}
