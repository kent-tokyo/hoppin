//! The graph executor behind [`crate::runner`]: one thread per step, rows
//! in batches over bounded queues.
//!
//! * A step with several next steps copies each row to all of them, or
//!   deals the rows out in turn (`send = "distribute"`).
//! * A step with several previous steps takes their rows as they come
//!   (their columns must match).
//! * A filter's `false` route gets the rows that do not match; an `error`
//!   route gets the rows a step rejects, with the reason added.
//! * When a step fails, every step stops and no output is committed.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use hoppin_core::data::{DataError, Item, Location, RecordSink, Rejected, Row, Schema, Value};
use hoppin_core::output::OutputFile;
use hoppin_csv::CsvSink;
use hoppin_csv::write::ConvertOptions;
use hoppin_encoding::TextEncoding;
use hoppin_excel::XlsxSink;

use crate::db_step::DbWriter;
use crate::definition::{Route, StepDef, StepKind};
use crate::runner::{Endpoint, Plan, RunResult, StepReport, open_source, transform};
use crate::{Outcome, RunReport, Transform};

mod build;
mod outputs;
mod parallel;
mod reject_log;
mod segment;
mod threaded;
pub(crate) use build::{Built, build_cached};
use build::{InputThread, step_report};
use outputs::{
    BoundedOut, CsvOut, CsvTarget, DurableOut, FileOut, JsonBlockFileOut, JsonGroupFileOut,
    JsonOut, MemOut, ParquetOut, SplitCsvOut, XlsxOut, XmlOut, delimiter, encoding, temp_name,
};
use reject_log::RejectLog;
use segment::{OutputSpec, Segment, Tail, Unit, run_segment, spawn_input};
use threaded::{MakeOut, ThreadedOut};

/// Rows per batch sent between steps.
const BATCH: usize = 1024;
/// Batches waiting in front of a step before the steps before it wait.
const QUEUE: usize = 4;
/// Rejected rows kept for the report.
const KEEP_REJECTS: usize = 10;

/// Rows for a step's first (0) or second (1) input: joins and lookups
/// have two.
enum Msg {
    Rows(u8, Vec<Row>),
    End(u8),
}

/// Why a step stopped.
enum Fail {
    /// The step's own error.
    Real(String),
    /// Another step stopped first.
    Gone,
}

impl From<DataError> for Fail {
    fn from(e: DataError) -> Fail {
        Fail::Real(e.to_string())
    }
}

/// Shared by every step of a run.
#[derive(Clone)]
struct Shared {
    profile_steps: bool,
    stop: Arc<AtomicBool>,
    rejects: Arc<Mutex<Vec<Rejected>>>,
    progress: Option<Arc<crate::runner::Progress>>,
    /// Set from outside to cancel the run.
    cancel: Option<Arc<AtomicBool>>,
    /// Every rejected row, written as it comes (`RunOptions::reject_file`).
    reject_log: Option<Arc<Mutex<RejectLog>>>,
    /// Values kept by `set-variables` steps.
    variables: Arc<Mutex<Vec<(String, String)>>>,
    /// Rows kept by `to-result` steps.
    result: Arc<Mutex<Option<crate::flow::ResultRows>>>,
    /// The output whose rows are kept in memory (`RunOptions::capture`).
    capture: Option<Arc<crate::runner::Capture>>,
    bounded_capture: Option<Arc<crate::runner::BoundedCapture>>,
    breakpoint: Option<Arc<crate::debug::Breakpoint>>,
    quality_review: Option<Arc<crate::reliability::QualityReview>>,
    reference_trace: Arc<crate::reference::ReferenceTrace>,
    pipeline: String,
}

/// What a run is watched and steered with from outside.
#[derive(Default)]
pub(crate) struct Watch {
    pub profile_steps: bool,
    pub progress: Option<Arc<crate::runner::Progress>>,
    pub cancel: Option<Arc<AtomicBool>>,
    pub reject_file: Option<std::path::PathBuf>,
    pub fail_on_rejected: bool,
    pub capture: Option<Arc<crate::runner::Capture>>,
    pub bounded_capture: Option<Arc<crate::runner::BoundedCapture>>,
    pub breakpoint: Option<Arc<crate::debug::Breakpoint>>,
    pub quality_review: Option<Arc<crate::reliability::QualityReview>>,
    pub reference_trace: Option<Arc<crate::reference::ReferenceTrace>>,
}

use crate::runner::CANCELLED;

impl Shared {
    fn check(&self) -> Result<(), Fail> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            return Err(Fail::Real(CANCELLED.into()));
        }
        if self.stop.load(Ordering::Relaxed) {
            Err(Fail::Gone)
        } else {
            Ok(())
        }
    }

    /// Publishes counts so far (after a batch).
    fn report(&self, rep: &StepReport) {
        if let Some(p) = &self.progress {
            p.set(rep);
        }
    }

    fn reject(&self, step: &str, r: Rejected) {
        self.reject_with_row(step, r, None);
    }

    fn reject_with_row(&self, step: &str, r: Rejected, typed: Option<(&Schema, &Row)>) {
        if let Some(log) = &self.reject_log {
            log.lock().expect("not poisoned").write(step, &r, typed);
        }
        let mut v = self.rejects.lock().expect("not poisoned");
        if v.len() < KEEP_REJECTS {
            v.push(r);
        }
    }
}

struct Target {
    tx: SyncSender<Msg>,
    buf: Vec<Row>,
    side: u8,
}

impl Target {
    fn push(&mut self, row: Row) -> Result<(), Fail> {
        self.buf.push(row);
        if self.buf.len() >= BATCH {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Fail> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let rows = std::mem::replace(&mut self.buf, Vec::with_capacity(BATCH));
        self.tx
            .send(Msg::Rows(self.side, rows))
            .map_err(|_| Fail::Gone)
    }

    fn end(mut self) -> Result<(), Fail> {
        self.flush()?;
        self.tx.send(Msg::End(self.side)).map_err(|_| Fail::Gone)
    }
}

fn to_all(targets: &mut [Target], row: Row) -> Result<(), Fail> {
    if let Some((last, rest)) = targets.split_last_mut() {
        for t in rest {
            t.push(row.clone())?;
        }
        last.push(row)?;
    }
    Ok(())
}

/// Where a step's rows go.
#[derive(Default)]
struct Outs {
    rows: Vec<Target>,
    falses: Vec<Target>,
    errors: Vec<Target>,
    distribute: bool,
    turn: usize,
    /// A switch step: picks one of `rows` by a column's value.
    switch: Option<Router>,
}

struct Router {
    switch: crate::transform::Switch,
    /// Target step, index in `rows`.
    targets: Vec<(String, usize)>,
    default: Option<usize>,
}

impl Outs {
    fn send(&mut self, row: Row) -> Result<(), Fail> {
        if let Some(r) = &self.switch {
            let to = match r.switch.route(&row) {
                Some(name) => r.targets.iter().find(|(t, _)| t == name).map(|(_, i)| *i),
                None => r.default,
            };
            return match to {
                Some(i) => self.rows[i].push(row),
                // Left out by the switch step already.
                None => Ok(()),
            };
        }
        if self.distribute && !self.rows.is_empty() {
            let i = self.turn % self.rows.len();
            self.turn += 1;
            self.rows[i].push(row)
        } else {
            to_all(&mut self.rows, row)
        }
    }

    fn send_error(
        &mut self,
        mut values: Vec<Value>,
        width: usize,
        row: u64,
        step: &str,
        column: Option<String>,
        reason: String,
    ) -> Result<(), Fail> {
        values.resize(width, Value::Null);
        values.push(Value::Text(step.to_string()));
        values.push(column.map_or(Value::Null, Value::Text));
        values.push(Value::Text(reason));
        to_all(&mut self.errors, Row { row, values })
    }

    fn end(self) -> Result<(), Fail> {
        for t in self.rows.into_iter().chain(self.falses).chain(self.errors) {
            t.end()?;
        }
        Ok(())
    }
}

/// The queue in front of a segment. Rows of both inputs of a join come
/// through the same queue, in the order they are sent, so the step never
/// waits for one input while the other is stuck: no deadlock.
struct Inbox {
    rx: Receiver<Msg>,
    /// Hops still sending, per input.
    open: [usize; 2],
}

enum Event {
    Rows(u8, Vec<Row>),
    /// Every hop into the second input ended.
    SecondDone,
}

impl Inbox {
    fn next(&mut self) -> Result<Option<Event>, Fail> {
        while self.open[0] + self.open[1] > 0 {
            match self.rx.recv() {
                Ok(Msg::Rows(side, v)) => return Ok(Some(Event::Rows(side, v))),
                Ok(Msg::End(side)) => {
                    let n = &mut self.open[side as usize];
                    *n -= 1;
                    if side == 1 && *n == 0 {
                        return Ok(Some(Event::SecondDone));
                    }
                }
                Err(_) => return Err(Fail::Gone),
            }
        }
        Ok(None)
    }
}

/// An output written but not yet committed.
enum Pending {
    File(OutputFile),
    /// One step's numbered files.
    Files(Vec<OutputFile>),
    Rename {
        temp: PathBuf,
        target: PathBuf,
    },
    Db(DbWriter),
    /// A transform's changes (a dimension table).
    Step(Box<dyn crate::transform::Commit + Send>),
}

impl Pending {
    fn commit(self) -> Result<(), String> {
        match self {
            Pending::File(f) => {
                let target = f.target().to_path_buf();
                f.commit().map_err(|e| format!("{}: {e}", target.display()))
            }
            Pending::Files(files) => files.into_iter().try_for_each(|f| {
                let target = f.target().to_path_buf();
                f.commit().map_err(|e| format!("{}: {e}", target.display()))
            }),
            Pending::Rename { temp, target } => {
                std::fs::rename(&temp, &target).map_err(|e| format!("{}: {e}", target.display()))
            }
            Pending::Db(w) => w.commit().map(|_| ()),
            Pending::Step(c) => c.commit(),
        }
    }

    fn abort(self) {
        match self {
            Pending::File(f) => drop(f),
            Pending::Files(f) => drop(f),
            Pending::Rename { temp, .. } => {
                let _ = std::fs::remove_file(temp);
            }
            Pending::Db(w) => w.abort(),
            Pending::Step(c) => drop(c),
        }
    }
}

/// Each step's counts (in segment order) and the output to commit.
/// Outputs and steps with work to commit, by step name.
type Pendings = Vec<(String, Pending)>;

type Done = Result<(Vec<StepReport>, Pendings), (Vec<StepReport>, Fail)>;

/// Accumulate wall time only around the step's own processing call. Waiting
/// for another step, routing rows and running downstream steps are excluded.
fn timed<T>(total: &mut Option<u64>, f: impl FnOnce() -> T) -> T {
    if let Some(ns) = total {
        let start = Instant::now();
        let result = f();
        *ns = ns.saturating_add(start.elapsed().as_nanos().min(u64::MAX as u128) as u64);
        result
    } else {
        f()
    }
}

/// Runs a built graph and commits its outputs.
pub(crate) fn execute(mut built: Built, pipeline: &str, watch: Watch) -> Result<RunResult, String> {
    let started = Instant::now();
    built.shared.profile_steps = watch.profile_steps;
    built.shared.progress = watch.progress;
    built.shared.cancel = watch.cancel;
    built.shared.capture = watch.capture;
    built.shared.bounded_capture = watch.bounded_capture;
    built.shared.breakpoint = watch.breakpoint;
    built.shared.quality_review = watch.quality_review;
    built.shared.reference_trace = Arc::new(watch.reference_trace.unwrap_or_default().fork());
    built.shared.pipeline = pipeline.into();
    let durable_rejects = built
        .shared
        .capture
        .as_ref()
        .is_some_and(|capture| !capture.durable_outputs.is_empty());
    built.shared.reject_log = watch.reject_file.map(|path| {
        Arc::new(Mutex::new(RejectLog {
            journal_path: durable_rejects.then(|| path.with_file_name("rejects.jsonl")),
            path,
            out: None,
            journal: None,
            next_id: 0,
            failed: false,
        }))
    });
    let plan = built.plan.clone();
    let n = plan.steps.len();
    let incoming = |i: usize| -> Vec<usize> {
        (0..plan.links.len())
            .filter(|&k| plan.links[k].to == plan.steps[i].name)
            .collect()
    };
    let outgoing = |i: usize| -> Vec<usize> {
        (0..plan.links.len())
            .filter(|&k| plan.links[k].from == plan.steps[i].name)
            .collect()
    };
    // A step joins the segment of the step before it when that is its only
    // way in and the step before has no other way out.
    let fused = |j: usize| -> bool {
        let s = &plan.steps[j];
        if s.kind.is_input() {
            return false;
        }
        let ins = incoming(j);
        let [k] = ins[..] else { return false };
        let link = &plan.links[k];
        let from = plan.index(&link.from);
        matches!(link.when, Route::Rows | Route::True)
            && outgoing(from).len() == 1
            && !matches!(plan.steps[from].kind, StepKind::Switch { .. })
    };
    // One queue in front of every segment that does not start at an input.
    let mut senders: Vec<Option<SyncSender<Msg>>> = (0..n).map(|_| None).collect();
    let mut inboxes: Vec<Option<Inbox>> = (0..n).map(|_| None).collect();
    for i in 0..n {
        if plan.steps[i].kind.is_input() || fused(i) {
            continue;
        }
        let (tx, rx) = sync_channel(QUEUE);
        senders[i] = Some(tx);
        let ins = incoming(i);
        let second = ins
            .iter()
            .filter(|&&k| Some(plan.links[k].from.as_str()) == plan.steps[i].kind.second_input())
            .count();
        inboxes[i] = Some(Inbox {
            rx,
            open: [ins.len() - second, second],
        });
    }

    let mut handles: Vec<JoinHandle<Done>> = Vec::new();
    #[allow(clippy::needless_range_loop)] // several vectors share the index
    for start in 0..n {
        let s = &plan.steps[start];
        if fused(start) {
            continue;
        }
        // Follow the run of steps that share this thread.
        let mut units = Vec::new();
        let mut cur = start;
        if !s.kind.is_input() && !s.kind.is_output() {
            units.push(cur);
        }
        let tail_out = loop {
            if plan.steps[cur].kind.is_output() {
                break Some(cur);
            }
            let outs = outgoing(cur);
            if let [k] = outs[..] {
                let j = plan.index(&plan.links[k].to);
                if fused(j) {
                    cur = j;
                    if !plan.steps[j].kind.is_output() {
                        units.push(j);
                    }
                    continue;
                }
            }
            break None;
        };
        let tail = match tail_out {
            Some(o) => {
                let step = plan.steps[o].clone();
                let endpoint = plan
                    .outputs
                    .iter()
                    .find(|(name, _)| *name == step.name)
                    .map(|(_, e)| e.clone())
                    .expect("listed");
                let shares_table = shares_table(&plan.steps, &step);
                Tail::Output(OutputSpec {
                    shares_table,
                    step,
                    endpoint,
                    schema: built.inputs[o].clone(),
                    pipeline: pipeline.to_string(),
                })
            }
            None => {
                let mut o = Outs {
                    distribute: plan.distribute.contains(&plan.steps[cur].name),
                    ..Outs::default()
                };
                let mut names: Vec<String> = Vec::new();
                for k in outgoing(cur) {
                    let h = &plan.links[k];
                    let to = plan.index(&h.to);
                    let second = plan.steps[to].kind.second_input() == Some(h.from.as_str());
                    let target = Target {
                        tx: senders[to].clone().expect("starts a segment"),
                        buf: Vec::with_capacity(BATCH),
                        side: u8::from(second),
                    };
                    match h.when {
                        Route::Rows | Route::True => {
                            names.push(h.to.clone());
                            o.rows.push(target)
                        }
                        Route::False => o.falses.push(target),
                        Route::Error => o.errors.push(target),
                    }
                }
                if let StepKind::Switch {
                    column,
                    cases,
                    default,
                    contains,
                } = &plan.steps[cur].kind
                {
                    let mut switch = crate::transform::Switch::new(
                        column.clone(),
                        cases.clone(),
                        default.is_some(),
                        *contains,
                    );
                    switch
                        .output_schema(&built.inputs[cur])
                        .map_err(|e| e.message)?;
                    let index = |n: &str| names.iter().position(|t| t == n);
                    o.switch = Some(Router {
                        targets: cases
                            .iter()
                            .filter_map(|(_, t)| Some((t.clone(), index(t)?)))
                            .collect(),
                        default: default.as_deref().and_then(index),
                        switch,
                    });
                }
                Tail::Outs(o)
            }
        };
        let seg = Segment {
            units: units
                .iter()
                .map(|&u| {
                    let mut transform = built.transforms[u].take();
                    if let Some(t) = &mut transform {
                        t.set_control(built.shared.stop.clone(), built.shared.cancel.clone());
                        t.set_reference_trace(Arc::new(
                            built.shared.reference_trace.child(&plan.steps[u].name),
                        ));
                        if let Some(review) = &built.shared.quality_review {
                            t.set_quality_review(&plan.steps[u].name, review.clone());
                        }
                    }
                    Unit {
                        step: plan.steps[u].clone(),
                        t: transform,
                        width: built.inputs[u].fields.len(),
                        input_schema: built.inputs[u].clone(),
                        rep: step_report(&plan.steps[u]),
                    }
                })
                .collect(),
            tail,
            shared: built.shared.clone(),
        };
        if s.kind.is_input() {
            let t = built.threads[start].take().expect("opened");
            let _ = t.go.send(seg);
            handles.push(t.handle);
        } else {
            let mut inbox = inboxes[start].take().expect("has a queue");
            handles.push(thread::spawn(move || -> Done {
                let (reports, result) = run_segment(seg, |seg, sink| {
                    match inbox.next()? {
                        None => return Ok(false),
                        Some(Event::Rows(0, batch)) => {
                            for row in batch {
                                seg.push(row, sink)?;
                            }
                        }
                        Some(Event::Rows(_, batch)) => {
                            for row in batch {
                                seg.push_second(row)?;
                            }
                        }
                        Some(Event::SecondDone) => seg.second_done(sink)?,
                    }
                    Ok(true)
                });
                match result {
                    Ok(p) => Ok((reports, p)),
                    Err(f) => Err((reports, f)),
                }
            }));
        }
    }
    drop(senders);

    let mut reports: Vec<StepReport> = Vec::with_capacity(n);
    let mut pending = Vec::new();
    let mut failure: Option<String> = None;
    let mut stopped = false;
    for h in handles {
        match h.join() {
            Ok(Ok((reps, p))) => {
                reps.iter().for_each(|r| built.shared.report(r));
                pending.extend(p);
                reports.extend(reps);
            }
            Ok(Err((reps, f))) => {
                reps.iter().for_each(|r| built.shared.report(r));
                built.shared.stop.store(true, Ordering::Relaxed);
                reports.extend(reps);
                match f {
                    Fail::Real(e) => {
                        failure.get_or_insert(e);
                    }
                    Fail::Gone => stopped = true,
                }
            }
            Err(_) => {
                built.shared.stop.store(true, Ordering::Relaxed);
                failure.get_or_insert_with(|| "a step crashed".to_string());
            }
        }
    }
    if let Some(log) = &built.shared.reject_log
        && let Err(error) = log.lock().expect("not poisoned").finish()
    {
        failure.get_or_insert(error);
    }
    // A cancel that came after the last batch still writes nothing.
    if failure.is_none()
        && built
            .shared
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    {
        failure = Some(CANCELLED.into());
    }
    if failure.is_none() && watch.fail_on_rejected {
        let rejected: u64 = reports.iter().map(|r| r.rejected + r.to_error).sum();
        if rejected > 0 {
            if let Some(progress) = &built.shared.progress {
                progress.mark_data_failure();
            }
            failure = Some(format!(
                "{rejected} rejected or error-routed rows; outputs were rolled back"
            ));
        }
    }
    if failure.is_none() {
        for r in &reports {
            if let StepKind::DbOutput { min_rows, .. } | StepKind::CsvOutput { min_rows, .. } =
                &plan.steps[plan.index(&r.name)].kind
                && r.rows_out < *min_rows
            {
                if let Some(progress) = &built.shared.progress {
                    progress.mark_data_failure();
                }
                failure = Some(crate::db_step::minimum_rows_error(
                    &r.name, r.rows_out, *min_rows,
                ));
                break;
            }
        }
    }
    let note = |name: &str, state: crate::runner::OutputState| {
        if let Some(p) = &built.shared.progress {
            p.set_output(name, state);
        }
    };
    use crate::runner::OutputState::{RolledBack, Written};
    if failure.is_some() || stopped {
        for (name, p) in pending {
            note(&name, RolledBack);
            p.abort();
        }
        return Err(failure.unwrap_or_else(|| "a step stopped; nothing was written".into()));
    }
    // Commit in plan order, after every database output has done all but
    // its COMMIT (a missing table or a duplicate key then stops the run
    // before anything is written).
    pending.sort_by_key(|(name, _)| plan.index(name));
    // (Outputs into one SQLite file wait for each other: one writer.)
    let mut unready = None;
    for i in 0..pending.len() {
        let shared = pending[..i].iter().any(|(_, q)| match (q, &pending[i].1) {
            (Pending::Db(a), Pending::Db(b)) => a.shares_writer_with(b),
            _ => false,
        });
        if let (Pending::Db(w), false) = (&mut pending[i].1, shared)
            && w.prepare().is_err()
        {
            unready = Some(i);
            break;
        }
    }
    if let Some(i) = unready {
        let (name, p) = pending.remove(i);
        let e = match p {
            Pending::Db(w) => w.failure(),
            _ => unreachable!("only database outputs prepare"),
        };
        note(&name, RolledBack);
        for (n, rest) in pending {
            note(&n, RolledBack);
            rest.abort();
        }
        return Err(format!("output `{name}`: {e} (nothing was written)"));
    }
    let mut committed: Vec<String> = Vec::new();
    let mut it = pending.into_iter();
    while let Some((name, p)) = it.next() {
        if let Err(e) = p.commit() {
            note(&name, RolledBack);
            for (n, rest) in it {
                note(&n, RolledBack);
                rest.abort();
            }
            let done = if committed.is_empty() {
                String::new()
            } else {
                format!(
                    " (already written: {}; the checkpoints were not saved, so running \
                     again reads the same rows: an upsert or insert-new output takes them \
                     again without adding them twice)",
                    committed.join(", ")
                )
            };
            return Err(format!("output `{name}`: {e}{done}"));
        }
        note(&name, Written);
        committed.push(name);
    }
    reports.sort_by_key(|r| plan.index(&r.name));

    let mut report = RunReport {
        elapsed: started.elapsed(),
        ..RunReport::default()
    };
    for (s, r) in plan.steps.iter().zip(&reports) {
        if s.kind.is_input() {
            report.read += r.rows_in;
        }
        if s.kind.is_output() {
            report.written += r.rows_out;
        }
        report.skipped += r.skipped;
        report.rejected += r.rejected;
    }
    report.rejects = std::mem::take(&mut *built.shared.rejects.lock().expect("not poisoned"));
    if let [(name, _)] = &plan.outputs[..] {
        report.schema = built.inputs[plan.index(name)].clone();
    }
    for warning in plan
        .checkpoints
        .iter()
        .filter_map(|p| p.shared_key_warning())
    {
        eprintln!("warning: {warning}");
    }
    let checkpoints = plan
        .checkpoints
        .iter()
        .filter_map(|p| p.next().map(|m| (p.step.clone(), m)))
        .collect();
    Ok(RunResult {
        references: built.shared.reference_trace.snapshot(),
        inputs: plan.inputs.clone(),
        outputs: plan.outputs.clone(),
        report,
        steps: reports,
        checkpoints,
        variables: std::mem::take(&mut *built.shared.variables.lock().expect("not poisoned")),
        rows: built.shared.result.lock().expect("not poisoned").take(),
    })
}

/// Whether another step of the pipeline may write the table `output` loads:
/// a second `db-output` into it, or a child run by `run-each`.
fn shares_table(steps: &[StepDef], output: &StepDef) -> bool {
    let table = |s: &StepDef| match &s.kind {
        // Schema and quoting aside: a wrong "yes" only skips the lock.
        StepKind::DbOutput { table, .. } => table
            .rsplit('.')
            .next()
            .map(|t| t.trim_matches(['"', '`']).to_lowercase()),
        _ => None,
    };
    let mine = table(output);
    mine.is_some()
        && (steps.iter().filter(|s| table(s) == mine).count() > 1
            || steps.iter().any(|s| matches!(s.kind, StepKind::RunEach(_))))
}

#[cfg(test)]
#[path = "../tests/unit/graph_reject_log_tests.rs"]
mod reject_log_tests;
