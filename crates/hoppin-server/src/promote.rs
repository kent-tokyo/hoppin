//! Moving definitions between environments (development, test, production):
//! one server writes a bundle of chosen files and the files they run, and
//! another shows what it would change before it writes anything.
//!
//! A bundle carries no passwords: they are hidden in it, and taken from the
//! file already there. Parameter values that already exist where the bundle
//! is applied (such as which database to use) are kept unless asked
//! otherwise. What is replaced stays as a version.

use std::collections::btree_map::{BTreeMap, Entry};
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hoppin_engine::design::Definition;
use hoppin_engine::runner::RunOptions;
use serde::{Deserialize, Serialize};

use crate::ai::mask::secrets;
use crate::approval;
use crate::auth::Who;
use crate::pipeline::{self, Pipeline};
use crate::{ApiError, bad_request, base_dir, edits, files, library, server_error, versions};

const FORMAT: &str = "hoppin-bundle";
/// Most files in one bundle.
const MAX_FILES: usize = 200;
/// The longest definition moved.
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Bundle {
    pub format: String,
    pub version: u32,
    pub files: Vec<File>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct File {
    /// Relative to the folder `hoppin serve` runs in, with `/`.
    pub path: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Exported {
    pub bundle: Bundle,
    /// Files that are run but could not be put in, and why.
    pub left_out: Vec<String>,
}

fn parsed(rel: &str, text: &str) -> Result<Pipeline, String> {
    let answer = pipeline::parse_text(text);
    answer.pipeline.ok_or_else(|| {
        let why = answer.problem.map_or_else(String::new, |p| p.message);
        format!("{rel}: {why}")
    })
}

/// The definition at `rel`, with its passwords hidden.
fn exported(base: &Path, rel: &str) -> Result<String, String> {
    let path = library::definition_path(base, rel)?;
    if files::is_hop(rel) {
        return Err(format!("{rel}: only Hoppin definitions can be moved"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))?;
    if text.len() > MAX_BYTES {
        return Err(format!("{rel}: too large to move"));
    }
    let p = parsed(rel, &text)?;
    Ok(edits::hide_text(&text, &secrets(&p)))
}

/// The files `rel` runs, directly or through others, as the web UI runs
/// them: paths are read from `base`.
fn called(base: &Path, rel: &str, text: &str) -> Result<Vec<PathBuf>, String> {
    let d =
        Definition::parse(text).map_err(|e| format!("{rel}: what it runs cannot be told ({e})"))?;
    let options = RunOptions {
        base_dir: base.to_path_buf(),
        use_env: false,
        ..RunOptions::default()
    };
    Ok(d.usage(&options).calls.into_iter().map(|c| c.to).collect())
}

/// A bundle of `paths` and everything they run.
pub fn export(base: &Path, paths: &[String]) -> Result<Exported, String> {
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut left_out = Vec::new();
    for rel in paths {
        let text = exported(base, rel)?;
        let runs = called(base, rel, &text).unwrap_or_else(|e| {
            left_out.push(e);
            Vec::new()
        });
        for to in runs {
            let inside = to
                .canonicalize()
                .ok()
                .and_then(|p| p.strip_prefix(&root).map(Path::to_path_buf).ok());
            let Some(child) = inside else {
                left_out.push(format!("{}: missing, or outside the folder", to.display()));
                continue;
            };
            let child = child.to_string_lossy().replace('\\', "/");
            if let Entry::Vacant(slot) = files.entry(child) {
                match exported(base, slot.key()) {
                    Ok(t) => {
                        slot.insert(t);
                    }
                    Err(e) => left_out.push(e),
                }
            }
        }
        files.insert(rel.clone(), text);
    }
    if files.len() > MAX_FILES {
        return Err(format!("a bundle holds up to {MAX_FILES} files"));
    }
    // A function file is no definition, so it is not carried along.
    for (path, text) in &files {
        let root: toml::Table = text.parse().unwrap_or_default();
        let listed = root.get("function-files").and_then(toml::Value::as_array);
        for f in listed.into_iter().flatten().filter_map(toml::Value::as_str) {
            left_out.push(format!(
                "{path}: its function file {f} is not in the bundle; copy it yourself"
            ));
        }
    }
    left_out.sort();
    left_out.dedup();
    Ok(Exported {
        bundle: Bundle {
            format: FORMAT.into(),
            version: 1,
            files: files
                .into_iter()
                .map(|(path, text)| File { path, text })
                .collect(),
        },
        left_out,
    })
}

/// Puts the parameter values of `here` into `text`, for the parameters both
/// have. Comments and layout stay.
fn keep_values(rel: &str, text: &str, here: &Pipeline) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{rel}: {e}"))?;
    let Some(table) = doc
        .get_mut("parameters")
        .and_then(|i| i.as_table_like_mut())
    else {
        return Ok(text.to_string());
    };
    for (name, value) in &here.parameters {
        if let Some(item) = table.get_mut(name)
            && item.as_str().is_some_and(|v| v != value)
        {
            let decor = item.as_value().map(|v| v.decor().clone());
            *item = toml_edit::value(value.as_str());
            if let (Some(decor), Some(v)) = (decor, item.as_value_mut()) {
                *v.decor_mut() = decor;
            }
        }
    }
    Ok(doc.to_string())
}

/// The names `p` needs that have no value here: not a parameter with a
/// value, not an environment variable, not a kept password.
fn missing(p: &Pipeline) -> Vec<String> {
    let texts = p.parameters.iter().map(|(_, v)| v.as_str()).chain(
        p.steps
            .iter()
            .flat_map(|s| s.fields.iter().map(|f| f.value.as_str()))
            .chain(p.functions.iter().map(|f| f.1.as_str()))
            .chain(p.function_files.iter().map(String::as_str)),
    );
    let mut names: Vec<String> = p
        .parameters
        .iter()
        .filter(|(_, v)| v.is_empty())
        .map(|(k, _)| k.clone())
        .collect();
    for text in texts {
        let mut rest = text;
        while let Some(at) = rest.find("${") {
            rest = &rest[at + 2..];
            let Some(end) = rest.find('}') else { break };
            let inside = &rest[..end];
            rest = &rest[end + 1..];
            // `${NAME:-default}` has a value; HOPPIN_ names are built in.
            if inside.contains(":-") || inside.starts_with("HOPPIN_") {
                continue;
            }
            if !names.iter().any(|n| n == inside)
                && !p
                    .parameters
                    .iter()
                    .any(|(k, v)| k == inside && !v.is_empty())
            {
                names.push(inside.to_string());
            }
        }
    }
    let have = crate::secret::fill_names(names.clone(), &[]);
    names.retain(|n| std::env::var_os(n).is_none() && !have.iter().any(|(k, _)| k == n));
    names
}

/// What applying one file would do.
#[derive(Debug, Serialize)]
pub struct Planned {
    pub path: String,
    /// `new`, `changed` or `same`.
    pub status: &'static str,
    /// The file as it would be, and as it is (passwords hidden).
    pub text: String,
    pub current: String,
    pub missing: Vec<String>,
    pub findings: Vec<hoppin_engine::design::Finding>,
    /// Why it cannot be applied.
    pub problem: Option<String>,
    /// The version of the file as it is (empty: none), to apply over it.
    pub base: String,
}

/// A file ready to write.
struct Ready {
    path: String,
    before: Option<String>,
    after: String,
}

fn check_path(rel: &str) -> Result<(), String> {
    if library::new_file_name(rel).as_deref() != Ok(rel) {
        return Err(format!(
            "{rel}: not a definition file name that can be written here"
        ));
    }
    Ok(())
}

/// What `file` would be here, and the file there now.
fn resolve(base: &Path, file: &File, keep: bool) -> Result<(Option<String>, String), String> {
    let rel = &file.path;
    check_path(rel)?;
    if file.text.len() > MAX_BYTES {
        return Err(format!("{rel}: too large"));
    }
    let mut new = parsed(rel, &file.text)?;
    let mut after = file.text.clone();
    let now = match std::fs::symlink_metadata(base.join(rel)) {
        Ok(_) => {
            let path = library::definition_path(base, rel)?;
            Some(std::fs::read_to_string(path).map_err(|e| format!("{rel}: {e}"))?)
        }
        Err(_) => None,
    };
    if let Some(now) = &now
        && let Ok(here) = parsed(rel, now)
    {
        if keep {
            after = keep_values(rel, &after, &here)?;
            new = parsed(rel, &after)?;
        }
        if after.contains(edits::HIDDEN) {
            let answer = pipeline::compose(&edits::restored(&here, &new)?);
            if let Some(p) = answer.problem {
                return Err(format!("{rel}: {}", p.message));
            }
            after = answer.toml;
        }
    }
    if after.contains(edits::HIDDEN) {
        return Err(format!(
            "{rel}: it holds a hidden password and there is no file here to take it from; \
             write it as a parameter such as ${{NAME_PASSWORD}} where the bundle is made"
        ));
    }
    Ok((now, after))
}

/// What applying `bundle` would do.
fn plan(base: &Path, bundle: &Bundle, keep: bool) -> Result<Vec<Planned>, String> {
    if bundle.format != FORMAT || bundle.version != 1 {
        return Err("this is not a bundle that this version of Hoppin reads".into());
    }
    if bundle.files.len() > MAX_FILES {
        return Err(format!("a bundle holds up to {MAX_FILES} files"));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(bundle
        .files
        .iter()
        .map(|file| {
            let mut planned = Planned {
                path: file.path.clone(),
                status: "new",
                text: file.text.clone(),
                current: String::new(),
                missing: Vec::new(),
                findings: Vec::new(),
                problem: None,
                base: String::new(),
            };
            if !seen.insert(file.path.to_ascii_lowercase()) {
                planned.problem = Some(format!("{}: in the bundle twice", file.path));
                return planned;
            }
            match resolve(base, file, keep) {
                Ok((now, after)) => {
                    if let Some(now) = &now {
                        planned.base = files::fingerprint(now);
                        planned.status = if *now == after { "same" } else { "changed" };
                        planned.current = hidden(now);
                    }
                    planned.text = hidden(&after);
                    if let Ok(p) = parsed(&file.path, &after) {
                        planned.missing = missing(&p);
                        planned.findings = crate::design::check(&p, base);
                    }
                }
                Err(e) => planned.problem = Some(e),
            }
            planned
        })
        .collect())
}

/// `text` with its passwords hidden; nothing when it cannot be read.
fn hidden(text: &str) -> String {
    pipeline::parse_text(text)
        .pipeline
        .map(|p| edits::hide_text(text, &secrets(&p)))
        .unwrap_or_default()
}

/// Why an apply did not happen.
#[derive(Debug)]
enum Refused {
    Bad(String),
    Changed(String),
}

fn put(base: &Path, r: &Ready) -> Result<(), String> {
    let path = library::make_folders(base, &r.path)?;
    match &r.before {
        Some(_) => files::save_text(&path, &r.after),
        None => files::create_text(&path, &r.after),
    }
}

/// Undoes [`put`].
fn take_back(base: &Path, r: &Ready) -> Result<(), String> {
    let path = base.join(&r.path);
    match &r.before {
        Some(before) => files::save_text(&path, before),
        None => std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", r.path)),
    }
}

/// What [`write`] did: the files written, those that wait for approval, and
/// when some wait, the unchanged ones (path and version) they go with.
type Written = (Vec<Ready>, Vec<Ready>, Vec<(String, String)>);

/// Writes the files of `bundle` over the versions in `seen` (path to
/// version). Nothing is written unless every file can be.
fn write(
    base: &Path,
    bundle: &Bundle,
    keep: bool,
    seen: &BTreeMap<String, String>,
    rules: &approval::Rules,
) -> Result<Written, Refused> {
    let _changing = files::changing();
    let mut ready = Vec::new();
    for p in plan(base, bundle, keep).map_err(Refused::Bad)? {
        if let Some(problem) = p.problem {
            return Err(Refused::Bad(problem));
        }
        if seen.get(&p.path).map(String::as_str) != Some(p.base.as_str()) {
            return Err(Refused::Changed(p.path));
        }
    }
    let mut same = Vec::new();
    for file in &bundle.files {
        let (before, after) = resolve(base, file, keep).map_err(Refused::Bad)?;
        if before.as_deref() != Some(after.as_str()) {
            ready.push(Ready {
                path: file.path.clone(),
                before,
                after,
            });
        } else {
            same.push((file.path.clone(), files::fingerprint(&after)));
        }
    }
    // When one of them waits for approval, the whole bundle waits: applying
    // a part of it could leave files that do not fit together.
    if ready.iter().any(|r| rules.covers(&r.path)) {
        return Ok((Vec::new(), ready, same));
    }
    // All of them or none (formal/tla/Promote.tla).
    for (n, r) in ready.iter().enumerate() {
        if let Err(e) = put(base, r) {
            let kept: Vec<String> = ready[..n]
                .iter()
                .filter_map(|done| take_back(base, done).err())
                .collect();
            let mut e = format!("{}: {e}; no file was changed", r.path);
            if !kept.is_empty() {
                e = format!(
                    "{}: these could not be put back: {}",
                    r.path,
                    kept.join(", ")
                );
            }
            return Err(Refused::Bad(e));
        }
    }
    Ok((ready, Vec::new(), Vec::new()))
}

#[derive(Deserialize)]
pub(crate) struct Export {
    paths: Vec<String>,
}

/// `POST /api/promote/export`
pub(crate) async fn export_files(Json(r): Json<Export>) -> Response {
    match tokio::task::spawn_blocking(move || export(&base_dir(), &r.paths)).await {
        Ok(Ok(e)) => Json(e).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub(crate) struct Check {
    bundle: Bundle,
    #[serde(default = "yes")]
    keep_parameters: bool,
}

/// `POST /api/promote/check`
pub(crate) async fn check(Json(r): Json<Check>) -> Response {
    match tokio::task::spawn_blocking(move || plan(&base_dir(), &r.bundle, r.keep_parameters)).await
    {
        Ok(Ok(files)) => Json(serde_json::json!({ "files": files })).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}

#[derive(Deserialize)]
pub(crate) struct Apply {
    bundle: Bundle,
    #[serde(default = "yes")]
    keep_parameters: bool,
    /// Path to the version of the file that was looked at.
    base: BTreeMap<String, String>,
}

/// `POST /api/promote/apply`
pub(crate) async fn apply(Extension(who): Extension<Who>, Json(r): Json<Apply>) -> Response {
    let rules = match approval::rules(&who).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    let done = tokio::task::spawn_blocking(move || {
        write(&base_dir(), &r.bundle, r.keep_parameters, &r.base, &rules)
    })
    .await;
    match done {
        Ok(Ok((written, waiting, same))) => {
            let changes: Vec<approval::Change> = waiting
                .into_iter()
                .map(|r| approval::Change {
                    path: r.path,
                    before: r.before,
                    after: r.after,
                    how: "promoted",
                })
                .collect();
            if !changes.is_empty()
                && let Err(e) = approval::propose_batch(&changes, &same, &who).await
            {
                return bad_request(e);
            }
            let proposed: Vec<String> = changes.into_iter().map(|c| c.path).collect();
            let by = who.0.as_ref().map(|u| u.name.as_str());
            let mut paths = Vec::new();
            for r in written {
                versions::saved(&r.path, r.before.as_deref(), &r.after, by, "promoted").await;
                paths.push(r.path);
            }
            Json(serde_json::json!({ "written": paths, "proposed": proposed })).into_response()
        }
        Ok(Err(Refused::Bad(e))) => bad_request(e),
        Ok(Err(Refused::Changed(path))) => (
            StatusCode::CONFLICT,
            Json(ApiError::new(format!(
                "{path} was changed since it was looked at; check the bundle again"
            ))),
        )
            .into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[cfg(test)]
#[path = "../tests/unit/promote_tests.rs"]
mod tests;
