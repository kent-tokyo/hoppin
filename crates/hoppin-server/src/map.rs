//! How the definitions of a folder depend on each other: the tables and
//! files each one reads and writes, what it runs, and the schedules that
//! start them. Found from the definitions alone; nothing is run and no
//! table or data file is opened.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hoppin_engine::design::{Act, Definition, Effect, Target, Usage};
use hoppin_engine::runner::RunOptions;
use serde::{Deserialize, Serialize};

use crate::files::{self, Found};
use crate::history::{self, mask_urls};
use crate::pipeline::{self, Pipeline};
use crate::schedule::{self, Schedule};
use crate::{base_dir, column_lineage, server_error};

/// Most definitions looked at.
const MAX_DEFINITIONS: usize = 5000;
/// Most pipelines one column is followed through.
const MAX_SEGMENTS: usize = 32;

#[derive(Debug, Clone, Serialize)]
pub struct Node {
    pub id: String,
    /// `pipeline`, `workflow`, `table`, `files`, `folder` or `schedule`.
    pub kind: &'static str,
    pub label: String,
    /// The database of a table, or the folder of files.
    pub detail: String,
    /// The definition file, relative to the folder.
    pub path: Option<String>,
    /// The steps that read or write (of a pipeline).
    pub steps: Vec<String>,
    /// It could not be read.
    pub problem: Option<String>,
}

/// Data or control going from `from` to `to`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    /// `read`, `append`, `change`, `delete`, `wipe`, `write`, `remove`,
    /// `call`, `starts` or `match` (files written that a pattern reads).
    pub kind: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Unknown {
    pub node: String,
    /// The name as written, only known while running.
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Map {
    pub folder: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub unknown: Vec<Unknown>,
    /// More definitions than are looked at.
    pub more: bool,
}

/// An absolute path without `.` and `..`, to compare two.
fn tidy(p: &Path) -> PathBuf {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The definition of `f`, as the engine reads it.
fn read(base: &Path, f: &Found) -> Result<Definition, String> {
    let src = if f.format == "hop" {
        let answer = files::open(base, &f.path)?;
        let p = answer
            .pipeline
            .ok_or_else(|| answer.problem.map_or_else(String::new, |p| p.message))?;
        pipeline::compose(&p).toml
    } else {
        std::fs::read_to_string(base.join(&f.path)).map_err(|e| e.to_string())?
    };
    Definition::parse(&src)
}

/// One definition and what was found in it.
struct Read {
    found: Found,
    usage: Usage,
}

/// The definitions of `base`, each with what it uses. With `own_folder`,
/// relative paths are read from the folder of each file (as `hoppin run`
/// does), else from `base` (as the web UI runs them).
fn read_all(base: &Path, own_folder: bool) -> (Vec<Read>, Vec<(Found, String)>, bool) {
    let listing = files::find_upto(base, "", MAX_DEFINITIONS);
    let mut all = Vec::new();
    let mut broken = Vec::new();
    for found in listing.files {
        let dir = match Path::new(&found.path).parent() {
            Some(d) if own_folder => base.join(d),
            _ => base.to_path_buf(),
        };
        let options = RunOptions {
            base_dir: dir,
            use_env: false,
            ..RunOptions::default()
        };
        match read(base, &found) {
            Ok(d) => all.push(Read {
                usage: d.usage(&options),
                found,
            }),
            Err(e) => broken.push((found, e)),
        }
    }
    (all, broken, listing.more)
}

/// Nodes of tables and files, by what they are.
#[derive(Default)]
struct Places {
    ids: HashMap<String, usize>,
    all: Vec<(String, Target)>,
}

impl Places {
    fn id(&mut self, root: &str, t: &Target, nodes: &mut Vec<Node>) -> String {
        let relative = |folder: &str| {
            folder
                .strip_prefix(root)
                .map(|r| r.trim_start_matches('/').to_string())
                .unwrap_or_else(|| folder.to_string())
        };
        let (kind, label, detail) = match t {
            Target::Table { url, table } => ("table", table.clone(), mask_urls(url)),
            Target::Files { folder, name } => ("files", name.clone(), mask_urls(&relative(folder))),
            Target::Tree(folder) => ("folder", mask_urls(&relative(folder)), String::new()),
        };
        // Two databases that differ only in a password are one.
        let key = format!("{kind}\u{1}{detail}\u{1}{label}");
        let n = *self.ids.entry(key).or_insert_with(|| {
            let id = format!("r:{}", self.all.len());
            self.all.push((id.clone(), t.clone()));
            nodes.push(Node {
                id,
                kind,
                label,
                detail,
                path: None,
                steps: Vec::new(),
                problem: None,
            });
            self.all.len() - 1
        });
        self.all[n].0.clone()
    }
}

fn kind_of(act: Act) -> &'static str {
    match act {
        Act::Read => "read",
        Act::Append => "append",
        Act::Change => "change",
        Act::Delete => "delete",
        Act::Wipe => "wipe",
        Act::Write => "write",
        Act::Remove => "remove",
    }
}

fn holds_variable(t: &Target) -> bool {
    let has = |s: &str| s.contains("${");
    match t {
        Target::Table { url: _, table } => has(table),
        Target::Files { folder, name } => has(folder) || has(name),
        Target::Tree(f) => has(f),
    }
}

/// What the whole folder looks like.
struct Built {
    map: Map,
    /// For each effect found: the node it belongs to, the node of the table
    /// or file, what it does and the step.
    uses: Vec<(String, String, Act, Option<String>)>,
}

fn def_id(path: &str) -> String {
    format!("d:{path}")
}

fn build_all(base: &Path, own_folder: bool, schedules: &[(Schedule, Pipeline)]) -> Built {
    let base = tidy(base);
    let root = slashes(&base);
    let (all, broken, more) = read_all(&base, own_folder);
    let mut nodes = Vec::new();
    let mut listed: HashMap<PathBuf, String> = HashMap::new();
    for r in &all {
        listed.insert(tidy(&base.join(&r.found.path)), def_id(&r.found.path));
    }
    for r in &all {
        nodes.push(Node {
            id: def_id(&r.found.path),
            kind: if r.found.kind == "workflow" {
                "workflow"
            } else {
                "pipeline"
            },
            label: r.found.name.clone(),
            detail: String::new(),
            path: Some(r.found.path.clone()),
            steps: Vec::new(),
            problem: r.found.problem.clone(),
        });
    }
    for (found, problem) in &broken {
        listed.insert(tidy(&base.join(&found.path)), def_id(&found.path));
        nodes.push(Node {
            id: def_id(&found.path),
            kind: if found.kind == "workflow" {
                "workflow"
            } else {
                "pipeline"
            },
            label: found.name.clone(),
            detail: String::new(),
            path: Some(found.path.clone()),
            steps: Vec::new(),
            problem: Some(mask_urls(problem)),
        });
    }

    let owner = |file: &Option<PathBuf>, top: &str| match file {
        Some(p) => listed
            .get(&tidy(p))
            .cloned()
            .unwrap_or_else(|| top.to_string()),
        None => top.to_string(),
    };
    // Children whose names a caller fills in are not listed with the names
    // left open as well.
    let called_with_values: HashSet<String> = all
        .iter()
        .flat_map(|r| {
            let top = def_id(&r.found.path);
            r.usage
                .effects
                .iter()
                .filter(|e| e.file.is_some() && !holds_variable(&e.target))
                .map(move |e| owner(&e.file, &top))
        })
        .collect();

    let mut places = Places::default();
    let mut edges = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    let mut uses = Vec::new();
    let mut steps: HashMap<String, BTreeSet<String>> = HashMap::new();
    for r in &all {
        let top = def_id(&r.found.path);
        for Effect {
            act,
            target,
            step,
            file,
            ..
        } in &r.usage.effects
        {
            let by = owner(file, &top);
            if file.is_none() && holds_variable(target) && called_with_values.contains(&top) {
                continue;
            }
            let place = places.id(&root, target, &mut nodes);
            let kind = kind_of(*act);
            let (from, to) = if *act == Act::Read {
                (place.clone(), by.clone())
            } else {
                (by.clone(), place.clone())
            };
            edges.insert(Edge { from, to, kind });
            if let Some(step) = step {
                steps.entry(by.clone()).or_default().insert(step.clone());
            }
            uses.push((by, place, *act, step.clone()));
        }
        for c in &r.usage.calls {
            let from = owner(&c.from, &top);
            match listed.get(&tidy(&c.to)) {
                Some(to) => {
                    edges.insert(Edge {
                        from,
                        to: to.clone(),
                        kind: "call",
                    });
                }
                None => {
                    let shown = slashes(&tidy(&c.to));
                    let shown = shown
                        .strip_prefix(&root)
                        .map_or(shown.clone(), |s| s.trim_start_matches('/').into());
                    unknown.insert(Unknown {
                        node: from,
                        name: mask_urls(&shown),
                    });
                }
            }
        }
        for (file, name) in &r.usage.unknown {
            unknown.insert(Unknown {
                node: owner(file, &top),
                name: mask_urls(name),
            });
        }
    }

    // What one writes to and another reads by a pattern or a folder.
    let written: HashSet<&str> = uses
        .iter()
        .filter(|(_, _, a, _)| !matches!(a, Act::Read | Act::Remove))
        .map(|u| u.1.as_str())
        .collect();
    let read_places: HashSet<&str> = uses
        .iter()
        .filter(|(_, _, a, _)| *a == Act::Read)
        .map(|u| u.1.as_str())
        .collect();
    for (a, ta) in places
        .all
        .iter()
        .filter(|(a, _)| written.contains(a.as_str()))
    {
        for (b, tb) in places
            .all
            .iter()
            .filter(|(b, _)| read_places.contains(b.as_str()))
        {
            if a != b && ta.meets(tb) {
                edges.insert(Edge {
                    from: a.clone(),
                    to: b.clone(),
                    kind: "match",
                });
            }
        }
    }

    for (s, p) in schedules {
        let id = format!("s:{}", s.id);
        let version = history::version(p);
        let kind = if p.is_workflow() {
            "workflow"
        } else {
            "pipeline"
        };
        let same: Vec<&Read> = all
            .iter()
            .filter(|r| r.found.name == p.name && r.found.kind == kind)
            .collect();
        let target = same
            .iter()
            .find(|r| {
                files::open(&base, &r.found.path)
                    .ok()
                    .and_then(|a| a.pipeline)
                    .is_some_and(|x| history::version(&x) == version)
            })
            .or_else(|| same.first().filter(|_| same.len() == 1));
        nodes.push(Node {
            id: id.clone(),
            kind: "schedule",
            label: s.name.clone(),
            // A schedule keeps a copy; without the file it came from, say so.
            detail: if s.enabled { "on" } else { "off" }.into(),
            path: None,
            steps: Vec::new(),
            problem: None,
        });
        match target {
            Some(r) => {
                edges.insert(Edge {
                    from: id,
                    to: def_id(&r.found.path),
                    kind: "starts",
                });
            }
            None => {
                unknown.insert(Unknown {
                    node: id,
                    name: p.name.clone(),
                });
            }
        }
    }

    for n in &mut nodes {
        if let Some(s) = steps.remove(&n.id) {
            n.steps = s.into_iter().collect();
        }
    }
    Built {
        map: Map {
            folder: base.display().to_string(),
            nodes,
            edges: edges.into_iter().collect(),
            unknown: unknown.into_iter().collect(),
            more,
        },
        uses,
    }
}

/// The map of the definitions under `base` (see the module).
pub fn build(base: &Path, own_folder: bool, schedules: &[(Schedule, Pipeline)]) -> Map {
    build_all(base, own_folder, schedules).map
}

/// A column followed back through the files that feed it.
#[derive(Debug, Deserialize)]
pub struct ColumnRequest {
    pub path: String,
    pub step: String,
    pub column: String,
}

/// Where a segment's input comes from.
#[derive(Debug, Serialize)]
pub struct Source {
    pub step: String,
    /// The table or files read.
    pub place: String,
    /// The pipelines that write it, and the step that does.
    pub writers: Vec<Writer>,
}

#[derive(Debug, Serialize)]
pub struct Writer {
    pub path: String,
    pub step: String,
}

#[derive(Debug, Serialize)]
pub struct Segment {
    pub path: String,
    pub step: String,
    pub column: String,
    pub nodes: Vec<column_lineage::Node>,
    pub sources: Vec<Source>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Trace {
    pub segments: Vec<Segment>,
    pub truncated: bool,
}

/// Follows `request`'s column through the pipelines that write what it is
/// read from. Across files a column is matched by its name.
pub fn trace(base: &Path, own_folder: bool, request: ColumnRequest) -> Trace {
    let built = build_all(base, own_folder, &[]);
    let paths: HashMap<&str, &str> = built
        .map
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.path.as_deref()?)))
        .collect();
    let labels: HashMap<&str, String> = built
        .map
        .nodes
        .iter()
        .map(|n| {
            let l = if n.detail.is_empty() {
                n.label.clone()
            } else {
                format!("{} ({})", n.label, n.detail)
            };
            (n.id.as_str(), l)
        })
        .collect();
    let mut matches: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in built.map.edges.iter().filter(|e| e.kind == "match") {
        matches.entry(&e.to).or_default().push(&e.from);
    }
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([(request.path, request.step, request.column)]);
    let mut segments = Vec::new();
    let mut truncated = false;
    while let Some(key) = queue.pop_front() {
        if !seen.insert(key.clone()) {
            continue;
        }
        if segments.len() >= MAX_SEGMENTS {
            truncated = true;
            break;
        }
        let (path, step, column) = key;
        let mut segment = Segment {
            path: path.clone(),
            step: step.clone(),
            column: column.clone(),
            nodes: Vec::new(),
            sources: Vec::new(),
            error: None,
        };
        let opened = files::open(base, &path);
        let p = match opened.map(|a| (a.pipeline, a.problem)) {
            Ok((Some(p), _)) => p,
            Ok((None, problem)) => {
                segment.error = Some(problem.map_or_else(String::new, |p| mask_urls(&p.message)));
                segments.push(segment);
                continue;
            }
            Err(e) => {
                segment.error = Some(mask_urls(&e));
                segments.push(segment);
                continue;
            }
        };
        let answer = column_lineage::analyze(column_lineage::Request {
            pipeline: p,
            step,
            column,
        });
        truncated |= answer.truncated;
        segment.error = answer.error;
        let id = def_id(&path);
        for n in answer.nodes.iter().filter(|n| n.status == "unverified") {
            for (_, place, _, _) in built.uses.iter().filter(|(by, _, act, s)| {
                *by == id && *act == Act::Read && s.as_deref() == Some(n.step.as_str())
            }) {
                let mut from: Vec<&str> = vec![place];
                from.extend(matches.get(place.as_str()).into_iter().flatten().copied());
                let mut writers = Vec::new();
                for (by, p2, act, s) in &built.uses {
                    let writes = matches!(act, Act::Append | Act::Change | Act::Write | Act::Wipe);
                    let (Some(s), Some(&path)) = (s, paths.get(by.as_str())) else {
                        continue;
                    };
                    if writes && from.contains(&p2.as_str()) && *by != id {
                        writers.push(Writer {
                            path: path.to_string(),
                            step: s.clone(),
                        });
                        queue.push_back((path.to_string(), s.clone(), n.column.clone()));
                    }
                }
                segment.sources.push(Source {
                    step: n.step.clone(),
                    place: labels.get(place.as_str()).cloned().unwrap_or_default(),
                    writers,
                });
            }
        }
        segment.nodes = answer.nodes;
        segments.push(segment);
    }
    Trace {
        segments,
        truncated,
    }
}

/// `GET /api/map`
pub(crate) async fn map() -> Response {
    let schedules = schedule::saved().await;
    match tokio::task::spawn_blocking(move || build(&base_dir(), false, &schedules)).await {
        Ok(m) => Json(m).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

/// `POST /api/map/column`
pub(crate) async fn column(Json(r): Json<ColumnRequest>) -> Response {
    match tokio::task::spawn_blocking(move || trace(&base_dir(), false, r)).await {
        Ok(t) => (StatusCode::OK, Json(t)).into_response(),
        Err(e) => server_error(e.to_string()),
    }
}

#[cfg(test)]
#[path = "../tests/unit/map_tests.rs"]
mod tests;
