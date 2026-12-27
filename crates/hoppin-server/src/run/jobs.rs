//! Runs started from the editor: one thread each, watched by polling.

use super::*;

tokio::task_local! {
    /// The user whose request is being answered (see [`crate::auth`]).
    pub(crate) static STARTED_BY: Option<String>;
}

/// A run started from the editor, watched by polling.
pub(super) struct Job {
    pub(super) id: u64,
    /// What ran (without secrets), to open or run again.
    pub(super) pipeline: Pipeline,
    /// Milliseconds since 1970 when it started.
    pub(super) started_at: u64,
    pub(super) origin: history::Origin,
    pub(super) progress: Arc<Progress>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) started: Instant,
    pub(super) answer: Mutex<Option<RunAnswer>>,
}

impl Job {
    pub(super) fn entry(&self) -> RunEntry {
        let a = self.answer.lock().expect("not poisoned").clone();
        RunEntry {
            id: self.id,
            name: self.pipeline.name.clone(),
            kind: kind_of(&self.pipeline).into(),
            started_at: self.started_at,
            again_of: self.origin.again_of,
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
            trigger: self.origin.trigger.clone(),
            started_by: self.origin.started_by.clone(),
            file: self.origin.file.clone(),
        }
    }
}

pub(super) fn job(id: u64) -> Option<Arc<Job>> {
    jobs()
        .lock()
        .expect("not poisoned")
        .iter()
        .find(|j| j.id == id)
        .cloned()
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
pub(super) const KEEP_JOBS: usize = 50;

pub(super) fn jobs() -> &'static Mutex<Vec<Arc<Job>>> {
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
            ..RunSettings::default()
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

/// Starts `p`, read from `file` in the folder, with values for parameters.
pub(crate) async fn start_file(
    p: Pipeline,
    parameters: Vec<(String, String)>,
    base_dir: PathBuf,
    file: String,
) -> u64 {
    start_job(
        p,
        parameters,
        base_dir,
        None,
        None,
        None,
        RunSettings {
            file: Some(file),
            ..RunSettings::default()
        },
    )
    .await
}

/// Whether a run of `file` is going.
pub(crate) fn file_running(file: &str) -> bool {
    jobs().lock().expect("not poisoned").iter().any(|j| {
        j.origin.file.as_deref() == Some(file) && j.answer.lock().expect("not poisoned").is_none()
    })
}

/// Starts the scheduled run already noted in the history as `id`, and
/// returns its completion independently of the bounded list of recently
/// active jobs. A dropped sender means the worker ended without producing a
/// result.
pub(crate) async fn start_scheduled(
    p: Pipeline,
    base_dir: PathBuf,
    trigger: String,
    noted: (u64, u64),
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
            completion: Some(tx),
            noted: Some(noted),
            ..RunSettings::default()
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
pub(super) struct RunSettings {
    pub(super) profile_steps: bool,
    pub(super) quality_review: Option<Arc<hoppin_engine::reliability::QualityReview>>,
    pub(super) completion: Option<tokio::sync::oneshot::Sender<RunAnswer>>,
    /// The file in the folder that runs.
    pub(super) file: Option<String>,
    /// Id and start of a run already noted in the history.
    pub(super) noted: Option<(u64, u64)>,
}

pub(super) async fn start_job(
    p: Pipeline,
    secrets: Vec<(String, String)>,
    base_dir: PathBuf,
    again_of: Option<u64>,
    trigger: Option<String>,
    resume_from: Option<String>,
    settings: RunSettings,
) -> u64 {
    let p = declared(&p, &secrets);
    let RunSettings {
        quality_review,
        profile_steps,
        completion,
        file,
        noted,
    } = settings;
    let origin = history::Origin {
        again_of,
        trigger,
        started_by: STARTED_BY.try_with(Clone::clone).ok().flatten(),
        file,
    };
    let started_at = noted.map_or_else(history::now_millis, |(_, at)| at);
    let stored = match (noted, history::store()) {
        (Some((id, _)), _) => Some(id),
        (None, Some(s)) => s.begin(&p, started_at, &origin).await.ok(),
        (None, None) => None,
    };
    let mut list = jobs().lock().expect("not poisoned");
    let id = stored.unwrap_or_else(|| list.iter().map(|j| j.id).max().map_or(1, |m| m + 1));
    let job = Arc::new(Job {
        id,
        pipeline: p.clone(),
        started_at,
        origin,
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
                quality_review,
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
            // The answer stays in memory either way; without it the history
            // would call the run interrupted after a restart.
            if let Err(e) = handle.block_on(s.finish(id, &a)) {
                eprintln!("warning: run {id} was not saved in the run history: {e}");
            }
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

/// Resume only a server-authorized review. Original sources are re-read; the
/// engine compares the complete content before it permits an exception.
pub(crate) async fn start_quality_review(
    p: Pipeline,
    secrets: Vec<(String, String)>,
    base_dir: PathBuf,
    origin: u64,
    review: Arc<hoppin_engine::reliability::QualityReview>,
) -> Result<u64, String> {
    let store = history::store()
        .ok_or("persistent history is required before starting a quality continuation")?;
    let p = declared(&p, &secrets);
    let started = history::now_millis();
    let origin_record = history::Origin {
        again_of: Some(origin),
        started_by: STARTED_BY.try_with(Clone::clone).ok().flatten(),
        ..Default::default()
    };
    let id = store.begin(&p, started, &origin_record).await?;
    Ok(start_job(
        p,
        secrets,
        base_dir,
        Some(origin),
        None,
        None,
        RunSettings {
            quality_review: Some(review),
            noted: Some((id, started)),
            ..RunSettings::default()
        },
    )
    .await)
}
