//! The library: every pipeline and workflow in the folder `hoppin serve`
//! was started in, with its tags and last run, and organizing them.
//!
//! Folders are the real folders on disk. Tags are kept in the definition
//! itself (`tags = ["monthly"]`), so they travel with the file; Apache Hop
//! files have none. Moving a file never overwrites another one, and first
//! says what the move may break: files that refer to it, and paths in it
//! that are read from its own folder.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use axum::Json;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hoppin_engine::checkpoint::state_file;
use hoppin_engine::definition::{parse_tags, write_tags};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::approval;
use crate::auth::Who;
use crate::files::{self, Found, MAX_DEPTH, SKIP, find_upto, is_hop};
use crate::pipeline::{self, Pipeline};
use crate::run::{self, RunEntry, RunState};
use crate::{ApiError, bad_request, base_dir, history, server_error, versions};

/// Most files in the library.
const MAX_LIBRARY: usize = 5000;

/// How the last run of a file ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastRun {
    pub id: u64,
    /// When it started, in milliseconds since 1970.
    pub at: u64,
    /// `ok`, `failed`, `partial`, `cancelled` or `running`.
    pub result: &'static str,
}

impl LastRun {
    pub(crate) fn of(r: &RunEntry) -> LastRun {
        LastRun {
            id: r.id,
            at: r.started_at,
            result: match (r.done, r.state) {
                (false, _) => "running",
                (true, Some(RunState::Cancelled)) => "cancelled",
                (true, Some(RunState::Partial)) => "partial",
                (true, _) if r.ok => "ok",
                _ => "failed",
            },
        }
    }
}

/// One file of the library.
#[derive(Debug, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub file: Found,
    pub last_run: Option<LastRun>,
}

/// Answer of `GET /api/library`.
#[derive(Debug, Serialize)]
pub struct Library {
    pub folder: String,
    pub files: Vec<Item>,
    /// More files than are listed.
    pub more: bool,
}

/// The last run of each of `found`, in the same order. A run of a saved
/// file is noted with its path. One started in the editor or by a schedule
/// has only the definition's name: when several files share a name, only a
/// run of exactly that definition counts. So do runs of a file since moved.
pub(crate) fn last_runs(base: &Path, found: &[Found], runs: &[RunEntry]) -> Vec<Option<LastRun>> {
    let mut shared: HashMap<(&str, &str), usize> = HashMap::new();
    for f in found {
        *shared.entry((&f.kind, &f.name)).or_default() += 1;
    }
    let listed: HashSet<&str> = found.iter().map(|f| f.path.as_str()).collect();
    // Newest first, so the first one seen is the last run.
    let mut by_file: HashMap<&str, &RunEntry> = HashMap::new();
    let mut by_name: HashMap<(&str, &str), &RunEntry> = HashMap::new();
    let mut by_version: HashMap<&str, &RunEntry> = HashMap::new();
    for r in runs {
        match r.file.as_deref() {
            Some(file) if listed.contains(file) => {
                by_file.entry(file).or_insert(r);
            }
            _ => {
                by_name.entry((&r.kind, &r.name)).or_insert(r);
                by_version.entry(&r.version).or_insert(r);
            }
        }
    }
    found
        .iter()
        .map(|f| {
            let key = (f.kind.as_str(), f.name.as_str());
            let named = by_name.get(&key).copied().and_then(|r| {
                if shared[&key] == 1 {
                    return Some(r);
                }
                let p = files::open(base, &f.path).ok()?.pipeline?;
                by_version.get(history::version(&p).as_str()).copied()
            });
            by_file
                .get(f.path.as_str())
                .copied()
                .into_iter()
                .chain(named)
                .max_by_key(|r| r.id)
                .map(LastRun::of)
        })
        .collect()
}

/// `GET /api/library`
pub(crate) async fn list() -> Response {
    let runs = run::latest().await;
    let answer = tokio::task::spawn_blocking(move || {
        let base = base_dir();
        let found = find_upto(&base, "", MAX_LIBRARY);
        let last = last_runs(&base, &found.files, &runs);
        Library {
            folder: found.folder,
            files: found
                .files
                .into_iter()
                .zip(last)
                .map(|(file, last_run)| Item { file, last_run })
                .collect(),
            more: found.more,
        }
    })
    .await;
    match answer {
        Ok(a) => Json(a).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

/// `rel` under `base`, when it is a definition file really inside it.
pub(crate) fn definition_path(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    if rel.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!(
            "{rel}: only files in the folder hoppin serve was started in can be changed"
        ));
    }
    let path = base.join(p);
    let lower = rel.to_ascii_lowercase();
    if !path.is_file() {
        return Err(format!("{rel}: no such file"));
    }
    if !is_hop(rel) && !lower.ends_with(".toml") {
        return Err(format!("{rel}: not a pipeline or workflow file"));
    }
    inside(base, &path, rel)?;
    if !is_hop(rel) && !files::is_definition(&read(&path, rel)?) {
        return Err(format!("{rel}: not a pipeline or workflow file"));
    }
    Ok(path)
}

/// Refuses links and paths that lead out of `base`.
fn inside(base: &Path, path: &Path, rel: &str) -> Result<(), String> {
    let real = |p: &Path| p.canonicalize().map_err(|e| format!("{rel}: {e}"));
    let link = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{rel}: {e}"))?
        .file_type()
        .is_symlink();
    if link || !real(path)?.starts_with(real(base)?) {
        return Err(format!(
            "{rel}: a link, or outside the folder hoppin serve was started in"
        ));
    }
    Ok(())
}

fn read(path: &Path, rel: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))
}

/// `src` with its `tags` set to `tags`; everything else, comments
/// included, stays as written.
fn with_tags(src: &str, tags: &[String]) -> Result<String, String> {
    let bad = |e: toml::de::Error| format!("not a valid definition file: {}", e.to_string().trim());
    let mut want: Table = src.parse().map_err(bad)?;
    want.remove("tags");
    if !tags.is_empty() {
        let list = tags.iter().cloned().map(Value::String).collect();
        want.insert("tags".into(), Value::Array(list));
    }
    let mut line = String::new();
    write_tags(&mut line, tags);
    let line = line.trim_end();

    let spans = toml::de::DeTable::parse(src).map_err(bad)?;
    let mut old = None;
    let mut after = None;
    for (k, v) in spans.get_ref() {
        match k.get_ref().as_ref() {
            "tags" => old = Some(k.span().start..v.span().end),
            // Under the last of these that is there.
            "format" | "name" | "description" => after = after.max(Some(v.span().end)),
            _ => {}
        }
    }
    let line_end = |from: usize| src[from..].find('\n').map_or(src.len(), |n| from + n + 1);
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(src.len() + line.len() + 2);
    match (old, after) {
        (Some(old), _) if tags.is_empty() => {
            // The whole line goes, unless a comment follows on it.
            let end = line_end(old.end);
            let rest = src[old.end..end].trim();
            out.push_str(&src[..old.start]);
            out.push_str(&src[if rest.is_empty() { end } else { old.end }..]);
        }
        (Some(old), _) => {
            out.push_str(&src[..old.start]);
            out.push_str(line);
            out.push_str(&src[old.end..]);
        }
        (None, _) if tags.is_empty() => return Ok(src.to_string()),
        (None, after) => {
            let at = after.map_or(0, line_end);
            out.push_str(&src[..at]);
            if at > 0 && !src[..at].ends_with('\n') {
                out.push_str(newline);
            }
            out.push_str(line);
            out.push_str(newline);
            out.push_str(&src[at..]);
        }
    }
    // Nothing but the tags may have changed.
    let sorted = |t: &Table| -> BTreeMap<String, Value> {
        t.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    match out.parse::<Table>() {
        Ok(got) if sorted(&got) == sorted(&want) => Ok(out),
        _ => Err("the tags could not be written into this file; add them in the editor".into()),
    }
}

#[derive(Deserialize)]
pub(crate) struct SetTags {
    path: String,
    tags: Vec<String>,
}

#[derive(Serialize)]
struct TagsAnswer {
    tags: Vec<String>,
}

/// The tags as saved, and the text before and after.
type Tagged = (Vec<String>, String, String, bool);

fn set_tags(
    base: &Path,
    rel: &str,
    tags: &[String],
    rules: &approval::Rules,
) -> Result<Tagged, String> {
    if is_hop(rel) {
        return Err(format!(
            "{rel}: Apache Hop files cannot have tags; open it in the editor and save it as a Hoppin file first"
        ));
    }
    let list = tags.iter().cloned().map(Value::String).collect();
    let tags = parse_tags(&Value::Array(list))?;
    let _changing = files::changing();
    let path = definition_path(base, rel)?;
    let src = read(&path, rel)?;
    let out = with_tags(&src, &tags).map_err(|e| format!("{rel}: {e}"))?;
    let waits = out != src && rules.covers(rel);
    if out != src && !waits {
        files::save_text(&path, &out)?;
    }
    Ok((tags, src, out, waits))
}

/// `POST /api/pipeline/files/tags`
pub(crate) async fn tags(Extension(who): Extension<Who>, Json(r): Json<SetTags>) -> Response {
    let path = r.path.clone();
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    match tokio::task::spawn_blocking(move || set_tags(&base_dir(), &r.path, &r.tags, &rules)).await
    {
        Ok(Ok((_, before, after, true))) => {
            let change = approval::Change {
                path,
                before: Some(before),
                after,
                how: "tags",
            };
            approval::proposed(&change, &who).await
        }
        Ok(Ok((tags, before, after, false))) => {
            let by = who.0.as_ref().map(|u| u.name.as_str());
            versions::saved(&path, Some(&before), &after, by, "tags").await;
            Json(TagsAnswer { tags }).into_response()
        }
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(crate) struct Move {
    path: String,
    /// The folder to move it to (made when missing); empty: the top.
    folder: String,
    /// Move it although something may break.
    #[serde(default)]
    confirm: bool,
}

/// Answer of `POST /api/pipeline/files/move`.
#[derive(Debug, PartialEq, Serialize)]
struct Moved {
    /// The new path; none: not moved, waiting for `confirm`.
    path: Option<String>,
    /// Files that name this one.
    used_by: Vec<String>,
    /// Paths in it that are read from its own folder.
    relative: Vec<String>,
}

/// The folder `text` names, as `a/b` (empty: the top).
pub(crate) fn folder_name(text: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for part in text.trim().trim_matches('/').split('/') {
        let part = part.trim();
        if part.is_empty() && parts.is_empty() && text.trim().trim_matches('/').is_empty() {
            return Ok(String::new());
        }
        let ends = part.ends_with('.');
        if part.is_empty()
            || part.starts_with('.')
            || ends
            || SKIP.contains(&part)
            || part
                .chars()
                .any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c))
        {
            return Err(format!(
                "{text}: not a folder name to use here (no `\\ : * ? \" < > |`, not starting or ending with `.`)"
            ));
        }
        parts.push(part);
    }
    if parts.len() > MAX_DEPTH {
        return Err(format!("{text}: use up to {MAX_DEPTH} folder levels"));
    }
    Ok(parts.join("/"))
}

/// Settings that hold a file or folder.
const PATH_KEYS: &[&str] = &[
    "file", "files", "folder", "path", "pipeline", "workflow", "to-file", "template", "other",
    "local", "dir",
];
/// Settings that hold one in some steps and a name in others.
const MAYBE_PATH_KEYS: &[&str] = &["source", "target", "from", "to"];

/// Whether `s` is a path read from the definition's own folder.
fn from_own_folder(s: &str) -> bool {
    if s.starts_with("${HOPPIN_DIR}") {
        return true;
    }
    let drive = s.as_bytes().get(1) == Some(&b':');
    !(s.is_empty() || s.starts_with(['/', '\\', '$', '~']) || drive || s.contains("://"))
}

fn relative_paths(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(root) = src.parse::<Table>() else {
        return out;
    };
    let mut add = |v: &str| {
        if from_own_folder(v) && !out.iter().any(|o| o == v) {
            out.push(v.to_string());
        }
    };
    for list in ["steps", "actions"] {
        let Some(Value::Array(steps)) = root.get(list) else {
            continue;
        };
        for (k, v) in steps.iter().filter_map(Value::as_table).flatten() {
            let maybe = MAYBE_PATH_KEYS.contains(&k.as_str());
            match v {
                _ if !maybe && !PATH_KEYS.contains(&k.as_str()) => {}
                Value::String(s) if maybe && !s.contains(['/', '\\']) => {}
                Value::String(s) => add(s),
                Value::Array(a) => a.iter().filter_map(Value::as_str).for_each(&mut add),
                _ => {}
            }
        }
    }
    out
}

/// Whether `text` names the file `name` (not just a longer name ending so).
fn names_file(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        before.is_none_or(|c| "/\\\"'>} \t\n,[(=".contains(c))
            && after.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '.' | '-' | '_')))
    })
}

/// Definitions and tests under `base` that name `path`, relative to it.
fn users_of(base: &Path, path: &Path) -> Vec<String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut all = Vec::new();
    files::candidates_all(base, &mut all);
    all.iter()
        .filter(|p| p.as_path() != path)
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| names_file(&t, &name)))
        .filter_map(|p| {
            Some(
                p.strip_prefix(base)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        })
        .collect()
}

fn move_file(base: &Path, r: &Move, rules: &approval::Rules) -> Result<Moved, String> {
    let rel = r.path.as_str();
    let _changing = files::changing();
    let path = definition_path(base, rel)?;
    let folder = folder_name(&r.folder)?;
    let name = path
        .file_name()
        .ok_or_else(|| format!("{rel}: no such file"))?
        .to_string_lossy()
        .into_owned();
    let new_rel = if folder.is_empty() {
        name.clone()
    } else {
        format!("{folder}/{name}")
    };
    if rules.covers(rel) || rules.covers(&new_rel) {
        return Err(format!(
            "{rel}: files in a folder that needs approval are not moved; \
             take the folder off the list first"
        ));
    }
    if new_rel == rel {
        return Err(format!("{rel}: already in this folder"));
    }
    let dir = base.join(&folder);
    let to = dir.join(&name);
    let (state, new_state) = (state_file(&path), state_file(&to));
    let taken = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    if taken(&to) {
        return Err(format!("{new_rel}: a file with this name is already there"));
    }
    // Also when this file has no state of its own: it would go on from where
    // the other definition stopped and miss rows.
    if taken(&new_state) {
        return Err(format!(
            "{new_rel}: the state file of another definition is already there ({}); \
             move or delete it first",
            new_state.display()
        ));
    }
    let used_by = users_of(base, &path);
    let relative = if is_hop(rel) {
        Vec::new()
    } else {
        relative_paths(&read(&path, rel)?)
    };
    if !r.confirm && !(used_by.is_empty() && relative.is_empty()) {
        return Ok(Moved {
            path: None,
            used_by,
            relative,
        });
    }
    // The deepest folder that is there must be inside before more are made.
    let mut there = dir.as_path();
    while !taken(there) {
        there = there.parent().unwrap_or(base);
    }
    if there != base {
        inside(base, there, &folder)?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{folder}: {e}"))?;
    // The checkpoint of incremental inputs belongs to the definition: left
    // behind, the next run would load everything again.
    let has_state = taken(&state);
    if has_state {
        std::fs::rename(&state, &new_state).map_err(|e| format!("{rel}: {e}"))?;
    }
    if let Err(e) = std::fs::rename(&path, &to) {
        if has_state {
            let _ = std::fs::rename(&new_state, &state);
        }
        return Err(format!("{rel}: {e}"));
    }
    Ok(Moved {
        path: Some(new_rel),
        used_by,
        relative,
    })
}

/// A definition to be written to a file that is not there yet.
#[derive(Deserialize)]
pub(crate) struct New {
    /// Under the folder `hoppin serve` was started in, with `/`.
    path: String,
    pipeline: Pipeline,
}

#[derive(Debug, Serialize)]
pub(crate) struct Created {
    path: String,
    /// What a later save names as the version it replaces.
    version: String,
}

/// Why a new file was not written.
#[derive(Debug)]
pub(crate) enum NotCreated {
    /// Not written: it waits for approval.
    Waits(approval::Change),
    Exists(String),
    Bad(String),
}

/// The file `text` names: its folders as [`folder_name`] takes them, then a
/// name ending in `.toml` (added when it does not).
pub(crate) fn new_file_name(text: &str) -> Result<String, String> {
    let text = text.trim();
    let (folder, name) = text.rsplit_once('/').unwrap_or(("", text));
    let name = name.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c))
    {
        return Err(format!(
            "{text}: not a file name to use here (no `\\ : * ? \" < > |`, not starting with `.`)"
        ));
    }
    let name = if name.to_ascii_lowercase().ends_with(".toml") {
        name.to_string()
    } else {
        format!("{name}.hoppin.toml")
    };
    let folder = folder_name(folder)?;
    Ok(if folder.is_empty() {
        name
    } else {
        format!("{folder}/{name}")
    })
}

/// Writes `new` to a file that does not exist; nothing is ever written over.
/// Where the new file `rel` (checked by [`new_file_name`]) goes under
/// `base`, with its folders made.
pub(crate) fn make_folders(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let what = |e: std::io::Error| format!("{rel}: {e}");
    let root = base.canonicalize().map_err(what)?;
    let path = root.join(rel);
    // A link in the folders may lead elsewhere: check where each really is.
    let mut dir = root.clone();
    for part in Path::new(rel)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        dir.push(part);
        if !dir.exists() {
            std::fs::create_dir(&dir).map_err(what)?;
        }
        if !dir.canonicalize().map_err(what)?.starts_with(&root) {
            return Err(format!(
                "{rel}: the folder leads outside the folder hoppin serve was started in"
            ));
        }
    }
    Ok(path)
}

fn create_file(base: &Path, new: &New, rules: &approval::Rules) -> Result<Created, NotCreated> {
    use std::io::Write as _;
    let rel = new_file_name(&new.path).map_err(NotCreated::Bad)?;
    let answer = pipeline::compose(&new.pipeline);
    if let Some(problem) = answer.problem {
        return Err(NotCreated::Bad(problem.message));
    }
    let what = |e: std::io::Error| NotCreated::Bad(format!("{rel}: {e}"));
    let _changing = files::changing();
    if rules.covers(&rel) {
        if std::fs::symlink_metadata(base.join(&rel)).is_ok() {
            return Err(NotCreated::Exists(rel));
        }
        return Err(NotCreated::Waits(approval::Change {
            path: rel,
            before: None,
            after: answer.toml,
            how: "created",
        }));
    }
    let path = make_folders(base, &rel).map_err(NotCreated::Bad)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => NotCreated::Exists(rel.clone()),
            _ => what(e),
        })?;
    file.write_all(answer.toml.as_bytes()).map_err(what)?;
    file.sync_all().map_err(what)?;
    Ok(Created {
        version: files::fingerprint(&answer.toml),
        path: rel,
    })
}

pub(crate) async fn create(Extension(who): Extension<Who>, Json(r): Json<New>) -> Response {
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    match tokio::task::spawn_blocking(move || create_file(&base_dir(), &r, &rules)).await {
        Ok(Ok(c)) => {
            let written = std::fs::read_to_string(base_dir().join(&c.path));
            if let Ok(text) = written {
                let by = who.0.as_ref().map(|u| u.name.as_str());
                versions::saved(&c.path, None, &text, by, "created").await;
            }
            Json(c).into_response()
        }
        Ok(Err(NotCreated::Bad(e))) => bad_request(e),
        Ok(Err(NotCreated::Waits(change))) => approval::proposed(&change, &who).await,
        Ok(Err(NotCreated::Exists(path))) => {
            let mut e = ApiError::new(format!("{path}: a file of this name is there already"));
            e.code = Some("exists");
            (StatusCode::CONFLICT, Json(e)).into_response()
        }
        Err(e) => server_error(e.to_string()),
    }
}

/// `POST /api/pipeline/files/move`
pub(crate) async fn move_to(Extension(who): Extension<Who>, Json(r): Json<Move>) -> Response {
    let from = r.path.clone();
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    match tokio::task::spawn_blocking(move || move_file(&base_dir(), &r, &rules)).await {
        Ok(Ok(m)) => {
            if let (Some(to), Some(store)) = (&m.path, history::store()) {
                let _ = store.move_versions(&from, to).await;
            }
            Json(m).into_response()
        }
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[cfg(test)]
#[path = "../tests/unit/library_tests.rs"]
mod tests;
