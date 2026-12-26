//! Explicit, bounded input snapshots for rerunning preview steps.
//! Snapshots are kept in memory only and replaced by the next snapshot.
use super::*;
use hoppin_engine::runner::{BoundedCapture, CachedRows};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicU64;

const MAX_INPUTS: usize = 4;
const MAX_ROWS_PER_INPUT: usize = 20_000;
const MAX_BYTES_PER_INPUT: usize = 2 * 1024 * 1024;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static BUILDING: Mutex<()> = Mutex::new(());
static CACHE: Mutex<Option<CacheEntry>> = Mutex::new(None);

#[derive(Debug, Deserialize)]
pub struct CacheRequest {
    pub pipeline: Pipeline,
    pub step: String,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

#[derive(Debug, Deserialize)]
pub struct ReplayRequest {
    pub pipeline: Pipeline,
    pub step: String,
    pub cache_id: u64,
    /// The downstream step to preview; absent means the cached step itself.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

#[derive(Debug, Serialize)]
pub struct CacheAnswer {
    pub cache_id: u64,
    pub inputs: Vec<CacheInput>,
}

#[derive(Debug, Serialize)]
pub struct CacheInput {
    pub from: String,
    pub when: String,
    pub rows: usize,
}

#[derive(Clone)]
struct SavedInput {
    hop: Hop,
    data: Arc<CachedRows>,
}

#[derive(Clone)]
struct CacheEntry {
    id: u64,
    step: String,
    fingerprint: [u8; 32],
    inputs: Vec<SavedInput>,
}

/// The upstream definition and all outgoing links that can affect routing.
/// The selected step's settings are intentionally excluded: users may edit
/// them between the snapshot and replay.
fn upstream(p: &Pipeline, target: &str) -> Result<(Pipeline, Vec<Hop>), String> {
    if p.is_workflow() {
        return Err("cached preview is available for pipelines only".into());
    }
    if !p.steps.iter().any(|s| s.name == target) {
        return Err(format!("there is no step `{target}`"));
    }
    let hops = links(p);
    let inputs: Vec<Hop> = hops.iter().filter(|h| h.to == target).cloned().collect();
    if inputs.is_empty() {
        return Err("the selected step has no preceding input to cache".into());
    }
    if inputs.len() > MAX_INPUTS {
        return Err(format!(
            "a cached preview supports at most {MAX_INPUTS} incoming routes"
        ));
    }
    let mut sources = BTreeSet::new();
    for h in &inputs {
        if !sources.insert(&h.from) {
            return Err(
                "multiple routes from the same step are not supported for cached preview".into(),
            );
        }
    }
    let mut ancestors = BTreeSet::new();
    let mut todo: Vec<String> = inputs.iter().map(|h| h.from.clone()).collect();
    while let Some(name) = todo.pop() {
        if name == target {
            return Err("a cycle cannot be cached".into());
        }
        if ancestors.insert(name.clone()) {
            if !p.steps.iter().any(|s| s.name == name) {
                return Err(format!("there is no step `{name}`"));
            }
            todo.extend(hops.iter().filter(|h| h.to == name).map(|h| h.from.clone()));
        }
    }
    let signature = Pipeline {
        kind: p.kind.clone(),
        name: p.name.clone(),
        parameters: p.parameters.clone(),
        steps: p
            .steps
            .iter()
            .filter(|s| ancestors.contains(&s.name))
            .cloned()
            .collect(),
        hops: hops
            .into_iter()
            .filter(|h| ancestors.contains(&h.from))
            .collect(),
        ..Pipeline::default()
    };
    Ok((signature, inputs))
}

/// Store only a digest of definitions, credentials and environment in the
/// session, never the credential values themselves.
fn fingerprint(
    p: &Pipeline,
    target: &str,
    secrets: &[(String, String)],
    base: &Path,
) -> Result<([u8; 32], Vec<Hop>), String> {
    let (signature, inputs) = upstream(p, target)?;
    let mut environment: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    environment.sort();
    let bytes = serde_json::to_vec(&(
        signature,
        target,
        secrets,
        base.to_string_lossy(),
        environment,
    ))
    .map_err(|e| e.to_string())?;
    Ok((Sha256::digest(bytes).into(), inputs))
}

fn safe_definition(p: &Pipeline, temporary: &Path) -> Result<PipelineDef, String> {
    if p.steps.iter().any(|s| writes_while_running(&s.ty)) {
        return Err("cached preview cannot run steps that change external data".into());
    }
    let def = definition_of(p).map_err(|e| e.message)?;
    if def.steps.iter().any(|s| s.kind.writes()) {
        return Err("cached preview cannot run steps that change external data".into());
    }
    // Only the CSV sinks created by `cut` may write, and only inside this
    // invocation's private temporary directory. Never run a user output.
    for step in def.steps.iter().filter(|s| s.kind.is_output()) {
        let safe = step.kind.type_name() == "csv-output"
            && sink_file(p, &step.name).is_some_and(|path| path.parent() == Some(temporary));
        if !safe {
            return Err("cached preview cannot write to a user output".into());
        }
    }
    Ok(def)
}

/// Capture each incoming route in a separate read-only upstream run.
pub fn cache_inputs(
    p: &Pipeline,
    step: &str,
    secrets: &[(String, String)],
    base: &Path,
) -> Result<CacheAnswer, String> {
    let _guard = BUILDING
        .try_lock()
        .map_err(|_| "another cache is being prepared")?;
    let p = declared(p, secrets);
    let (stamp, inputs) = fingerprint(&p, step, secrets, base)?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut saved = Vec::new();
    let mut infos = Vec::new();
    for hop in inputs {
        let cut = cut(&p, &hop.from, dir.path())?;
        let matching: Vec<_> = cut
            .taps
            .iter()
            .filter(|(_, to, when)| to.as_deref() == Some(step) && when == &hop.when)
            .collect();
        if matching.len() != 1 {
            return Err("cannot identify the requested incoming route".into());
        }
        let sink = &matching[0].0;
        let def = safe_definition(&cut.pipeline, dir.path())?;
        let capture = Arc::new(BoundedCapture::new(
            sink,
            MAX_ROWS_PER_INPUT,
            MAX_BYTES_PER_INPUT,
        ));
        runner::run_cached(&def, &options(base, secrets), &[], Some(capture.clone()))?;
        let rows = Arc::new(capture.snapshot()?);
        infos.push(CacheInput {
            from: hop.from.clone(),
            when: hop.when.clone(),
            rows: rows.rows().len(),
        });
        saved.push(SavedInput { hop, data: rows });
    }
    if fingerprint(&p, step, secrets, base)?.0 != stamp {
        return Err("the environment changed while preparing the cache; try again".into());
    }
    super::debug_session::cancel_any();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    *CACHE.lock().map_err(|_| "cache lock poisoned")? = Some(CacheEntry {
        id,
        step: step.into(),
        fingerprint: stamp,
        inputs: saved,
    });
    Ok(CacheAnswer {
        cache_id: id,
        inputs: infos,
    })
}

/// Explicitly forget the server's in-memory snapshot.
pub fn clear_cache() {
    super::debug_session::cancel_any();
    let Ok(_building) = BUILDING.lock() else {
        return;
    };
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
}

/// Collect every dependency of `target`, stopping at the cached step. A
/// second branch that enters later is not cached and must never be rerun.
fn replay_steps(p: &Pipeline, start: &str, target: &str) -> Result<BTreeSet<String>, String> {
    let hops = links(p);
    let mut reachable = BTreeSet::from([start.to_string()]);
    let mut todo = vec![start.to_string()];
    while let Some(name) = todo.pop() {
        for h in hops.iter().filter(|h| h.from == name) {
            if reachable.insert(h.to.clone()) {
                todo.push(h.to.clone());
            }
        }
    }
    if !reachable.contains(target) || !p.steps.iter().any(|s| s.name == target) {
        return Err("the preview target is not downstream of the cached step".into());
    }
    let mut needed = BTreeSet::new();
    let mut todo = vec![target.to_string()];
    while let Some(name) = todo.pop() {
        if !needed.insert(name.clone()) || name == start {
            continue;
        }
        let incoming: Vec<_> = hops.iter().filter(|h| h.to == name).collect();
        if incoming.is_empty() {
            return Err("a downstream step needs input outside the cache".into());
        }
        for h in incoming {
            if !reachable.contains(&h.from) {
                return Err("a downstream step needs input outside the cache".into());
            }
            todo.push(h.from.clone());
        }
    }
    if !needed.contains(start) {
        return Err("the preview target is not downstream of the cached step".into());
    }
    Ok(needed)
}

/// Rebuild a preview with typed placeholders for the direct upstream routes.
pub fn replay_cached(
    p: &Pipeline,
    step: &str,
    id: u64,
    secrets: &[(String, String)],
    base: &Path,
) -> Result<PreviewAnswer, String> {
    replay_to(p, step, step, id, secrets, base)
}

/// Preview a downstream step using the captured inputs of `step`.
pub fn replay_to(
    p: &Pipeline,
    step: &str,
    target: &str,
    id: u64,
    secrets: &[(String, String)],
    base: &Path,
) -> Result<PreviewAnswer, String> {
    replay_inner(p, step, target, id, secrets, base, None)
}

pub(super) fn replay_debug(
    p: &Pipeline,
    step: &str,
    id: u64,
    secrets: &[(String, String)],
    base: &Path,
    breakpoint: Arc<hoppin_engine::debug::Breakpoint>,
    cancel: Arc<AtomicBool>,
) -> Result<PreviewAnswer, String> {
    replay_inner(p, step, step, id, secrets, base, Some((breakpoint, cancel)))
}

fn replay_inner(
    p: &Pipeline,
    step: &str,
    target: &str,
    id: u64,
    secrets: &[(String, String)],
    base: &Path,
    debug: Option<(Arc<hoppin_engine::debug::Breakpoint>, Arc<AtomicBool>)>,
) -> Result<PreviewAnswer, String> {
    let started = Instant::now();
    let p = declared(p, secrets);
    let (stamp, _) = fingerprint(&p, step, secrets, base)?;
    let entry = CACHE
        .lock()
        .map_err(|_| "cache lock poisoned")?
        .clone()
        .ok_or("the cached rows are no longer available")?;
    if entry.id != id || entry.step != step {
        return Err("the cached rows are no longer available".into());
    }
    if entry.fingerprint != stamp {
        return Err(
            "the upstream pipeline, parameters or environment changed; prepare a new cache".into(),
        );
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let needed = replay_steps(&p, step, target)?;
    let original = cut(&p, target, dir.path())?;
    let mut out = Pipeline {
        name: p.name.clone(),
        parameters: p.parameters.clone(),
        ..Pipeline::default()
    };
    let mut cached = Vec::new();
    for input in &entry.inputs {
        out.steps.push(Step {
            name: input.hop.from.clone(),
            ty: "data-grid".into(),
            fields: vec![
                Field {
                    key: "columns".into(),
                    value: "[\"cached\"]".into(),
                },
                Field {
                    key: "rows".into(),
                    value: "[]".into(),
                },
            ],
        });
        out.hops.push(Hop {
            from: input.hop.from.clone(),
            to: step.into(),
            when: "rows".into(),
        });
        cached.push((input.hop.from.clone(), input.data.clone()));
    }
    out.steps.extend(
        original
            .pipeline
            .steps
            .iter()
            .filter(|s| {
                needed.contains(&s.name)
                    || (!original.keep.contains(&s.name)
                        && original
                            .pipeline
                            .hops
                            .iter()
                            .any(|h| needed.contains(&h.from) && h.to == s.name))
            })
            .cloned(),
    );
    out.hops.extend(
        original
            .pipeline
            .hops
            .iter()
            .filter(|h| needed.contains(&h.from))
            .cloned(),
    );
    let def = safe_definition(&out, dir.path())?;
    let mut opts = options(base, secrets);
    if let Some((_, cancel)) = &debug {
        opts.cancel = Some(cancel.clone());
    }
    let plan = runner::plan_cached(&def, &opts, &cached)?;
    let result = match debug {
        Some((breakpoint, _)) => runner::run_cached_debug(&def, &opts, &cached, None, breakpoint)?,
        None => runner::run_cached(&def, &opts, &cached, None)?,
    };
    let mut answer = PreviewAnswer {
        step: target.into(),
        base_dir: base.display().to_string(),
        ..PreviewAnswer::default()
    };
    answer.counts = result
        .steps
        .iter()
        .filter(|r| needed.contains(&r.name))
        .map(Count::from)
        .collect();
    for (name, to, when) in &original.taps {
        let columns = plan
            .steps
            .iter()
            .position(|s| &s.name == name)
            .map(|i| {
                plan.schemas[i]
                    .fields
                    .iter()
                    .map(|f| Column {
                        name: f.name.clone(),
                        ty: f.ty.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total = result
            .steps
            .iter()
            .find(|r| &r.name == name)
            .map_or(0, |r| r.rows_in);
        let rows = sink_file(&out, name)
            .map(|f| first_rows(&f))
            .unwrap_or_default();
        answer.routes.push(RouteRows {
            to: to.clone(),
            when: when.clone(),
            columns,
            rows,
            total,
        });
    }
    let current = CACHE.lock().map_err(|_| "cache lock poisoned")?;
    if current.as_ref().is_none_or(|saved| saved.id != id) {
        return Err("the cached rows are no longer available".into());
    }
    if fingerprint(&p, step, secrets, base)?.0 != stamp {
        return Err(
            "the upstream pipeline, parameters or environment changed; prepare a new cache".into(),
        );
    }
    answer.millis = started.elapsed().as_millis() as u64;
    Ok(answer)
}

#[cfg(test)]
#[path = "../../tests/unit/run_debug_cache_tests.rs"]
mod tests;
