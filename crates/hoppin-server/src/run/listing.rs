//! Past runs: the list, running one again, and the CSV export.

use super::*;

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
    /// The user who started it, where users sign in.
    pub started_by: Option<String>,
    /// The file it ran, when it was run as saved in the folder.
    pub file: Option<String>,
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
pub(super) const LIST_RUNS: usize = 200;

pub(super) fn kind_of(p: &Pipeline) -> &'static str {
    if p.is_workflow() {
        "workflow"
    } else {
        "pipeline"
    }
}

pub(super) fn entry_of(r: history::Record) -> RunEntry {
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
        started_by: r.started_by,
        file: r.file,
    }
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

/// The latest runs of files as saved in the folder, newest first; with
/// `id`, only that run.
pub(crate) async fn of_files(limit: usize, id: Option<u64>) -> Vec<RunEntry> {
    let live: Vec<RunEntry> = {
        let jobs = jobs().lock().expect("not poisoned").clone();
        jobs.iter()
            .rev()
            .filter(|j| j.origin.file.is_some() && id.is_none_or(|id| id == j.id))
            .map(|j| j.entry())
            .collect()
    };
    let kept = match history::store() {
        Some(s) => s.of_files(limit, id).await.unwrap_or_default(),
        None => return live,
    };
    let mut runs: Vec<RunEntry> = kept
        .into_iter()
        .filter(|r| !live.iter().any(|l| l.id == r.id))
        .map(entry_of)
        .collect();
    runs.extend(live);
    runs.sort_by_key(|r| std::cmp::Reverse(r.id));
    runs
}

/// The latest run of each definition (name, kind and version) and file,
/// newest first: from the history file, or since `hoppin serve` started.
pub async fn latest() -> Vec<RunEntry> {
    let live: Vec<Arc<Job>> = jobs().lock().expect("not poisoned").clone();
    if let Some(store) = history::store()
        && let Ok(list) = store.latest().await
    {
        return list.into_iter().map(entry_of).collect();
    }
    live.iter().rev().map(|j| j.entry()).collect()
}

/// Marks each partly written run with the first later run that finished
/// and makes it good: a run of the same definition, or a repeat of it
/// (run again or resumed, following repeats of repeats).
pub(super) fn recovered(mut runs: Vec<RunEntry>) -> Vec<RunEntry> {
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
        "\u{feff}id,started,name,kind,state,seconds,read,written,rejected,outputs,trigger,again_of,recovered_by,version,problem,started_by\r\n",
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
            (_, _, Some(RunState::AwaitingReview)) => "awaiting-review",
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
            text(r.started_by.as_deref().unwrap_or_default()),
        ];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    out
}
