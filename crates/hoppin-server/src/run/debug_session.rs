//! One cancellable breakpoint session over cached input rows.
use super::*;
use hoppin_core::data::Value;
use hoppin_engine::debug::Breakpoint;
use std::sync::atomic::AtomicU64;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static SESSION: Mutex<Option<Arc<Session>>> = Mutex::new(None);

#[derive(Debug, Deserialize)]
pub struct DebugRequest {
    pub pipeline: Pipeline,
    pub step: String,
    pub cache_id: u64,
    pub condition: String,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}
#[derive(Debug, Serialize)]
pub struct DebugStarted {
    pub id: u64,
}
#[derive(Debug, Serialize)]
pub struct DebugCell {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub value: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct DebugRow {
    pub number: u64,
    pub cells: Vec<DebugCell>,
}
#[derive(Debug, Serialize)]
pub struct DebugStatus {
    pub id: u64,
    pub state: &'static str,
    pub hits: u64,
    pub row: Option<DebugRow>,
    pub answer: Option<serde_json::Value>,
    pub error: Option<String>,
}
struct Session {
    id: u64,
    breakpoint: Arc<Breakpoint>,
    cancel: Arc<AtomicBool>,
    answer: Mutex<Option<Result<PreviewAnswer, String>>>,
}
fn session(id: u64) -> Result<Arc<Session>, String> {
    SESSION
        .lock()
        .map_err(|_| "debug session lock poisoned")?
        .as_ref()
        .filter(|s| s.id == id)
        .cloned()
        .ok_or_else(|| "the debug session is no longer available".into())
}

pub fn start_debug(
    p: Pipeline,
    step: String,
    cache_id: u64,
    condition: String,
    secrets: Vec<(String, String)>,
    base: PathBuf,
) -> Result<DebugStarted, String> {
    let breakpoint = Arc::new(Breakpoint::new(&step, &condition)?);
    let mut slot = SESSION.lock().map_err(|_| "debug session lock poisoned")?;
    if slot
        .as_ref()
        .is_some_and(|s| s.answer.lock().map(|a| a.is_none()).unwrap_or(true))
    {
        return Err("another debug session is still running".into());
    }
    let job = Arc::new(Session {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        breakpoint,
        cancel: Arc::new(AtomicBool::new(false)),
        answer: Mutex::new(None),
    });
    let worker = job.clone();
    std::thread::Builder::new()
        .name("hoppin-debug-preview".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::debug_cache::replay_debug(
                    &p,
                    &step,
                    cache_id,
                    &secrets,
                    &base,
                    worker.breakpoint.clone(),
                    worker.cancel.clone(),
                )
            }))
            .unwrap_or_else(|_| Err("the debug worker stopped unexpectedly".into()));
            if let Ok(mut answer) = worker.answer.lock() {
                *answer = Some(result);
            }
        })
        .map_err(|e| format!("cannot start debug session: {e}"))?;
    let id = job.id;
    *slot = Some(job);
    Ok(DebugStarted { id })
}

pub fn debug_status(id: u64) -> Result<DebugStatus, String> {
    let job = session(id)?;
    let hit = job.breakpoint.snapshot();
    let answer = job
        .answer
        .lock()
        .map_err(|_| "debug session lock poisoned")?;
    let (state, result, error) = match answer.as_ref() {
        Some(Ok(a)) => (
            "finished",
            Some(serde_json::to_value(a).map_err(|e| e.to_string())?),
            None,
        ),
        Some(Err(e)) if job.cancel.load(Ordering::Relaxed) => ("cancelled", None, Some(e.clone())),
        Some(Err(e)) => ("failed", None, Some(e.clone())),
        None if hit.paused => ("paused", None, None),
        None => ("running", None, None),
    };
    let row = match (hit.row, hit.schema) {
        (Some(row), Some(schema)) => Some(DebugRow {
            number: row.row,
            cells: schema
                .fields
                .iter()
                .zip(row.values)
                .map(|(field, value)| DebugCell {
                    name: field.name.clone(),
                    ty: field.ty.to_string(),
                    value: match value {
                        Value::Null => None,
                        value => Some(value.to_string()),
                    },
                })
                .collect(),
        }),
        _ => None,
    };
    Ok(DebugStatus {
        id,
        state,
        hits: hit.hits,
        row,
        answer: result,
        error,
    })
}

pub fn resume_debug(id: u64) -> Result<(), String> {
    if session(id)?.breakpoint.resume() {
        Ok(())
    } else {
        Err("the debug session is not paused".into())
    }
}
pub fn cancel_debug(id: u64) -> Result<(), String> {
    let job = session(id)?;
    if job
        .answer
        .lock()
        .map_err(|_| "debug session lock poisoned")?
        .is_some()
    {
        return Err("the debug session has already finished".into());
    }
    job.cancel.store(true, Ordering::Relaxed);
    Ok(())
}
pub(super) fn cancel_any() {
    if let Ok(mut slot) = SESSION.lock()
        && let Some(job) = slot.take()
    {
        job.cancel.store(true, Ordering::Relaxed);
    }
}
