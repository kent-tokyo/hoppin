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
}

use crate::runner::CANCELLED;

/// Rejected rows as CSV (UTF-8 with BOM, for spreadsheets): `step`, `file`,
/// `row`, `column`, `reason`, then the row's values. Created at the first
/// rejected row.
struct RejectLog {
    path: std::path::PathBuf,
    out: Option<std::io::BufWriter<std::fs::File>>,
    journal_path: Option<std::path::PathBuf>,
    journal: Option<std::io::BufWriter<std::fs::File>>,
    next_id: u64,
    failed: bool,
}

impl RejectLog {
    fn write(&mut self, step: &str, r: &Rejected, typed: Option<(&Schema, &Row)>) {
        use std::io::Write;
        if self.failed {
            return;
        }
        if self.out.is_none() {
            let opened = std::fs::File::create(&self.path).map(std::io::BufWriter::new);
            match opened {
                Ok(mut w) => {
                    if w.write_all(b"\xEF\xBB\xBFstep,file,row,column,reason,values\r\n")
                        .is_err()
                    {
                        self.failed = true;
                        return;
                    }
                    self.out = Some(w);
                }
                Err(_) => {
                    self.failed = true;
                    return;
                }
            }
        }
        let mut fields: Vec<String> = vec![
            step.to_string(),
            r.location.file.clone().unwrap_or_default(),
            r.location.row.map(|x| x.to_string()).unwrap_or_default(),
            r.location.column.clone().unwrap_or_default(),
            r.reason.clone(),
        ];
        fields.extend(r.raw.iter().cloned());
        let line = fields
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",");
        let w = self.out.as_mut().expect("opened above");
        if write!(w, "{line}\r\n").is_err() {
            self.failed = true;
        }
        if let Some(path) = &self.journal_path {
            if self.journal.is_none() {
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                {
                    Ok(file) => self.journal = Some(std::io::BufWriter::new(file)),
                    Err(_) => {
                        self.failed = true;
                        return;
                    }
                }
            }
            self.next_id += 1;
            let (schema, row) = match typed {
                Some((schema, row)) => {
                    let mut bytes = Vec::new();
                    crate::spill::encode(row, &mut bytes);
                    (
                        Some(schema),
                        Some(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                    )
                }
                None => (None, None),
            };
            let record = serde_json::json!({"id": self.next_id, "step": step, "rejected": r, "schema": schema, "row": row});
            if serde_json::to_writer(self.journal.as_mut().expect("open"), &record).is_err()
                || writeln!(self.journal.as_mut().expect("open")).is_err()
            {
                self.failed = true;
            }
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        use std::io::Write;
        if let Some(w) = self.out.as_mut()
            && w.flush().and_then(|()| w.get_ref().sync_all()).is_err()
        {
            self.failed = true;
        }
        if let Some(w) = self.journal.as_mut()
            && w.flush().and_then(|()| w.get_ref().sync_all()).is_err()
        {
            self.failed = true;
        }
        if self.failed {
            return Err(format!(
                "cannot write rejected rows to {}",
                self.path.display()
            ));
        }
        Ok(())
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod reject_log_tests {
    use super::*;

    #[test]
    fn reject_log_reports_unwritable_destination() {
        let mut log = RejectLog {
            path: std::env::temp_dir(),
            out: None,
            journal_path: None,
            journal: None,
            next_id: 0,
            failed: false,
        };
        log.write(
            "validation",
            &Rejected {
                location: Default::default(),
                reason: "invalid value".into(),
                raw: vec!["bad".into()],
            },
            None,
        );
        assert!(log.finish().is_err());
    }
}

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

/// An input step's thread: opened (to learn its columns), waiting for the
/// rest of its segment.
struct InputThread {
    go: SyncSender<Segment>,
    handle: JoinHandle<Done>,
}

/// A checked graph, inputs open.
pub(crate) struct Built {
    plan: Plan,
    /// Columns each step receives (for an input: the columns it reads).
    inputs: Vec<Schema>,
    transforms: Vec<Option<Box<dyn Transform + Send>>>,
    threads: Vec<Option<InputThread>>,
    shared: Shared,
}

impl Built {
    pub(crate) fn input_schema(&self, name: &str) -> Option<&Schema> {
        self.plan
            .steps
            .iter()
            .position(|s| s.name == name)
            .map(|i| &self.inputs[i])
    }
    pub(crate) fn into_plan(mut self) -> Plan {
        self.stop_inputs();
        self.plan.clone()
    }

    fn stop_inputs(&mut self) {
        for t in self.threads.iter_mut().filter_map(Option::take) {
            drop(t.go);
            let _ = t.handle.join();
        }
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        self.stop_inputs();
    }
}

fn step_report(s: &StepDef) -> StepReport {
    StepReport {
        name: s.name.clone(),
        kind: s.kind.type_name(),
        ..StepReport::default()
    }
}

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

/// A transform step run inside a segment.
struct Unit {
    step: StepDef,
    t: Option<Box<dyn Transform + Send>>,
    /// Columns the step receives (for error rows).
    width: usize,
    input_schema: Schema,
    rep: StepReport,
}

/// An output at the end of a segment, opened on the segment's thread.
struct OutputSpec {
    step: StepDef,
    endpoint: Endpoint,
    schema: Schema,
    pipeline: String,
}

// One per segment, made once per run: the size does not matter.
#[allow(clippy::large_enum_variant)]
enum Tail {
    Outs(Outs),
    Output(OutputSpec),
}

/// Steps that run on one thread: rows from an input or a queue, through a
/// run of transforms with one way in and one way out each, to the next
/// steps' queues or to an output. A plain chain is one segment, so it
/// pays nothing for the graph.
struct Segment {
    units: Vec<Unit>,
    tail: Tail,
    shared: Shared,
}

/// Where a segment's rows end up.
enum Sink {
    Outs(Outs),
    File {
        sink: Box<dyn FileOut>,
        rep: StepReport,
        step: String,
    },
    Db {
        w: Option<DbWriter>,
        rep: StepReport,
    },
}

impl Sink {
    fn has_false(&self) -> bool {
        matches!(self, Sink::Outs(o) if !o.falses.is_empty())
    }

    fn deliver(&mut self, row: Row, shared: &Shared) -> Result<(), Fail> {
        match self {
            Sink::Outs(o) => o.send(row),
            Sink::File { sink, rep, step } => {
                rep.rows_in += 1;
                match timed(&mut rep.processing_ns, || sink.write(&row))? {
                    None => rep.rows_out += 1,
                    Some(reason) => {
                        rep.rejected += 1;
                        shared.reject(
                            step,
                            Rejected {
                                location: Location::file(step.as_str()).with_row(row.row),
                                reason,
                                raw: row.values.iter().map(ToString::to_string).collect(),
                            },
                        );
                    }
                }
                Ok(())
            }
            Sink::Db { w, rep } => {
                rep.rows_in += 1;
                let writer = w.as_mut().expect("open until the end");
                if timed(&mut rep.processing_ns, || writer.write(row)).is_err() {
                    let failed = w.take().expect("open");
                    return Err(Fail::Real(failed.failure()));
                }
                rep.rows_out += 1;
                Ok(())
            }
        }
    }
}

impl Segment {
    /// Runs one row through the transforms and on to the sink.
    fn push(&mut self, row: Row, sink: &mut Sink) -> Result<(), Fail> {
        push_through(&mut self.units, &self.shared, row, sink)
    }

    /// A row for the second input of the first step (a join or lookup).
    fn push_second(&mut self, row: Row) -> Result<(), Fail> {
        let u = &mut self.units[0];
        u.rep.rows_in += 1;
        timed(&mut u.rep.processing_ns, || {
            u.t.as_mut().expect("a join or lookup").apply_second(row)
        })?;
        Ok(())
    }

    /// The second input of the first step ended: the rows it held back go
    /// on through the steps after it.
    fn second_done(&mut self, sink: &mut Sink) -> Result<(), Fail> {
        let (head, tail) = self.units.split_at_mut(1);
        let u = &mut head[0];
        let t = u.t.as_mut().expect("a join or lookup");
        let mut rows = timed(&mut u.rep.processing_ns, || t.second_done())?;
        while let Some(row) = timed(&mut u.rep.processing_ns, || rows.next()) {
            u.rep.rows_out += 1;
            push_through(tail, &self.shared, row?, sink)?;
            self.shared.check()?;
        }
        Ok(())
    }

    /// After the last row: the rows sorts and aggregates held back, each
    /// through the steps after it.
    fn drain(&mut self, sink: &mut Sink) -> Result<(), Fail> {
        for k in 0..self.units.len() {
            let (head, tail) = self.units.split_at_mut(k + 1);
            let u = &mut head[k];
            let Some(t) = u.t.as_mut() else { continue };
            let mut rows = timed(&mut u.rep.processing_ns, || t.finish())?;
            while let Some(row) = timed(&mut u.rep.processing_ns, || rows.next()) {
                u.rep.rows_out += 1;
                push_through(tail, &self.shared, row?, sink)?;
                self.shared.check()?;
            }
        }
        Ok(())
    }

    /// Opens the tail: the next steps' queues or the output.
    fn open(&mut self) -> Result<Sink, Fail> {
        let tail = std::mem::replace(&mut self.tail, Tail::Outs(Outs::default()));
        let spec = match tail {
            Tail::Outs(o) => return Ok(Sink::Outs(o)),
            Tail::Output(spec) => spec,
        };
        let step = &spec.step;
        let real = |e: String| Fail::Real(format!("step `{}`: {e}", step.name));
        let rep = step_report(step);
        if let Some(c) = &self.shared.bounded_capture
            && c.step == step.name
        {
            let mut sink: Box<dyn FileOut> = Box::new(BoundedOut(c.clone()));
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let Some(c) = &self.shared.capture
            && (c.step == step.name || c.durable_outputs.contains_key(&step.name))
        {
            let path = c
                .durable_outputs
                .get(&step.name)
                .or(c.durable_path.as_ref());
            let mut sink: Box<dyn FileOut> = if let Some(path) = path {
                let writer = crate::spill::DurableRowsWriter::create(path, &spec.schema)
                    .map_err(|error| real(format!("cannot create {}: {error}", path.display())))?;
                Box::new(DurableOut {
                    capture: c.clone(),
                    writer: Some(writer),
                })
            } else {
                Box::new(MemOut(c.clone(), Vec::new()))
            };
            sink.begin(&spec.schema)?;
            return Ok(Sink::File {
                sink,
                rep,
                step: step.name.clone(),
            });
        }
        if let StepKind::DbOutput {
            url,
            table,
            truncate,
            min_rows,
            work_table,
            mode,
            keys,
            update,
            stage,
            stage_url,
        } = &step.kind
        {
            let how = crate::db_step::Write {
                truncate: *truncate,
                min_rows: *min_rows,
                work_table: work_table.clone(),
                mode: *mode,
                keys: keys.clone(),
                update: update.clone(),
                skip_unchanged: false,
                stage: stage.clone(),
                stage_url: stage_url.clone(),
            };
            let mut w = DbWriter::start(url, table, how, &spec.pipeline);
            if w.begin(&spec.schema).is_err() {
                return Err(real(w.failure()));
            }
            return Ok(Sink::Db { w: Some(w), rep });
        }
        let path = spec.endpoint.path().expect("a file output").to_path_buf();
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)
                .map_err(|e| real(format!("cannot create {}: {e}", dir.display())))?;
        }
        let werr = |e: String| real(format!("{}: {e}", path.display()));
        let mut sink: Box<dyn FileOut> = match &step.kind {
            StepKind::CsvOutput {
                quote_all,
                header,
                footer,
                line_ending,
                ending_line,
                enclosure,
                trim_columns,
                null_tokens,
                hop_compat,
                hop_enclosure_fix_disabled,
                validate_csv,
                null_token,
                encoding: enc,
                delimiter: del,
                ..
            } => {
                let options = ConvertOptions {
                    quote_all: *quote_all,
                    line_ending: line_ending.as_ref().map(|ending| {
                        if ending == "native" {
                            if cfg!(windows) {
                                "crlf".to_string()
                            } else {
                                "lf".to_string()
                            }
                        } else {
                            ending.clone()
                        }
                    }),
                    quote: crate::definition::csv_enclosure(enclosure.as_deref())
                        .map_err(|e| real(format!("step `{}`: {e}", step.name)))?,
                    null_token: null_token.clone(),
                    encoding: encoding(enc, step).map_err(Fail::Real)?,
                    delimiter: if *hop_compat && del.as_deref() == Some("") {
                        0
                    } else {
                        delimiter(del, step).map_err(Fail::Real)?
                    },
                    ..ConvertOptions::default()
                };
                if *hop_compat
                    && matches!(
                        options.encoding,
                        TextEncoding::Utf16Le | TextEncoding::Utf16Be
                    )
                {
                    return Err(real(format!(
                        "step `{}`: Hop UTF-16 output BOM handling is not supported",
                        step.name
                    )));
                }
                if !hop_compat && (*validate_csv || *hop_enclosure_fix_disabled) {
                    return Err(real(format!(
                        "step `{}`: validate-csv and hop-enclosure-fix-disabled require hop-compat",
                        step.name
                    )));
                }
                if (options.quote != 0 && options.quote == options.delimiter)
                    || options.quote == b'\n'
                    || options.quote == b'\r'
                {
                    return Err(real(format!(
                        "step `{}`: enclosure conflicts with delimiter or newline",
                        step.name
                    )));
                }
                if options.quote == 0 && *quote_all && !hop_compat {
                    return Err(real(format!(
                        "step `{}`: quote-all requires an enclosure",
                        step.name
                    )));
                }
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                let mut sink = CsvSink::new(CsvTarget::new(file), &options, path.to_string_lossy())
                    .with_footer(*footer)
                    .with_trailer(ending_line.clone())
                    .with_trim_columns(trim_columns.clone())
                    .with_null_tokens(null_tokens.clone())
                    .with_hop_format(*hop_compat, *hop_enclosure_fix_disabled, *validate_csv);
                if !header {
                    sink = sink.without_header();
                }
                Box::new(CsvOut(Some(sink)))
            }
            StepKind::ExcelOutput { .. } => Box::new(XlsxOut {
                sink: XlsxSink::create(temp_name(&path)).map_err(|e| werr(e.message))?,
                temp: temp_name(&path),
                target: path.clone(),
                done: false,
                temp_owned: true,
            }),
            StepKind::JsonOutput { format, .. } => {
                let format = crate::json::JsonFormat::parse(format.as_deref())
                    .map_err(real)?
                    .unwrap_or(crate::json::JsonFormat::Lines);
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                Box::new(JsonOut(crate::json::JsonWriter::new(file, format)))
            }
            StepKind::JsonGroupFile {
                config,
                key_elements,
                newline,
                create_empty,
                ..
            } => Box::new(JsonGroupFileOut(
                crate::json_group::JsonFile::new(
                    path.clone(),
                    config.as_ref().clone(),
                    key_elements.clone(),
                    *newline,
                    *create_empty,
                )
                .map_err(real)?,
            )),
            StepKind::XmlOutput {
                template,
                compact,
                empty_elements,
                ..
            } => {
                let template = crate::xml_out::Template::parse(template)
                    .map_err(|e| real(format!("`template`: {e}")))?;
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                Box::new(XmlOut(
                    crate::xml_out::XmlWriter::new(file, template, *compact, *empty_elements),
                    step.name.clone(),
                ))
            }
            StepKind::ParquetOutput { compression, .. } => {
                let compression = crate::parquet::ParquetCompression::parse(compression.as_deref())
                    .map_err(real)?;
                let file = OutputFile::create(&path).map_err(|e| werr(e.to_string()))?;
                Box::new(ParquetOut(crate::parquet::ParquetWriter::new(
                    file,
                    compression,
                )))
            }
            _ => unreachable!("only outputs"),
        };
        sink.begin(&spec.schema)?;
        Ok(Sink::File {
            sink,
            rep,
            step: step.name.clone(),
        })
    }

    /// Ends the rows: queues get `End`, an output is finished (not yet
    /// committed).
    fn close(sink: Sink) -> Result<(Option<StepReport>, Option<Pending>), Fail> {
        match sink {
            Sink::Outs(o) => {
                o.end()?;
                Ok((None, None))
            }
            Sink::File {
                mut sink, mut rep, ..
            } => {
                timed(&mut rep.processing_ns, || sink.finish())?;
                Ok((Some(rep), sink.pending()))
            }
            Sink::Db { w, rep } => Ok((Some(rep), w.map(Pending::Db))),
        }
    }

    /// Counts so far, for a run watched live.
    fn publish(&self, sink: &Sink) {
        if self.shared.progress.is_none() {
            return;
        }
        for u in &self.units {
            self.shared.report(&u.rep);
        }
        match sink {
            Sink::File { rep, .. } | Sink::Db { rep, .. } => self.shared.report(rep),
            Sink::Outs(_) => {}
        }
    }

    fn reports(self, sink_rep: Option<StepReport>) -> Vec<StepReport> {
        self.units
            .into_iter()
            .map(|u| u.rep)
            .chain(sink_rep)
            .collect()
    }
}

/// Runs one row through `units` and on to the sink.
fn push_through(
    units: &mut [Unit],
    shared: &Shared,
    mut row: Row,
    sink: &mut Sink,
) -> Result<(), Fail> {
    let n = units.len();
    for k in 0..n {
        let (head, rest) = units.split_at_mut(k + 1);
        let u = &mut head[k];
        if let Some(breakpoint) = &shared.breakpoint
            && breakpoint.step() == u.step.name
        {
            breakpoint
                .observe(&row, shared.cancel.as_deref(), &shared.stop)
                .map_err(Fail::Real)?;
        }
        u.rep.rows_in += 1;
        let Some(t) = u.t.as_mut() else {
            u.rep.rows_out += 1;
            continue;
        };
        let last = k + 1 == n;
        let original = (last && sink.has_false()).then(|| row.clone());
        // A transform can modify fields before it rejects a later field.  The
        // replay record must match the schema at the transform's input.
        let replay_input = shared.reject_log.as_ref().map(|_| row.clone());
        match timed(&mut u.rep.processing_ns, || t.apply(row))? {
            Outcome::Keep(r) => {
                u.rep.rows_out += 1;
                row = r;
            }
            Outcome::Hold => return Ok(()),
            Outcome::Many(rows) => {
                u.rep.rows_out += rows.len() as u64;
                for r in rows {
                    push_through(rest, shared, r, sink)?;
                }
                return Ok(());
            }
            Outcome::Clones {
                row,
                count,
                flag,
                number,
            } => {
                for r in crate::transform::clone_rows(row, count, flag, number) {
                    u.rep.rows_out += 1;
                    push_through(rest, shared, r, sink)?;
                }
                return Ok(());
            }
            Outcome::Skip => {
                match (original, &mut *sink) {
                    (Some(r), Sink::Outs(o)) => {
                        u.rep.to_false += 1;
                        to_all(&mut o.falses, r)?;
                    }
                    _ => u.rep.skipped += 1,
                }
                return Ok(());
            }
            Outcome::Reject {
                row: r,
                reason,
                column,
            } => {
                match &mut *sink {
                    Sink::Outs(o) if last && !o.errors.is_empty() => {
                        u.rep.to_error += 1;
                        let at = r.row;
                        o.send_error(r.values, u.width, at, &u.step.name, column, reason)?;
                    }
                    _ => {
                        u.rep.rejected += 1;
                        let mut location = Location::file(&u.step.name).with_row(r.row);
                        location.column = column;
                        shared.reject_with_row(
                            &u.step.name,
                            Rejected {
                                location,
                                reason,
                                raw: r.values.iter().map(ToString::to_string).collect(),
                            },
                            Some((&u.input_schema, replay_input.as_ref().unwrap_or(&r))),
                        );
                    }
                }
                return Ok(());
            }
        }
    }
    sink.deliver(row, shared)
}

/// A file output that hands back what is left to commit.
trait FileOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError>;
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError>;
    fn finish(&mut self) -> Result<(), DataError>;
    fn pending(&mut self) -> Option<Pending>;
}

struct CsvOut(Option<CsvSink<CsvTarget>>);

/// A CSV file; names ending in `.gz` are written with gzip.
enum CsvTarget {
    Plain(OutputFile),
    Gzip(Box<flate2::write::GzEncoder<OutputFile>>),
}

impl CsvTarget {
    fn new(file: OutputFile) -> Self {
        let gzip = file
            .target()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"));
        if gzip {
            CsvTarget::Gzip(Box::new(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::default(),
            )))
        } else {
            CsvTarget::Plain(file)
        }
    }
}

impl std::io::Write for CsvTarget {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            CsvTarget::Plain(f) => f.write(buf),
            CsvTarget::Gzip(f) => f.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            CsvTarget::Plain(f) => f.flush(),
            CsvTarget::Gzip(f) => f.flush(),
        }
    }
}

impl FileOut for CsvOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        RecordSink::begin(self.0.as_mut().expect("open"), schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        RecordSink::write(self.0.as_mut().expect("open"), row)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        let sink = self.0.as_mut().expect("open");
        RecordSink::finish(sink)?;
        // Write the gzip trailer while an error can still be reported.
        match sink.get_mut() {
            CsvTarget::Plain(_) => Ok(()),
            CsvTarget::Gzip(f) => f
                .try_finish()
                .map_err(|e| DataError::new(Location::default(), e.to_string())),
        }
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.take().map(|s| {
            Pending::File(match s.into_inner() {
                CsvTarget::Plain(f) => f,
                CsvTarget::Gzip(f) => f.finish().expect("finished already"),
            })
        })
    }
}

struct JsonOut(crate::json::JsonWriter);

impl FileOut for JsonOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .begin(schema)
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
            .finish()
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

struct JsonGroupFileOut(crate::json_group::JsonFile);
impl FileOut for JsonGroupFileOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|_| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish()
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

/// The writer and the step name (for template errors).
struct XmlOut(crate::xml_out::XmlWriter, String);

impl FileOut for XmlOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .begin(schema)
            .map_err(|e| DataError::new(Location::default(), format!("step `{}`: {e}", self.1)))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
            .finish()
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

/// Rows kept in memory (`RunOptions::capture`); nothing to commit.
struct DurableOut {
    capture: Arc<crate::runner::Capture>,
    writer: Option<crate::spill::DurableRowsWriter>,
}

impl FileOut for DurableOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        *self.capture.schema.lock().expect("capture") = Some(schema.clone());
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.writer
            .as_mut()
            .expect("open")
            .write_row(row)
            .map_err(|error| DataError::new(Location::default(), error.to_string()))?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.writer
            .take()
            .expect("open")
            .finish()
            .map_err(|error| DataError::new(Location::default(), error.to_string()))
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

struct MemOut(Arc<crate::runner::Capture>, Vec<Vec<Value>>);

impl MemOut {
    /// Sends the rows so far to a streaming capture's reader.
    fn send(&mut self) -> Result<(), DataError> {
        let Some((to, _)) = &self.0.stream else {
            return Ok(());
        };
        if self.1.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.1);
        to.send(crate::runner::Captured::Rows(rows))
            .map_err(|_| DataError::new(Location::default(), "the reader stopped reading rows"))
    }
}

impl FileOut for MemOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        if let Some((to, _)) = &self.0.stream {
            return to
                .send(crate::runner::Captured::Schema(schema.clone()))
                .map_err(|_| {
                    DataError::new(Location::default(), "the reader stopped reading rows")
                });
        }
        *self.0.schema.lock().expect("capture") = Some(schema.clone());
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        match &self.0.stream {
            Some((_, chunk)) => {
                self.1.push(row.values.clone());
                if self.1.len() >= *chunk {
                    self.send()?;
                }
            }
            None => self
                .0
                .rows
                .lock()
                .expect("capture")
                .push(row.values.clone()),
        }
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.send()
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

/// A size-limited typed capture; no output file is committed.
struct BoundedOut(Arc<crate::runner::BoundedCapture>);
impl FileOut for BoundedOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema);
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.keep(row)?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

struct ParquetOut(crate::parquet::ParquetWriter);

impl FileOut for ParquetOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .begin(schema)
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
            .finish()
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

struct XlsxOut {
    sink: XlsxSink,
    temp: PathBuf,
    target: PathBuf,
    done: bool,
    /// The temporary file is removed on drop (not handed to a commit).
    temp_owned: bool,
}

impl FileOut for XlsxOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        RecordSink::begin(&mut self.sink, schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        RecordSink::write(&mut self.sink, row)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        RecordSink::finish(&mut self.sink)?;
        self.done = true;
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        // From here the pending rename owns the temporary file.
        let handed = std::mem::replace(&mut self.done, false);
        handed.then(|| {
            self.temp_owned = false;
            Pending::Rename {
                temp: self.temp.clone(),
                target: self.target.clone(),
            }
        })
    }
}

impl Drop for XlsxOut {
    fn drop(&mut self) {
        if self.temp_owned {
            let _ = std::fs::remove_file(&self.temp);
        }
    }
}

/// Runs a segment's rows from `next` (batches) and closes it.
fn run_segment(
    mut seg: Segment,
    mut next: impl FnMut(&mut Segment, &mut Sink) -> Result<bool, Fail>,
) -> (Vec<StepReport>, Result<Pendings, Fail>) {
    let mut sink = match seg.open() {
        Ok(s) => s,
        Err(f) => return (seg.reports(None), Err(f)),
    };
    if seg.shared.profile_steps {
        for unit in &mut seg.units {
            unit.rep.processing_ns = Some(0);
        }
        match &mut sink {
            Sink::File { rep, .. } | Sink::Db { rep, .. } => rep.processing_ns = Some(0),
            Sink::Outs(_) => {}
        }
    }
    let result = (|| -> Result<(), Fail> {
        while next(&mut seg, &mut sink)? {
            seg.shared.check()?;
            seg.publish(&sink);
        }
        seg.drain(&mut sink)
    })();
    match result {
        Ok(()) => match Segment::close(sink) {
            Ok((rep, pending)) => {
                let mut list = Vec::new();
                if let (Some(p), Some(r)) = (pending, rep.as_ref()) {
                    list.push((r.name.clone(), p));
                }
                for u in &mut seg.units {
                    if let Some(c) = u.t.as_mut().and_then(|t| t.pending()) {
                        list.push((u.step.name.clone(), Pending::Step(c)));
                    }
                }
                (seg.reports(rep), Ok(list))
            }
            Err(f) => (seg.reports(None), Err(f)),
        },
        Err(f) => {
            let rep = match sink {
                Sink::File { rep, .. } => Some(rep),
                Sink::Db { w, rep } => {
                    if let Some(w) = w {
                        w.abort();
                    }
                    Some(rep)
                }
                Sink::Outs(_) => None,
            };
            (seg.reports(rep), Err(f))
        }
    }
}

fn spawn_input(
    step: StepDef,
    endpoint: Endpoint,
    point: Option<crate::checkpoint::Point>,
    cached: Option<Arc<crate::runner::CachedRows>>,
) -> (InputThread, Result<Schema, String>) {
    let name = step.name.clone();
    let (schema_tx, schema_rx) = sync_channel::<Result<Schema, String>>(1);
    let (go_tx, go_rx) = sync_channel::<Segment>(1);
    let handle = thread::spawn(move || -> Done {
        let mut rep = step_report(&step);
        let source: Result<Box<dyn hoppin_core::data::RecordSource>, String> = match cached {
            Some(data) => Ok(Box::new(crate::runner::CachedSource::new(
                step.name.clone(),
                data,
            ))),
            None => open_source(&step, &endpoint, point),
        };
        let mut source = match source {
            Ok(s) => s,
            Err(e) => {
                let _ = schema_tx.send(Err(e.clone()));
                return Err((vec![rep], Fail::Real(e)));
            }
        };
        let schema = source.schema().clone();
        let width = schema.fields.len();
        let _ = schema_tx.send(Ok(schema));
        let Ok(seg) = go_rx.recv() else {
            // Only checking (`--check`) or another step failed to open.
            return Ok((vec![rep], Vec::new()));
        };
        if seg.shared.profile_steps {
            rep.processing_ns = Some(0);
        }
        let (mut reports, result) = run_segment(seg, |seg, sink| {
            for _ in 0..BATCH {
                let Some(item) = timed(&mut rep.processing_ns, || source.next_item())? else {
                    return Ok(false);
                };
                rep.rows_in += 1;
                match item {
                    Item::Row(r) => {
                        rep.rows_out += 1;
                        seg.push(r, sink)?;
                    }
                    Item::Rejected(r) => match sink {
                        Sink::Outs(o) if seg.units.is_empty() && !o.errors.is_empty() => {
                            rep.to_error += 1;
                            let values = r.raw.into_iter().map(Value::Text).collect();
                            o.send_error(
                                values,
                                width,
                                r.location.row.unwrap_or(0),
                                &step.name,
                                r.location.column,
                                r.reason,
                            )?;
                        }
                        _ => {
                            rep.rejected += 1;
                            seg.shared.reject(&step.name, r);
                        }
                    },
                }
            }
            seg.shared.report(&rep);
            Ok(true)
        });
        reports.insert(0, rep);
        match result {
            Ok(p) => Ok((reports, p)),
            Err(f) => Err((reports, f)),
        }
    });
    let schema = schema_rx
        .recv()
        .unwrap_or_else(|_| Err(format!("step `{name}`: the input stopped before opening")));
    (InputThread { go: go_tx, handle }, schema)
}

/// Opens the inputs and works out the columns of every step and route.
pub(crate) fn build_cached(
    mut plan: Plan,
    cached: &[(String, Arc<crate::runner::CachedRows>)],
) -> Result<Built, String> {
    let shared = Shared {
        profile_steps: false,
        stop: Arc::new(AtomicBool::new(false)),
        rejects: Arc::new(Mutex::new(Vec::new())),
        progress: None,
        cancel: None,
        reject_log: None,
        variables: Arc::new(Mutex::new(Vec::new())),
        result: Arc::new(Mutex::new(None)),
        capture: None,
        bounded_capture: None,
        breakpoint: None,
    };
    let n = plan.steps.len();
    let mut built = Built {
        plan: Plan {
            schemas: Vec::new(),
            ..plan.clone()
        },
        inputs: vec![Schema::new(Vec::new()); n],
        transforms: (0..n).map(|_| None).collect(),
        threads: (0..n).map(|_| None).collect(),
        shared: shared.clone(),
    };
    // Open every input first (each on its own thread).
    for i in 0..n {
        let step = &plan.steps[i];
        if !step.kind.is_input() {
            continue;
        }
        let endpoint = plan
            .inputs
            .iter()
            .find(|(s, _)| *s == step.name)
            .map(|(_, e)| e.clone())
            .expect("listed");
        let point = plan
            .checkpoints
            .iter()
            .find(|p| p.step == step.name)
            .cloned();
        let data = cached
            .iter()
            .find(|(name, _)| *name == step.name)
            .map(|(_, data)| data.clone());
        let (t, schema) = spawn_input(step.clone(), endpoint, point, data);
        built.threads[i] = Some(t);
        built.inputs[i] = schema?;
    }
    plan.schemas = vec![Schema::new(Vec::new()); n];
    for i in 0..n {
        let step = plan.steps[i].clone();
        if step.kind.is_input() {
            plan.schemas[i] = built.inputs[i].clone();
            continue;
        }
        let incoming: Vec<(String, Route)> = plan
            .links
            .iter()
            .filter(|h| h.to == step.name)
            .map(|h| (h.from.clone(), h.when))
            .collect();
        let second_name = step.kind.second_input().map(str::to_string);
        let mut second: Option<Schema> = None;
        let mut input: Option<(String, Schema)> = None;
        for (from, when) in &incoming {
            if Some(from) == second_name.as_ref() {
                let j = plan.index(from);
                second = Some(plan.route_schema(j, *when, &built.inputs));
                continue;
            }
            let j = plan.index(from);
            let s = plan.route_schema(j, *when, &built.inputs);
            match &input {
                None => input = Some((from.clone(), s)),
                Some((first, f)) => {
                    let names = |s: &Schema| -> Vec<String> {
                        s.fields.iter().map(|f| f.name.clone()).collect()
                    };
                    if names(f) != names(&s) {
                        return Err(format!(
                            "step `{}` gets rows from `{first}` and `{from}` with different columns:\n  {first}: {}\n  {from}: {}\nAdd select / rename steps so that both send the same columns in the same order",
                            step.name,
                            names(f).join(", "),
                            names(&s).join(", ")
                        ));
                    }
                }
            }
        }
        let (_, input) = input.expect("checked: every step but the inputs gets rows");
        built.inputs[i] = input.clone();
        let mut t = match &step.kind {
            StepKind::FileExists {
                column,
                result,
                file_type,
            } => Some(Box::new(crate::transform::FileExists::new(
                column.clone(),
                result.clone(),
                file_type.clone(),
                plan.base_dir.clone(),
            ))
                as Box<dyn crate::transform::Transform + Send>),
            StepKind::SetVariables { columns, defaults } => {
                Some(Box::new(crate::flow::SetVariables::new(
                    &step.name,
                    columns.clone(),
                    defaults.clone(),
                    shared.variables.clone(),
                ))
                    as Box<dyn crate::transform::Transform + Send>)
            }
            StepKind::ToResult => Some(Box::new(crate::flow::ToResult::new(
                &step.name,
                shared.result.clone(),
            ))
                as Box<dyn crate::transform::Transform + Send>),
            _ => transform(&step)?,
        };
        if let (Some(t), Some(second)) = (&mut t, &second) {
            t.second_input(second)
                .map_err(|e| format!("step `{}`: {}", step.name, e.message))?;
        }
        plan.schemas[i] = match &mut t {
            Some(t) => t.output_schema(&input).map_err(|e| {
                format!(
                    "step `{}` ({}): {}",
                    step.name,
                    step.kind.type_name(),
                    e.message
                )
            })?,
            None => input,
        };
        built.transforms[i] = t;
    }
    built.plan = plan;
    Ok(built)
}

/// A temporary name next to `target`, for a file renamed into place at the
/// end.
fn temp_name(target: &std::path::Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = target
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.hoppin-{}{ext}", std::process::id()))
}

fn encoding(name: &Option<String>, step: &StepDef) -> Result<TextEncoding, String> {
    match name.as_deref() {
        None | Some("" | "auto") => Ok(TextEncoding::Utf8),
        Some(e) => e.parse::<TextEncoding>().map_err(|_| {
            format!(
                "step `{}`: unknown encoding `{e}` (for example UTF-8, Shift_JIS, CP932, EUC-JP, GB18030, Big5, EUC-KR)",
                step.name
            )
        }),
    }
}

fn delimiter(d: &Option<String>, step: &StepDef) -> Result<u8, String> {
    match d.as_deref() {
        None | Some("" | "auto") => Ok(b','),
        Some("\\t" | "tab" | "\t") => Ok(b'\t'),
        Some(s) if s.len() == 1 && s.is_ascii() => Ok(s.as_bytes()[0]),
        Some(s) => Err(format!(
            "step `{}`: the delimiter must be one character (`,`, `;`, `|` or tab), not `{s}`",
            step.name
        )),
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
                Tail::Output(OutputSpec {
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
    let checkpoints = plan
        .checkpoints
        .iter()
        .filter_map(|p| p.next().map(|m| (p.step.clone(), m)))
        .collect();
    Ok(RunResult {
        inputs: plan.inputs.clone(),
        outputs: plan.outputs.clone(),
        report,
        steps: reports,
        checkpoints,
        variables: std::mem::take(&mut *built.shared.variables.lock().expect("not poisoned")),
        rows: built.shared.result.lock().expect("not poisoned").take(),
    })
}
