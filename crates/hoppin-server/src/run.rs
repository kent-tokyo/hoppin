//! Running pipelines from the editor: a preview of the rows one step sends
//! on, and a full run.
//!
//! A preview runs only the steps the chosen step needs (the steps before
//! it), never writes anywhere but a temporary folder, and returns the first
//! rows on each of the step's ways out. Every step after it is swapped for
//! a CSV output in that folder, so the rows the earlier steps send
//! elsewhere still go somewhere and every route keeps its meaning.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use hoppin_csv::{CsvOptions, CsvReader, HeaderMode, Row};
use hoppin_encoding::TextEncoding;
use hoppin_engine::definition::{self, PipelineDef};
use hoppin_engine::runner::{self, Progress, RunOptions, StepReport};
use hoppin_engine::workflow;
use serde::{Deserialize, Serialize};

use crate::history;
use crate::pipeline::{Field, Hop, Pipeline, Problem, Step, compose};

mod debug_cache;
mod debug_session;
pub use debug_cache::{
    CacheAnswer, CacheRequest, ReplayRequest, cache_inputs, clear_cache, replay_cached, replay_to,
};
pub use debug_session::{
    DebugRequest, DebugStarted, DebugStatus, cancel_debug, debug_status, resume_debug, start_debug,
};

/// Rows returned for each way out of the previewed step.
pub const PREVIEW_ROWS: usize = 100;

/// Body of `POST /api/pipeline/preview`.
#[derive(Debug, Deserialize)]
pub struct PreviewRequest {
    pub pipeline: Pipeline,
    pub step: String,
    /// Values typed in the editor and never saved (passwords), given like
    /// `--param`.
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

/// Body of `POST /api/pipeline/run`.
#[derive(Debug, Deserialize)]
pub struct RunRequest {
    pub pipeline: Pipeline,
    #[serde(default)]
    pub profile_steps: bool,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

/// Answer of `POST /api/pipeline/preview`.
#[derive(Debug, Default, Serialize)]
pub struct PreviewAnswer {
    pub step: String,
    /// What stopped the preview.
    pub problem: Option<Problem>,
    /// `writes`: this step or one before it changes data outside the
    /// pipeline as it runs (a database, a topic, a web service, child runs;
    /// see `StepKind::writes`), so it is not run; `problem` names the step.
    pub blocked: Option<String>,
    /// One entry for each way out of the step (an output step: the rows it
    /// would write).
    pub routes: Vec<RouteRows>,
    /// Counts for the steps that ran.
    pub counts: Vec<Count>,
    /// Folder that relative paths are read from.
    pub base_dir: String,
    pub millis: u64,
}

#[derive(Debug, Serialize)]
pub struct RouteRows {
    /// The next step, or `None` where the step has no next step.
    pub to: Option<String>,
    /// `rows`, `true`, `false` or `error`.
    pub when: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<String>>,
    /// Rows sent on this way out in all.
    pub total: u64,
}

#[derive(Debug, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
}

/// Rows through one step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Count {
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing_ns: Option<u64>,
    pub rows_in: u64,
    pub rows_out: u64,
    pub skipped: u64,
    pub rejected: u64,
    pub to_false: u64,
    pub to_error: u64,
}

impl From<&StepReport> for Count {
    fn from(r: &StepReport) -> Count {
        Count {
            step: r.name.clone(),
            processing_ns: r.processing_ns,
            rows_in: r.rows_in,
            rows_out: r.rows_out,
            skipped: r.skipped,
            rejected: r.rejected,
            to_false: r.to_false,
            to_error: r.to_error,
        }
    }
}

/// How a run ended (`answer` of `GET /api/pipeline/run/{id}`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunAnswer {
    pub problem: Option<Problem>,
    pub counts: Vec<Count>,
    /// Output steps and where they wrote.
    pub outputs: Vec<(String, String)>,
    pub read: u64,
    pub written: u64,
    pub rejected: u64,
    pub base_dir: String,
    pub millis: u64,
    /// Workflows: each action that ran, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionResult>,
    /// The rejected rows can be downloaded
    /// (`GET /api/pipeline/runs/{id}/rejected`).
    #[serde(default)]
    pub rejected_rows: bool,
    /// The run was cancelled.
    #[serde(default)]
    pub cancelled: bool,
    /// How the run ended for what it writes (runs before 0.6.2 have none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<RunState>,
    /// Pipelines: what became of each output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_states: Vec<OutputStatus>,
    /// The outputs were written but the incremental checkpoint was not
    /// saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checkpoint_unsaved: bool,
}

/// How a run ended, as far as its outputs go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    /// Everything was written.
    Ok,
    /// It failed and nothing was written.
    RolledBack,
    /// It failed after some outputs (a workflow: some actions) were
    /// written; running it again (an upsert output) or resuming the
    /// workflow brings the rest.
    Partial,
    /// It was stopped; nothing was written (a workflow: the actions
    /// before the stop stay done).
    Cancelled,
}

/// One output of a pipeline run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputStatus {
    pub name: String,
    /// `written`, `rolled-back` or `not-uploaded`.
    pub state: String,
}

/// Fills in `state` and `output_states` once the run has ended.
fn settle(a: &mut RunAnswer, p: &Pipeline, progress: &Progress) {
    use runner::OutputState;
    let mut outs: Vec<OutputStatus> = progress
        .outputs()
        .into_iter()
        .map(|(name, st)| OutputStatus {
            name,
            state: match st {
                OutputState::Written => "written",
                OutputState::RolledBack => "rolled-back",
                OutputState::NotUploaded => "not-uploaded",
            }
            .into(),
        })
        .collect();
    if !p.is_workflow() {
        // Outputs that never got to write.
        for s in &p.steps {
            let writes = s.ty.ends_with("-output") || s.ty == "db-sync" || s.ty == "dimension";
            let listed = outs
                .iter()
                .any(|o| o.name == s.name || o.name.starts_with(&format!("{} (", s.name)));
            if writes && !listed {
                outs.push(OutputStatus {
                    name: s.name.clone(),
                    state: if a.problem.is_some() {
                        "rolled-back"
                    } else {
                        "written"
                    }
                    .into(),
                });
            }
        }
        // Plan order is not known here: keep the steps' order.
        let pos = |n: &str| {
            p.steps
                .iter()
                .position(|s| n == s.name || n.starts_with(&format!("{} (", s.name)))
                .unwrap_or(usize::MAX)
        };
        outs.sort_by_key(|o| pos(&o.name));
    }
    a.checkpoint_unsaved = progress.checkpoint_unsaved();
    let anything_written = if p.is_workflow() {
        a.actions.iter().any(|x| x.ok && x.depth == 0)
    } else {
        outs.iter().any(|o| o.state != "rolled-back")
    };
    a.state = Some(if a.problem.is_none() {
        RunState::Ok
    } else if a.cancelled {
        RunState::Cancelled
    } else if anything_written {
        RunState::Partial
    } else {
        RunState::RolledBack
    });
    a.output_states = outs;
}

/// One action of a workflow run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResult {
    pub name: String,
    pub ok: bool,
    /// A summary (rows, files) or the error.
    pub message: String,
    pub millis: u64,
    /// Inside child workflows: how deep.
    pub depth: usize,
}

fn options(base_dir: &Path, secrets: &[(String, String)]) -> RunOptions {
    RunOptions {
        base_dir: base_dir.to_path_buf(),
        params: secrets.to_vec(),
        use_env: true,
        ..RunOptions::default()
    }
}

/// A run started from the editor, watched by polling.
struct Job {
    id: u64,
    /// What ran (without secrets), to open or run again.
    pipeline: Pipeline,
    /// Milliseconds since 1970 when it started.
    started_at: u64,
    /// The run this one repeats.
    again_of: Option<u64>,
    /// What started it besides the editor (`schedule <name>`).
    trigger: Option<String>,
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
    started: Instant,
    answer: Mutex<Option<RunAnswer>>,
}

/// One entry of `GET /api/pipeline/runs`.
#[derive(Debug, Serialize)]
pub struct RunEntry {
    pub id: u64,
    pub name: String,
    /// `pipeline` or `workflow`.
    pub kind: String,
    pub started_at: u64,
    pub again_of: Option<u64>,
    pub done: bool,
    pub ok: bool,
    pub millis: u64,
    pub read: u64,
    pub written: u64,
    pub rejected: u64,
    /// Why it stopped.
    pub problem: Option<Problem>,
    pub steps: usize,
    /// Fingerprint of the definition that ran: runs of the same
    /// definition share it.
    pub version: String,
    /// What started it besides the editor: `schedule <name>`.
    pub trigger: Option<String>,
    /// How it ended for what it writes (none: going, or before 0.6.2).
    pub state: Option<RunState>,
    pub output_states: Vec<OutputStatus>,
    /// A partly written run: the later run of it (run again or resumed)
    /// that finished.
    pub recovered_by: Option<u64>,
}

/// Answer of `GET /api/pipeline/runs`.
#[derive(Debug, Serialize)]
pub struct RunList {
    pub runs: Vec<RunEntry>,
    /// Where past runs are kept; none: only in memory until `hoppin serve`
    /// stops.
    pub store: Option<history::StoreInfo>,
}

/// Runs listed by `GET /api/pipeline/runs`.
const LIST_RUNS: usize = 200;

impl Job {
    fn entry(&self) -> RunEntry {
        let a = self.answer.lock().expect("not poisoned").clone();
        RunEntry {
            id: self.id,
            name: self.pipeline.name.clone(),
            kind: kind_of(&self.pipeline).into(),
            started_at: self.started_at,
            again_of: self.again_of,
            done: a.is_some(),
            ok: a.as_ref().is_some_and(|a| a.problem.is_none()),
            millis: a
                .as_ref()
                .map_or(self.started.elapsed().as_millis() as u64, |a| a.millis),
            read: a.as_ref().map_or(0, |a| a.read),
            written: a.as_ref().map_or(0, |a| a.written),
            rejected: a.as_ref().map_or(0, |a| a.rejected),
            state: a.as_ref().and_then(|a| a.state),
            output_states: a
                .as_ref()
                .map(|a| a.output_states.clone())
                .unwrap_or_default(),
            recovered_by: None,
            problem: a.and_then(|a| a.problem),
            steps: self.pipeline.steps.len(),
            version: history::version(&self.pipeline),
            trigger: self.trigger.clone(),
        }
    }
}

fn kind_of(p: &Pipeline) -> &'static str {
    if p.is_workflow() {
        "workflow"
    } else {
        "pipeline"
    }
}

fn entry_of(r: history::Record) -> RunEntry {
    let a = r.answer;
    RunEntry {
        id: r.id,
        name: r.name,
        kind: r.kind,
        started_at: r.started_at,
        again_of: r.again_of,
        done: a.is_some(),
        ok: a.as_ref().is_some_and(|a| a.problem.is_none()),
        millis: a.as_ref().map_or(0, |a| a.millis),
        read: a.as_ref().map_or(0, |a| a.read),
        written: a.as_ref().map_or(0, |a| a.written),
        rejected: a.as_ref().map_or(0, |a| a.rejected),
        state: a.as_ref().and_then(|a| a.state),
        output_states: a
            .as_ref()
            .map(|a| a.output_states.clone())
            .unwrap_or_default(),
        recovered_by: None,
        problem: a.and_then(|a| a.problem),
        steps: r.steps,
        version: r.version,
        trigger: r.trigger,
    }
}

fn job(id: u64) -> Option<Arc<Job>> {
    jobs()
        .lock()
        .expect("not poisoned")
        .iter()
        .find(|j| j.id == id)
        .cloned()
}

/// Past runs, newest first: those in the history file (if `hoppin serve`
/// keeps one) and those since it started.
pub async fn history() -> RunList {
    history_upto(LIST_RUNS).await
}

/// Like [`history`], with at most `limit` runs from the history file.
pub async fn history_upto(limit: usize) -> RunList {
    let live: Vec<Arc<Job>> = jobs().lock().expect("not poisoned").clone();
    let Some(store) = history::store() else {
        return RunList {
            runs: recovered(live.iter().rev().map(|j| j.entry()).collect()),
            store: None,
        };
    };
    let runs = match store.list(limit).await {
        Ok(list) => list
            .into_iter()
            .map(|r| match live.iter().find(|j| j.id == r.id) {
                // Still going: the counts so far.
                Some(j) if r.answer.is_none() => j.entry(),
                _ => entry_of(r),
            })
            .collect(),
        Err(_) => live.iter().rev().map(|j| j.entry()).collect(),
    };
    RunList {
        runs: recovered(runs),
        store: Some(store.info().clone()),
    }
}

/// Marks each partly written run with the first later run that finished
/// and makes it good: a run of the same definition, or a repeat of it
/// (run again or resumed, following repeats of repeats).
fn recovered(mut runs: Vec<RunEntry>) -> Vec<RunEntry> {
    let repeats = |r: &RunEntry, of: u64| {
        let mut at = r.again_of;
        for _ in 0..50 {
            match at {
                Some(x) if x == of => return true,
                Some(x) => at = runs.iter().find(|e| e.id == x).and_then(|e| e.again_of),
                None => return false,
            }
        }
        false
    };
    let found: Vec<(usize, u64)> = runs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.state == Some(RunState::Partial))
        .filter_map(|(i, r)| {
            runs.iter()
                .filter(|x| x.id > r.id && x.done && x.ok)
                .filter(|x| x.version == r.version || repeats(x, r.id))
                .map(|x| x.id)
                .min()
                .map(|by| (i, by))
        })
        .collect();
    for (i, by) in found {
        runs[i].recovered_by = Some(by);
    }
    runs
}

/// The pipeline run `id` ran.
pub async fn pipeline_of(id: u64) -> Option<Pipeline> {
    if let Some(j) = job(id) {
        return Some(j.pipeline.clone());
    }
    history::store()?.pipeline(id).await.ok().flatten()
}

/// Runs the pipeline of run `id` again.
pub async fn again(id: u64, secrets: Vec<(String, String)>, base_dir: PathBuf) -> Option<u64> {
    let p = pipeline_of(id).await?;
    Some(
        start_job(
            p,
            secrets,
            base_dir,
            Some(id),
            None,
            None,
            RunSettings::default(),
        )
        .await,
    )
}

/// Runs the workflow of run `id` again from the action that failed, so the
/// actions that succeeded before it are not run again.
pub async fn resume(
    id: u64,
    secrets: Vec<(String, String)>,
    base_dir: PathBuf,
) -> Result<u64, String> {
    let p = pipeline_of(id)
        .await
        .ok_or_else(|| format!("no run {id}"))?;
    if !p.is_workflow() {
        return Err(
            "only a workflow can be resumed; run the pipeline again (an upsert or insert-new \
             output takes the rows it already wrote without adding them twice)"
                .into(),
        );
    }
    let answer = status(id)
        .await
        .and_then(|s| s.answer)
        .ok_or_else(|| format!("run {id} has not ended"))?;
    let failed = answer
        .actions
        .iter()
        .rev()
        .find(|a| !a.ok && a.depth == 0)
        .map(|a| a.name.clone())
        .ok_or_else(|| format!("run {id} has no failed action to resume from"))?;
    Ok(start_job(
        p,
        secrets,
        base_dir,
        Some(id),
        None,
        Some(failed),
        RunSettings::default(),
    )
    .await)
}

/// Answer of `GET /api/pipeline/run/{id}`.
#[derive(Debug, Serialize)]
pub struct RunStatus {
    pub id: u64,
    pub done: bool,
    pub millis: u64,
    /// Counts so far (updated after every 1024 rows).
    pub counts: Vec<Count>,
    /// Once done.
    pub answer: Option<RunAnswer>,
}

/// Runs kept in memory for polling (the latest ones).
const KEEP_JOBS: usize = 50;

fn jobs() -> &'static Mutex<Vec<Arc<Job>>> {
    static JOBS: OnceLock<Mutex<Vec<Arc<Job>>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Starts the whole pipeline on its own thread; follow it with [`status`].
pub async fn start(p: Pipeline, secrets: Vec<(String, String)>, base_dir: PathBuf) -> u64 {
    start_profiled(p, secrets, base_dir, false).await
}

pub async fn start_profiled(
    p: Pipeline,
    secrets: Vec<(String, String)>,
    base_dir: PathBuf,
    profile_steps: bool,
) -> u64 {
    start_job(
        p,
        secrets,
        base_dir,
        None,
        None,
        None,
        RunSettings {
            profile_steps,
            completion: None,
        },
    )
    .await
}

/// Starts `p` for a schedule (no secrets: passwords come from environment
/// variables); `trigger` names it in the history.
pub async fn start_triggered(p: Pipeline, base_dir: PathBuf, trigger: String) -> u64 {
    start_job(
        p,
        Vec::new(),
        base_dir,
        None,
        Some(trigger),
        None,
        RunSettings::default(),
    )
    .await
}

/// Start a scheduled run and return its completion independently of the
/// bounded list of recently active jobs. A dropped sender means the worker
/// ended without producing a result.
pub(crate) async fn start_scheduled(
    p: Pipeline,
    base_dir: PathBuf,
    trigger: String,
) -> (u64, tokio::sync::oneshot::Receiver<RunAnswer>) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let id = start_job(
        p,
        Vec::new(),
        base_dir,
        None,
        Some(trigger),
        None,
        RunSettings {
            profile_steps: false,
            completion: Some(tx),
        },
    )
    .await;
    (id, rx)
}

/// Whether run `id` is still going.
pub fn is_running(id: u64) -> bool {
    job(id).is_some_and(|j| j.answer.lock().expect("not poisoned").is_none())
}

#[derive(Default)]
struct RunSettings {
    profile_steps: bool,
    completion: Option<tokio::sync::oneshot::Sender<RunAnswer>>,
}

async fn start_job(
    p: Pipeline,
    secrets: Vec<(String, String)>,
    base_dir: PathBuf,
    again_of: Option<u64>,
    trigger: Option<String>,
    resume_from: Option<String>,
    settings: RunSettings,
) -> u64 {
    let RunSettings {
        profile_steps,
        completion,
    } = settings;
    let started_at = history::now_millis();
    let stored = match history::store() {
        Some(s) => s
            .begin(&p, started_at, again_of, trigger.as_deref())
            .await
            .ok(),
        None => None,
    };
    let mut list = jobs().lock().expect("not poisoned");
    let id = stored.unwrap_or_else(|| list.iter().map(|j| j.id).max().map_or(1, |m| m + 1));
    let job = Arc::new(Job {
        id,
        pipeline: p.clone(),
        started_at,
        again_of,
        trigger,
        progress: Arc::new(if profile_steps {
            Progress::profiled()
        } else {
            Progress::new()
        }),
        cancel: Arc::new(AtomicBool::new(false)),
        started: Instant::now(),
        answer: Mutex::new(None),
    });
    list.push(job.clone());
    let excess = list.len().saturating_sub(KEEP_JOBS);
    list.drain(..excess);
    drop(list);
    let handle = tokio::runtime::Handle::current();
    let metrics = crate::metrics::start_run();
    std::thread::spawn(move || {
        // Passwords kept in the credential store for what was not typed.
        let secrets = crate::secret::fill(&p, &secrets);
        let reject_file = rejected_file(id);
        if let Some(f) = &reject_file {
            let _ = std::fs::remove_file(f);
        }
        let mut a = run_with(
            &p,
            &secrets,
            &base_dir,
            Watch {
                progress: Some(job.progress.clone()),
                cancel: Some(job.cancel.clone()),
                reject_file,
                resume_from,
            },
        );
        a.cancelled = job.cancel.load(Ordering::Relaxed) && a.problem.is_some();
        settle(&mut a, &p, &job.progress);
        if stored.is_some()
            && let Some(s) = history::store()
        {
            // Best effort: the answer stays in memory either way.
            let _ = handle.block_on(s.finish(id, &a));
        }
        metrics.finish(&a);
        *job.answer.lock().expect("not poisoned") = Some(a);
        if let Some(completion) = completion {
            let answer = job.answer.lock().expect("not poisoned").clone();
            if let Some(answer) = answer {
                let _ = completion.send(answer);
            }
        }
    });
    id
}

/// Where run `id` is: counts so far, or the answer once done.
pub async fn status(id: u64) -> Option<RunStatus> {
    let Some(job) = job(id) else {
        let answer = history::store()?.answer(id).await.ok().flatten()?;
        return Some(RunStatus {
            id,
            done: true,
            millis: answer.millis,
            counts: answer.counts.clone(),
            answer: Some(answer),
        });
    };
    let answer = job.answer.lock().expect("not poisoned").clone();
    Some(RunStatus {
        id,
        done: answer.is_some(),
        millis: answer
            .as_ref()
            .map_or(job.started.elapsed().as_millis() as u64, |a| a.millis),
        counts: job.progress.snapshot().iter().map(Count::from).collect(),
        answer,
    })
}

/// Asks run `id` to stop: it ends after the current batch of rows (a
/// workflow: before its next action) and writes nothing. False when no
/// such run is going.
pub fn cancel(id: u64) -> bool {
    match job(id) {
        Some(j) if j.answer.lock().expect("not poisoned").is_none() => {
            j.cancel.store(true, Ordering::Relaxed);
            true
        }
        _ => false,
    }
}

/// Where run `id` writes the rows its steps reject: next to the history
/// file (`rejected/<id>.csv`), or in a temporary folder without one.
pub fn rejected_file(id: u64) -> Option<PathBuf> {
    static SCRATCH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let dir = match history::store() {
        Some(s) => s.rejected_dir(),
        // Unpredictable and for this user only, kept while serving.
        None => SCRATCH
            .get_or_init(|| {
                let dir = tempfile::Builder::new()
                    .prefix("hoppin-rejected-")
                    .tempdir();
                dir.ok().map(tempfile::TempDir::keep)
            })
            .clone()?,
    };
    std::fs::create_dir_all(&dir).ok()?;
    history::restrict(&dir, 0o700).ok()?;
    Some(dir.join(format!("{id}.csv")))
}

/// Composes the model and checks it.
fn definition_of(p: &Pipeline) -> Result<PipelineDef, Problem> {
    let a = compose(p);
    if let Some(problem) = a.problem {
        return Err(problem);
    }
    definition::parse(&a.toml).map_err(|e| Problem::from_engine(e, Some(p)))
}

/// Runs the whole pipeline.
pub fn run(p: &Pipeline, secrets: &[(String, String)], base_dir: &Path) -> RunAnswer {
    run_with(p, secrets, base_dir, Watch::default())
}

/// How a run from the editor is watched and steered.
#[derive(Default)]
struct Watch {
    progress: Option<Arc<Progress>>,
    cancel: Option<Arc<AtomicBool>>,
    reject_file: Option<PathBuf>,
    /// Workflows: the action to start at.
    resume_from: Option<String>,
}

/// `p` with every secret declared as a parameter: passwords such as
/// `SALES_PASSWORD` are only named inside `${...}` in the URL, and the
/// engine refuses values for parameters it does not know.
fn declared(p: &Pipeline, secrets: &[(String, String)]) -> Pipeline {
    let mut p = p.clone();
    for (k, _) in secrets {
        if !p.parameters.iter().any(|(n, _)| n == k) {
            p.parameters.push((k.clone(), String::new()));
        }
    }
    p
}

fn run_with(
    p: &Pipeline,
    secrets: &[(String, String)],
    base_dir: &Path,
    watch: Watch,
) -> RunAnswer {
    let p = &declared(p, secrets);
    let started = Instant::now();
    let mut answer = RunAnswer {
        base_dir: base_dir.display().to_string(),
        ..RunAnswer::default()
    };
    if p.is_workflow() {
        run_workflow(p, secrets, base_dir, watch, &mut answer);
        answer.millis = started.elapsed().as_millis() as u64;
        return answer;
    }
    let def = match definition_of(p) {
        Ok(d) => d,
        Err(problem) => {
            answer.problem = Some(problem);
            return answer;
        }
    };
    let reject_file = watch.reject_file.clone();
    let progress = watch.progress.clone();
    let opts = RunOptions {
        progress: watch.progress,
        cancel: watch.cancel,
        reject_file: watch.reject_file,
        ..options(base_dir, secrets)
    };
    match runner::run(&def, &opts) {
        Ok(r) => {
            answer.counts = r.steps.iter().map(Count::from).collect();
            answer.outputs = r
                .outputs
                .iter()
                .map(|(n, e)| (n.clone(), e.display()))
                .collect();
            answer.read = r.report.read;
            answer.written = r.report.written;
            answer.rejected = r.report.rejected;
            answer.rejected_rows = reject_file.is_some_and(|f| f.exists());
        }
        Err(e) => {
            answer.problem = Some(Problem::from_engine(e, Some(p)));
            if let Some(progress) = progress {
                answer.counts = progress.snapshot().iter().map(Count::from).collect();
            }
        }
    }
    answer.millis = started.elapsed().as_millis() as u64;
    answer
}

fn run_workflow(
    p: &Pipeline,
    secrets: &[(String, String)],
    base_dir: &Path,
    watch: Watch,
    answer: &mut RunAnswer,
) {
    let a = compose(p);
    if let Some(problem) = a.problem {
        answer.problem = Some(problem);
        return;
    }
    let def = match workflow::parse(&a.toml) {
        Ok(d) => d,
        Err(e) => {
            answer.problem = Some(Problem::from_engine(e, Some(p)));
            return;
        }
    };
    let opts = RunOptions {
        cancel: watch.cancel,
        resume_from: watch.resume_from,
        result_rows: None,
        ..options(base_dir, secrets)
    };
    match workflow::run(&def, &opts) {
        Ok(r) => {
            answer.actions = r
                .actions
                .iter()
                .map(|a| ActionResult {
                    name: a.name.clone(),
                    ok: a.ok,
                    message: a.message.clone(),
                    millis: a.elapsed.as_millis() as u64,
                    depth: a.depth,
                })
                .collect();
            if !r.ok {
                // The last action that failed at the top level says why.
                let failed = r.actions.iter().rev().find(|a| !a.ok && a.depth == 0);
                answer.problem = Some(Problem {
                    message: failed.map_or_else(
                        || "the workflow failed".to_string(),
                        |a| format!("action `{}`: {}", a.name, a.message),
                    ),
                    step: failed.map(|a| a.name.clone()),
                    key: None,
                    hop: None,
                });
            }
        }
        Err(e) => answer.problem = Some(Problem::from_engine(e, Some(p))),
    }
}

/// The links of the model: every hop, or the steps in order when it has
/// none.
fn links(p: &Pipeline) -> Vec<Hop> {
    if !p.hops.is_empty() || p.steps.len() < 2 {
        return p.hops.clone();
    }
    p.steps
        .windows(2)
        .map(|w| Hop {
            from: w[0].name.clone(),
            to: w[1].name.clone(),
            when: "rows".into(),
        })
        .collect()
}

/// A step that writes as it runs, which a preview must not run.
fn writes_while_running(ty: &str) -> bool {
    ty == "dimension"
}

/// The pipeline cut down to `target` and the steps before it.
struct Cut {
    pipeline: Pipeline,
    /// For each way out of `target`: the sink's name, the next step in the
    /// full pipeline and the route.
    taps: Vec<(String, Option<String>, String)>,
    /// Position of each hop of the cut in the full pipeline.
    hop_index: Vec<Option<usize>>,
    /// The steps of the full pipeline that run.
    keep: BTreeSet<String>,
}

fn cut(p: &Pipeline, target: &str, dir: &Path) -> Result<Cut, String> {
    let hops = links(p);
    let by_name = |n: &str| p.steps.iter().find(|s| s.name == n);
    let Some(target_step) = by_name(target) else {
        return Err(format!("there is no step `{target}`"));
    };
    // The steps before `target` (the second input of a join, lookup, …
    // comes over a hop too).
    let mut keep: BTreeSet<String> = BTreeSet::new();
    let mut todo = vec![target.to_string()];
    while let Some(n) = todo.pop() {
        if keep.insert(n.clone()) {
            todo.extend(hops.iter().filter(|h| h.to == n).map(|h| h.from.clone()));
        }
    }
    let mut out = Pipeline {
        name: p.name.clone(),
        description: None,
        parameters: p.parameters.clone(),
        ..Pipeline::default()
    };
    let mut sinks = 0usize;
    let mut sink = |name: String, out: &mut Pipeline| {
        sinks += 1;
        let file = dir.join(format!("{sinks}.csv"));
        out.steps.push(Step {
            name,
            ty: "csv-output".into(),
            fields: vec![Field {
                key: "file".into(),
                value: toml::Value::String(file.display().to_string()).to_string(),
            }],
        });
        file
    };
    let mut taps = Vec::new();
    let mut hop_index = Vec::new();
    for s in &p.steps {
        if !keep.contains(&s.name) {
            continue;
        }
        if s.ty.ends_with("-output") && s.name == target {
            // The rows it would write.
            sink(s.name.clone(), &mut out);
            taps.push((s.name.clone(), None, "rows".to_string()));
        } else {
            out.steps.push(s.clone());
        }
    }
    // Steps after the kept ones become CSV outputs; one for each hop when
    // several kept steps send to the same step (their columns can differ).
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (i, h) in hops.iter().enumerate() {
        if !keep.contains(&h.from) {
            continue;
        }
        if keep.contains(&h.to) {
            out.hops.push(h.clone());
            hop_index.push(Some(i));
            continue;
        }
        let shared = hops
            .iter()
            .filter(|o| o.to == h.to && keep.contains(&o.from))
            .count()
            > 1;
        let name = if shared {
            format!("{} \u{2192} {}", h.from, h.to)
        } else {
            h.to.clone()
        };
        if seen.insert(name.clone()) {
            sink(name.clone(), &mut out);
        }
        if h.from == target {
            taps.push((name.clone(), Some(h.to.clone()), h.when.clone()));
        }
        out.hops.push(Hop {
            from: h.from.clone(),
            to: name,
            when: h.when.clone(),
        });
        hop_index.push(Some(i));
    }
    // A step with no next step for its rows: show them anyway (a switch
    // sends only where its cases say).
    let has_rows = taps.iter().any(|(_, _, w)| w == "rows" || w == "true");
    if !has_rows && !target_step.ty.ends_with("-output") && target_step.ty != "switch" {
        let name = format!("{target} \u{2192}");
        sink(name.clone(), &mut out);
        taps.insert(0, (name.clone(), None, "rows".to_string()));
        out.hops.push(Hop {
            from: target.to_string(),
            to: name,
            when: "rows".into(),
        });
        hop_index.push(None);
    }
    Ok(Cut {
        pipeline: out,
        taps,
        hop_index,
        keep,
    })
}

/// Runs the steps `step` needs and returns what it sends on.
pub fn preview(
    p: &Pipeline,
    step: &str,
    secrets: &[(String, String)],
    base_dir: &Path,
) -> PreviewAnswer {
    preview_with(p, step, secrets, base_dir, None)
}

/// Preview a definition from an AI client using local inputs and temporary
/// output sinks. Only explicit parameters and definition defaults are used.
pub fn preview_local(
    p: &Pipeline,
    step: &str,
    params: &[(String, String)],
    base_dir: &Path,
    roots: &[PathBuf],
) -> PreviewAnswer {
    preview_with(p, step, params, base_dir, Some(roots))
}

fn preview_with(
    p: &Pipeline,
    step: &str,
    secrets: &[(String, String)],
    base_dir: &Path,
    roots: Option<&[PathBuf]>,
) -> PreviewAnswer {
    let p = &declared(p, secrets);
    let started = Instant::now();
    let mut answer = PreviewAnswer {
        step: step.to_string(),
        base_dir: base_dir.display().to_string(),
        ..PreviewAnswer::default()
    };
    let fail = |message: String| Problem {
        message,
        step: None,
        key: None,
        hop: None,
    };
    if p.is_workflow() {
        answer.blocked = Some("workflow".into());
        return answer;
    }
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            answer.problem = Some(fail(e.to_string()));
            return answer;
        }
    };
    let cut = match cut(p, step, dir.path()) {
        Ok(c) => c,
        Err(e) => {
            answer.problem = Some(fail(e));
            return answer;
        }
    };
    if cut
        .pipeline
        .steps
        .iter()
        .any(|s| writes_while_running(&s.ty))
    {
        answer.blocked = Some("writes".into());
        return answer;
    }
    // Messages name the steps as in the full pipeline; hops by their
    // position there.
    let fix = |mut problem: Problem| {
        if let Some(h) = problem.hop {
            problem.hop = cut.hop_index.get(h).copied().flatten();
        }
        if problem.step.is_none() {
            problem.step = Some(step.to_string());
        }
        problem
    };
    let def = match definition_of(&cut.pipeline) {
        Ok(d) => d,
        Err(problem) => {
            answer.problem = Some(fix(problem));
            return answer;
        }
    };
    // Nothing the preview runs may change a database, a topic or a web
    // service: such steps are only checked, not run.
    if let Some(s) = def.steps.iter().find(|s| s.kind.writes()) {
        answer.blocked = Some("writes".into());
        answer.problem = Some(Problem {
            message: format!(
                "`{}` ({}) changes data outside the pipeline when it runs, so the preview does not run it; preview a step before it, or run the pipeline",
                s.name,
                s.kind.type_name()
            ),
            step: Some(s.name.clone()),
            key: None,
            hop: None,
        });
        return answer;
    }
    let mut opts = options(base_dir, secrets);
    opts.use_env = roots.is_none();
    let local = roots.map(|roots| runner::LocalPreview {
        roots,
        scratch: dir.path(),
    });
    let plan = match &local {
        Some(local) => local.plan(&def, &opts),
        None => runner::plan(&def, &opts),
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(e) => {
            answer.problem = Some(fix(Problem::from_engine(e, Some(&cut.pipeline))));
            return answer;
        }
    };
    let result = match &local {
        Some(local) => local.run(&def, &opts),
        None => runner::run(&def, &opts),
    };
    let result = match result {
        Ok(r) => r,
        Err(e) => {
            answer.problem = Some(fix(Problem::from_engine(e, Some(&cut.pipeline))));
            return answer;
        }
    };
    answer.counts = result
        .steps
        .iter()
        .filter(|r| cut.keep.contains(&r.name))
        .map(Count::from)
        .collect();
    for (name, to, when) in &cut.taps {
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
        let file = sink_file(&cut.pipeline, name);
        let rows = file.map(|f| first_rows(&f)).unwrap_or_default();
        answer.routes.push(RouteRows {
            to: to.clone(),
            when: when.clone(),
            columns,
            rows,
            total,
        });
    }
    answer.millis = started.elapsed().as_millis() as u64;
    answer
}

fn sink_file(p: &Pipeline, name: &str) -> Option<PathBuf> {
    let s = p.steps.iter().find(|s| s.name == name)?;
    let f = s.fields.iter().find(|f| f.key == "file")?;
    let t = format!("x = {}", f.value).parse::<toml::Table>().ok()?;
    Some(PathBuf::from(t.get("x")?.as_str()?))
}

fn first_rows(path: &Path) -> Vec<Vec<String>> {
    let opts = CsvOptions {
        encoding: Some(TextEncoding::Utf8),
        delimiter: Some(b','),
        header: HeaderMode::Yes,
        ..CsvOptions::default()
    };
    let Ok(reader) = CsvReader::open(path, opts) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for row in reader {
        match row {
            Ok(Row::Good(rec)) => rows.push(rec.fields),
            Ok(_) => {}
            Err(_) => break,
        }
        if rows.len() >= PREVIEW_ROWS {
            break;
        }
    }
    rows
}

/// The runs as CSV for a spreadsheet: UTF-8 with a byte order mark, one
/// row per run, times on this computer's clock. Text that a spreadsheet
/// would take for a formula gets a leading `'`.
pub fn runs_csv(runs: &[RunEntry]) -> String {
    use chrono::{Local, TimeZone};
    let text = |s: &str| -> String {
        let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            format!("'{s}")
        } else {
            s.to_string()
        };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let mut out = String::from(
        "\u{feff}id,started,name,kind,state,seconds,read,written,rejected,outputs,trigger,again_of,recovered_by,version,problem\r\n",
    );
    for r in runs {
        let started = Local
            .timestamp_millis_opt(r.started_at as i64)
            .single()
            .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();
        let state = match (r.done, r.ok, r.state) {
            (false, ..) => "running",
            (_, _, Some(RunState::Ok)) | (_, true, None) => "ok",
            (_, _, Some(RunState::RolledBack)) => "rolled-back",
            (_, _, Some(RunState::Partial)) => "partial",
            (_, _, Some(RunState::Cancelled)) => "cancelled",
            (_, false, None) => "failed",
        };
        let outputs = r
            .output_states
            .iter()
            .map(|o| format!("{}={}", o.name, o.state))
            .collect::<Vec<_>>()
            .join("; ");
        let opt = |x: Option<u64>| x.map(|v| v.to_string()).unwrap_or_default();
        let fields = [
            r.id.to_string(),
            started,
            text(&r.name),
            r.kind.clone(),
            state.to_string(),
            format!("{:.3}", r.millis as f64 / 1000.0),
            r.read.to_string(),
            r.written.to_string(),
            r.rejected.to_string(),
            text(&outputs),
            text(r.trigger.as_deref().unwrap_or_default()),
            opt(r.again_of),
            opt(r.recovered_by),
            r.version.clone(),
            text(
                r.problem
                    .as_ref()
                    .map(|p| p.message.as_str())
                    .unwrap_or_default(),
            ),
        ];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::parse_text;

    const SRC: &str = r#"
format = 1
name = "振分"

[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "大口"
type = "filter"
condition = "数量 >= 10"

[[steps]]
name = "大口出力"
type = "csv-output"
file = "big.csv"

[[steps]]
name = "小口出力"
type = "csv-output"
file = "small.csv"

[[hops]]
from = "明細"
to = "大口"

[[hops]]
from = "大口"
to = "大口出力"

[[hops]]
from = "大口"
to = "小口出力"
when = "false"
"#;

    fn setup() -> (tempfile::TempDir, Pipeline) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("in.csv"),
            "品名,数量\nりんご,12\nみかん,3\nぶどう,20\n",
        )
        .unwrap();
        let a = parse_text(SRC);
        assert_eq!(a.problem, None);
        (dir, a.pipeline.unwrap())
    }

    #[test]
    fn preview_shows_each_way_out_and_writes_nothing() {
        let (dir, p) = setup();
        let a = preview(&p, "大口", &[], dir.path());
        assert_eq!(a.problem, None);
        assert_eq!(a.routes.len(), 2);
        let big = &a.routes[0];
        assert_eq!(big.to.as_deref(), Some("大口出力"));
        assert_eq!(big.when, "rows");
        assert_eq!(big.total, 2);
        assert_eq!(big.columns[0].name, "品名");
        assert_eq!(big.rows[0], ["りんご", "12"]);
        let small = &a.routes[1];
        assert_eq!(small.when, "false");
        assert_eq!(small.rows, [["みかん", "3"]]);
        let counts: Vec<_> = a.counts.iter().map(|c| c.step.as_str()).collect();
        assert_eq!(counts, ["明細", "大口"]);
        assert!(!dir.path().join("big.csv").exists());
        assert!(!dir.path().join("small.csv").exists());

        // An input: its rows; an output: the rows it would write.
        let a = preview(&p, "明細", &[], dir.path());
        assert_eq!(a.routes[0].total, 3);
        let a = preview(&p, "小口出力", &[], dir.path());
        assert_eq!(a.problem, None);
        assert_eq!(a.routes[0].to, None);
        assert_eq!(a.routes[0].rows, [["みかん", "3"]]);
        assert!(!dir.path().join("small.csv").exists());
    }

    #[test]
    fn preview_json_group_output_never_creates_the_target() {
        let (dir, mut pipeline) = setup();
        let output = pipeline
            .steps
            .iter_mut()
            .find(|step| step.name == "小口出力")
            .unwrap();
        output.ty = "json-group-output".into();
        output.fields = vec![
            Field {
                key: "file".into(),
                value: "\"untouched.json\"".into(),
            },
            Field {
                key: "config".into(),
                value: "{ output = \"json\", fields = [] }".into(),
            },
        ];
        let result = preview(&pipeline, "小口出力", &[], dir.path());
        assert_eq!(result.problem, None);
        assert_eq!(result.routes[0].rows, [["みかん", "3"]]);
        assert!(!dir.path().join("untouched.json").exists());
    }

    #[test]
    fn passwords_named_only_in_a_url_can_be_given() {
        // The editor writes `${DB_PASSWORD}` into the URL without declaring
        // DB_PASSWORD; the password typed in the page must still be used.
        let (dir, mut p) = setup();
        p.parameters
            .push(("DB_URL".into(), "postgres://app:${DB_PASSWORD}@db/x".into()));
        p.steps[2].fields[0].value = "\"big_${DB_PASSWORD}.csv\"".into();
        let secrets = [("DB_PASSWORD".to_string(), "pw".to_string())];
        let a = run(&p, &secrets, dir.path());
        assert_eq!(a.problem, None);
        assert!(dir.path().join("big_pw.csv").exists());
        assert_eq!(preview(&p, "大口", &secrets, dir.path()).problem, None);
    }

    #[test]
    fn preview_ignores_problems_after_the_step() {
        let (dir, mut p) = setup();
        p.steps[3].fields.clear(); // 小口出力 without `file`
        assert!(run(&p, &[], dir.path()).problem.is_some());
        let a = preview(&p, "明細", &[], dir.path());
        assert_eq!(a.problem, None);
        // A step with nothing after it still shows its rows.
        p.hops.retain(|h| h.from != "大口");
        let a = preview(&p, "大口", &[], dir.path());
        assert_eq!(a.problem, None);
        assert_eq!(a.routes[0].to, None);
        assert_eq!(a.routes[0].total, 2);
    }

    #[test]
    fn preview_names_the_step_with_the_problem() {
        let (dir, mut p) = setup();
        p.steps[1].fields[0].value = "\"無い列 >= 10\"".into();
        let a = preview(&p, "大口", &[], dir.path());
        let pr = a.problem.unwrap();
        assert_eq!(pr.step.as_deref(), Some("大口"), "{}", pr.message);
    }

    #[test]
    fn runs_export_as_csv_for_a_spreadsheet() {
        let entry =
            |id: u64, name: &str, state: Option<RunState>, problem: Option<&str>| RunEntry {
                id,
                name: name.into(),
                kind: "pipeline".into(),
                started_at: 1_800_000_000_000,
                again_of: None,
                done: true,
                ok: problem.is_none(),
                millis: 1234,
                read: 10,
                written: 8,
                rejected: 2,
                problem: problem.map(|m| Problem {
                    message: m.into(),
                    step: None,
                    key: None,
                    hop: None,
                }),
                steps: 3,
                version: "abc".into(),
                trigger: Some("毎朝".into()),
                state,
                output_states: vec![OutputStatus {
                    name: "売上".into(),
                    state: "written".into(),
                }],
                recovered_by: None,
            };
        let csv = runs_csv(&[
            entry(
                2,
                "月次 \"売上\"",
                Some(RunState::Partial),
                Some("=HYPERLINK(\"x\")"),
            ),
            entry(1, "古い", None, None),
        ]);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert!(lines[0].starts_with("\u{feff}id,started,name"));
        assert!(
            lines[1].starts_with("2,") && lines[1].contains(",\"月次 \"\"売上\"\"\",pipeline,partial,1.234,10,8,2,\"売上=written\",\"毎朝\","),
            "{}",
            lines[1]
        );
        assert!(
            lines[1].ends_with(",abc,\"'=HYPERLINK(\"\"x\"\")\""),
            "{}",
            lines[1]
        );
        assert!(lines[2].contains(",ok,"), "{}", lines[2]);
        assert_eq!(lines.len(), 4);
    }

    async fn sql(url: &str, statements: &[&'static str]) {
        use sqlx::Connection;
        let mut c = sqlx::SqliteConnection::connect(url).await.unwrap();
        for q in statements {
            sqlx::query(*q).execute(&mut c).await.unwrap();
        }
    }

    async fn wait(id: u64) -> RunAnswer {
        for _ in 0..1000 {
            let st = status(id).await.unwrap();
            if st.done {
                return st.answer.unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("run {id} did not end");
    }

    /// A preview never runs a step that changes a database: a db-query
    /// with UPDATE (before the previewed step, or the step itself) is only
    /// named, and the table keeps its rows.
    #[test]
    fn preview_does_not_run_statements_that_change_data() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.path().join("a.db").display());
        rt.block_on(sql(
            &url,
            &[
                "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)",
                "INSERT INTO t VALUES (1, 0)",
            ],
        ));
        std::fs::write(dir.path().join("in.csv"), "id\n1\n").unwrap();
        for (query, blocked) in [
            ("UPDATE t SET n = n + 1 WHERE id = ?", true),
            (
                "/* x */ WITH a AS (SELECT 1) DELETE FROM t WHERE id = ?",
                true,
            ),
            ("SELECT n FROM t WHERE id = ?", false),
        ] {
            let src = format!(
                "name = \"更新\"\n\
                 [[steps]]\nname = \"入力\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                 [[steps]]\nname = \"更新\"\ntype = \"db-query\"\nurl = '{url}'\nquery = \"{query}\"\nparams = [\"id\"]\n\
                 [[steps]]\nname = \"後\"\ntype = \"pass\"\n\
                 [[hops]]\nfrom = \"入力\"\nto = \"更新\"\n[[hops]]\nfrom = \"更新\"\nto = \"後\"\n"
            );
            let p = crate::pipeline::parse_text(&src).pipeline.unwrap();
            for step in ["更新", "後"] {
                let a = preview(&p, step, &[], dir.path());
                if blocked {
                    assert_eq!(a.blocked.as_deref(), Some("writes"), "{query}");
                    let pr = a.problem.unwrap();
                    assert_eq!(pr.step.as_deref(), Some("更新"));
                } else {
                    assert_eq!(a.blocked, None, "{:?}", a.problem);
                    assert_eq!(a.problem, None);
                }
            }
            assert_eq!(preview(&p, "入力", &[], dir.path()).blocked, None);
        }
        let n: (i64, i64) = rt.block_on(async {
            use sqlx::Connection;
            let mut c = sqlx::SqliteConnection::connect(&url).await.unwrap();
            sqlx::query_as("SELECT count(*), sum(n) FROM t")
                .fetch_one(&mut c)
                .await
                .unwrap()
        });
        assert_eq!(n, (1, 0));
    }

    /// The second database's COMMIT fails (a deferred foreign key) after
    /// the first committed: the run is partly written, says which output
    /// holds rows, and a later run again that finishes marks it recovered.
    #[tokio::test(flavor = "multi_thread")]
    async fn partly_written_runs_say_so_and_are_recovered_by_a_rerun() {
        let dir = tempfile::tempdir().unwrap();
        let url_a = format!("sqlite://{}?mode=rwc", dir.path().join("a.db").display());
        let url_b = format!("sqlite://{}?mode=rwc", dir.path().join("b.db").display());
        sql(
            &url_a,
            &["CREATE TABLE a (id INTEGER PRIMARY KEY, shop INTEGER)"],
        )
        .await;
        sql(
            &url_b,
            &[
                "CREATE TABLE shops (id INTEGER PRIMARY KEY)",
                "CREATE TABLE b (id INTEGER PRIMARY KEY, \
                 shop INTEGER REFERENCES shops(id) DEFERRABLE INITIALLY DEFERRED)",
                "INSERT INTO shops VALUES (1)",
            ],
        )
        .await;
        std::fs::write(dir.path().join("in.csv"), "id,shop\n1,1\n2,2\n").unwrap();
        let src = format!(
            "name = \"二つのDB\"\n\
             [[steps]]\nname = \"入力\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"A\"\ntype = \"db-output\"\nurl = '{url_a}'\ntable = \"a\"\nmode = \"upsert\"\n\
             [[steps]]\nname = \"B\"\ntype = \"db-output\"\nurl = '{url_b}'\ntable = \"b\"\nmode = \"upsert\"\n\
             [[hops]]\nfrom = \"入力\"\nto = \"A\"\n[[hops]]\nfrom = \"入力\"\nto = \"B\"\n"
        );
        let p = crate::pipeline::parse_text(&src).pipeline.unwrap();
        let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
        let a = wait(id).await;
        assert!(a.problem.is_some());
        assert_eq!(a.state, Some(RunState::Partial), "{:?}", a.problem);
        let states: Vec<(&str, &str)> = a
            .output_states
            .iter()
            .map(|o| (o.name.as_str(), o.state.as_str()))
            .collect();
        assert_eq!(states, [("A", "written"), ("B", "rolled-back")]);

        sql(&url_b, &["INSERT INTO shops VALUES (2)"]).await;
        let id2 = again(id, Vec::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        let a2 = wait(id2).await;
        assert_eq!(a2.state, Some(RunState::Ok), "{:?}", a2.problem);
        let runs = history().await.runs;
        let first = runs.iter().find(|e| e.id == id).unwrap();
        assert_eq!(first.state, Some(RunState::Partial));
        assert_eq!(first.recovered_by, Some(id2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failures_before_any_commit_are_rolled_back() {
        let (dir, mut p) = setup();
        p.steps[3].fields.clear(); // 小口出力 without `file`
        let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
        let a = wait(id).await;
        assert_eq!(a.state, Some(RunState::RolledBack));
        assert!(a.output_states.iter().all(|o| o.state == "rolled-back"));
        assert!(!a.output_states.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn step_timing_is_opt_in_and_survives_serialization() {
        let (dir, p) = setup();
        let id = start_profiled(p, Vec::new(), dir.path().to_path_buf(), true).await;
        let answer = wait(id).await;
        assert_eq!(answer.problem, None);
        assert_eq!(answer.counts.len(), 4);
        assert!(answer.counts.iter().all(|c| c.processing_ns.is_some()));
        assert!(answer.counts.iter().any(|c| c.processing_ns.unwrap() > 0));
        let encoded = serde_json::to_string(&answer).unwrap();
        let decoded: RunAnswer = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            decoded.counts[0].processing_ns,
            answer.counts[0].processing_ns
        );
        // Old run history has no timing field.
        let old = r#"{"step":"old","rows_in":1,"rows_out":1,"skipped":0,"rejected":0,"to_false":0,"to_error":0}"#;
        assert_eq!(
            serde_json::from_str::<Count>(old).unwrap().processing_ns,
            None
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn started_runs_report_counts_then_the_answer() {
        let previous_ok = crate::metrics::completed_ok();
        let (dir, p) = setup();
        let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
        let mut st = status(id).await.unwrap();
        for _ in 0..500 {
            if st.done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            st = status(id).await.unwrap();
        }
        assert!(st.done);
        let a = st.answer.unwrap();
        assert_eq!(a.problem, None);
        assert_eq!(a.written, 3);
        assert!(crate::metrics::completed_ok() > previous_ok);
        assert_eq!(st.counts.len(), 4);
        assert!(status(id + 1000).await.is_none());

        // In the history, and run again.
        let entry = history()
            .await
            .runs
            .into_iter()
            .find(|e| e.id == id)
            .unwrap();
        assert!(entry.done && entry.ok);
        assert_eq!((entry.name.as_str(), entry.written), ("振分", 3));
        let id2 = again(id, Vec::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_ne!(id2, id);
        let mut st = status(id2).await.unwrap();
        for _ in 0..500 {
            if st.done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            st = status(id2).await.unwrap();
        }
        assert!(st.done);
        let e2 = history()
            .await
            .runs
            .into_iter()
            .find(|e| e.id == id2)
            .unwrap();
        assert_eq!(e2.again_of, Some(id));
        assert!(
            again(id + 1000, Vec::new(), dir.path().to_path_buf())
                .await
                .is_none()
        );
    }

    async fn finished(id: u64) -> RunStatus {
        for _ in 0..1000 {
            let st = status(id).await.unwrap();
            if st.done {
                return st;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("run {id} did not end");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn workflows_resume_from_the_failed_action() {
        let dir = tempfile::tempdir().unwrap();
        let wf = parse_text(
            r#"
format = 1
name = "月次"

[[actions]]
name = "準備"
type = "log"
text = "開始"

[[actions]]
name = "確認"
type = "file-exists"
file = "入力.csv"

[[actions]]
name = "完了"
type = "log"
text = "終了"

[[hops]]
from = "準備"
to = "確認"

[[hops]]
from = "確認"
to = "完了"
"#,
        )
        .pipeline
        .unwrap();
        let base = dir.path().to_path_buf();
        let id = start(wf.clone(), Vec::new(), base.clone()).await;
        let a = finished(id).await.answer.unwrap();
        assert!(a.problem.is_some());
        std::fs::write(dir.path().join("入力.csv"), "a\n").unwrap();
        let id2 = resume(id, Vec::new(), base.clone()).await.unwrap();
        let a = finished(id2).await.answer.unwrap();
        assert_eq!(a.problem, None);
        let ran: Vec<_> = a.actions.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(ran, ["確認", "完了"]);
        // Nothing failed: nothing to resume.
        let e = resume(id2, Vec::new(), base.clone()).await.unwrap_err();
        assert!(e.contains("no failed action"), "{e}");
        // Pipelines are run again instead.
        let (_d, p) = setup();
        let id3 = start(p, Vec::new(), base.clone()).await;
        finished(id3).await;
        let e = resume(id3, Vec::new(), base).await.unwrap_err();
        assert!(e.contains("run the pipeline again"), "{e}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_can_be_cancelled_and_write_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut csv = String::from("番号,金額\n");
        for i in 0..2_000_000 {
            csv.push_str(&format!("{i},{}\n", i % 1000));
        }
        std::fs::write(dir.path().join("in.csv"), csv).unwrap();
        let p = parse_text(
            "[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
        )
        .pipeline
        .unwrap();
        let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
        // Once rows flow.
        while status(id).await.unwrap().counts.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        assert!(cancel(id));
        let a = finished(id).await.answer.unwrap();
        assert!(a.cancelled);
        assert_eq!(a.problem.unwrap().message, runner::CANCELLED);
        assert!(!dir.path().join("out.csv").exists());
        assert!(!cancel(id), "already over");
        assert!(!cancel(id + 1000));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rejected_rows_can_be_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("in.csv"),
            "品名,数量\nりんご,12\nみかん,3.5\nぶどう,x\n",
        )
        .unwrap();
        let p = parse_text(
            "[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n\
             [[steps]]\nname = \"型\"\ntype = \"cast\"\ncolumns = { \"数量\" = \"integer\" }\n\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
        )
        .pipeline
        .unwrap();
        let id = start(p.clone(), Vec::new(), dir.path().to_path_buf()).await;
        let a = finished(id).await.answer.unwrap();
        assert_eq!((a.written, a.rejected), (1, 2));
        assert!(a.rejected_rows);
        let text = std::fs::read_to_string(rejected_file(id).unwrap()).unwrap();
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.contains("ぶどう,x"), "{text}");

        // A run without rejected rows has no file.
        std::fs::write(dir.path().join("in.csv"), "品名,数量\nりんご,12\n").unwrap();
        let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
        let a = finished(id).await.answer.unwrap();
        assert!(!a.rejected_rows);
        assert!(!rejected_file(id).unwrap().exists());
    }

    #[test]
    fn workflows_run_their_actions() {
        let (dir, _) = setup();
        std::fs::write(dir.path().join("振分.toml"), SRC).unwrap();
        let src = r#"
format = 1
name = "月次"

[[actions]]
name = "振分"
type = "pipeline"
file = "振分.toml"

[[actions]]
name = "確認"
type = "file-exists"
file = "big.csv"

[[actions]]
name = "無い"
type = "file-exists"
file = "none.csv"

[[hops]]
from = "振分"
to = "確認"

[[hops]]
from = "確認"
to = "無い"
"#;
        let a = parse_text(src);
        assert_eq!(a.problem, None, "{}", a.toml);
        let p = a.pipeline.unwrap();
        assert!(p.is_workflow());
        assert_eq!(p.hops[0].when, "success");
        let c = compose(&p);
        assert_eq!(c.problem, None, "{}", c.toml);
        let r = run(&p, &[], dir.path());
        assert_eq!(r.actions.len(), 3, "{r:?}");
        assert!(r.actions[0].ok && r.actions[1].ok && !r.actions[2].ok);
        let pr = r.problem.unwrap();
        assert_eq!(pr.step.as_deref(), Some("無い"), "{}", pr.message);
        assert_eq!(
            preview(&p, "振分", &[], dir.path()).blocked.as_deref(),
            Some("workflow")
        );
    }

    #[test]
    fn run_writes_the_outputs() {
        let (dir, p) = setup();
        let a = run(&p, &[], dir.path());
        assert_eq!(a.problem, None);
        assert_eq!((a.read, a.written), (3, 3));
        assert_eq!(a.counts.len(), 4);
        let big = std::fs::read_to_string(dir.path().join("big.csv")).unwrap();
        assert_eq!(big.lines().count(), 3);
    }
}
