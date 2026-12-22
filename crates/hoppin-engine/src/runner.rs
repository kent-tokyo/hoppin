//! Runs a [`PipelineDef`]: a graph of steps (several inputs and outputs,
//! branches, merges, filter and error routes). Every step runs on its own
//! thread; steps pass rows in batches over bounded queues, so memory stays
//! bounded and a slow step holds back the steps before it.
//!
//! Outputs are all-or-nothing: files are written under temporary names and
//! database rows are held in an open transaction until every step has
//! finished; then all outputs are committed.

use std::path::{Path, PathBuf};

use hoppin_core::data::{RecordSource, Schema, Value};
use hoppin_core::output::same_file;
use hoppin_csv::{CsvOptions, CsvSource, HeaderMode};
use hoppin_encoding::TextEncoding;
use hoppin_excel::{ExcelOptions, ExcelSource, HeaderRow, SheetRef};

use crate::RunReport;
use crate::blocking::{Aggregate, GroupBy, GroupByAll, Sort, Unique, UniqueConsecutive, sort_key};
use crate::definition::{HopDef, PipelineDef, Route, StepDef, StepKind, resolve_path, substitute};
use crate::graph;
use crate::join::{Append, Join, JoinType, Lookup};
use crate::suggest::closest;
use crate::transform::{
    AddConstant, Calc, Cast, IfNull, MapValues, Remove, Rename, Select, Transform, Where,
};

/// How to run a definition.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Folder that relative paths are resolved against (the definition
    /// file's folder).
    pub base_dir: PathBuf,
    /// `--param NAME=VALUE`: override defaults and environment variables.
    pub params: Vec<(String, String)>,
    /// Look up environment variables for `${NAME}` (after `params`, before
    /// the defaults in the file).
    pub use_env: bool,
    /// Values from an environment file (`--env-file`): after the
    /// environment variables, before the defaults in the file.
    pub env_file: Vec<(String, String)>,
    /// Where incremental inputs keep their checkpoints (the definition's
    /// [`crate::checkpoint::state_file`]); `None`: incremental inputs are an
    /// error.
    pub state_file: Option<PathBuf>,
    /// `--full`: ignore saved checkpoints and read everything (the new
    /// highest values are still saved).
    pub full: bool,
    /// Counts while the run goes on (the web UI shows them live).
    pub progress: Option<std::sync::Arc<Progress>>,
    /// Set to true from another thread to cancel the run: it stops after
    /// the current batch with [`CANCELLED`] and writes
    /// nothing. Workflows stop before their next action.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Write every rejected row (not only the first ones kept in the
    /// report) to this CSV file, created at the first one.
    pub reject_file: Option<PathBuf>,
    /// Workflows: start at this action instead of the start actions, to
    /// resume after a failure (the actions before it are not run again).
    pub resume_from: Option<String>,
    /// Rows handed on by the pipeline before (a workflow sets them): what
    /// `from-result` steps read.
    pub result_rows: Option<crate::flow::ResultRows>,
    /// Keep the rows of this output step in memory instead of writing them
    /// (the Python package's `collect()`).
    pub capture: Option<std::sync::Arc<Capture>>,
    /// Roll back outputs on any rejected or error-routed row.
    pub fail_on_rejected: bool,
}

/// Restrict an editor preview to local inputs and its temporary output sinks.
pub struct LocalPreview<'a> {
    pub roots: &'a [PathBuf],
    pub scratch: &'a Path,
}

impl LocalPreview<'_> {
    pub fn plan(&self, def: &PipelineDef, opts: &RunOptions) -> Result<Plan, String> {
        let plan = prepare(def, opts, &[], Some(self))?;
        Ok(graph::build_cached(plan, &[])?.into_plan())
    }

    pub fn run(&self, def: &PipelineDef, opts: &RunOptions) -> Result<RunResult, String> {
        run_cached_inner(def, opts, &[], None, None, Some(self))
    }

    fn check(&self, step: &mut StepDef, base_dir: &Path) -> Result<(), String> {
        let name = &step.name;
        match &mut step.kind {
            StepKind::CsvInput { file, .. }
            | StepKind::ExcelInput { file, .. }
            | StepKind::JsonInput { file, .. }
            | StepKind::XmlInput { file, .. }
            | StepKind::ParquetInput { file, .. }
            | StepKind::PropertiesInput { file, .. } => {
                if crate::remote::Remote::parse(file).is_some() {
                    return Err(format!("step `{name}`: previews require local input files"));
                }
                let path = resolve_path(file, base_dir);
                let real = hoppin_core::paths::canonicalize(&path)
                    .map_err(|e| format!("step `{name}`: {}: {e}", path.display()))?;
                if !self.roots.is_empty() && !self.roots.iter().any(|root| real.starts_with(root)) {
                    return Err(format!(
                        "step `{name}`: input is outside the allowed folders (--root)"
                    ));
                }
                if !real.is_file() {
                    return Err(format!(
                        "step `{name}`: preview input must be a regular file"
                    ));
                }
                *file = real
                    .into_os_string()
                    .into_string()
                    .map_err(|_| format!("step `{name}`: preview input path is not UTF-8"))?;
            }
            // The preview builder uses CSV sinks in a private temporary
            // directory to collect each route's rows and counts.
            StepKind::CsvOutput { file, .. } if Path::new(file).parent() == Some(self.scratch) => {}
            StepKind::DataGrid { .. }
            | StepKind::Select { .. }
            | StepKind::Remove { .. }
            | StepKind::CopyField { .. }
            | StepKind::Rename { .. }
            | StepKind::Constant { .. }
            | StepKind::Cast { .. }
            | StepKind::Filter { .. }
            | StepKind::HopRowStatus { .. }
            | StepKind::HopYearGuard { .. }
            | StepKind::Calc { .. }
            | StepKind::Map { .. }
            | StepKind::IfNull { .. }
            | StepKind::Sort { .. }
            | StepKind::GroupBy { .. }
            | StepKind::GroupByAll { .. }
            | StepKind::Unique { .. }
            | StepKind::UniqueConsecutive { .. }
            | StepKind::Join { .. }
            | StepKind::Lookup { .. }
            | StepKind::Switch { .. }
            | StepKind::Append { .. }
            | StepKind::Validate { .. }
            | StepKind::Sequence { .. }
            | StepKind::Mask(_)
            | StepKind::Split { .. }
            | StepKind::SplitRows { .. }
            | StepKind::Flatten { .. }
            | StepKind::DetectLastRow { .. }
            | StepKind::CloneRows { .. }
            | StepKind::JsonExplode { .. }
            | StepKind::YamlFields { .. }
            | StepKind::CsvFields { .. }
            | StepKind::HopFieldSplit { .. }
            | StepKind::JsonGroup(_)
            | StepKind::Pivot { .. }
            | StepKind::HopPivot { .. }
            | StepKind::Unpivot { .. }
            | StepKind::Window { .. }
            | StepKind::Repeat { .. }
            | StepKind::IfNullType { .. }
            | StepKind::Diff { .. }
            | StepKind::Pass
            | StepKind::Delay { .. }
            | StepKind::DynamicDelay { .. }
            | StepKind::Abort { .. }
            | StepKind::DetectEmpty => {}
            kind => {
                return Err(format!(
                    "step `{name}`: {} is unavailable in local previews",
                    kind.type_name()
                ));
            }
        }
        Ok(())
    }
}

/// Rows of one output step, kept in memory instead of written
/// ([`RunOptions::capture`]): the step's columns and every row it got, or
/// (with [`Capture::streaming`]) the columns and then the rows in chunks,
/// sent to a reader as they come.
#[derive(Debug, Default)]
pub struct Capture {
    /// The output step whose rows are kept.
    pub step: String,
    pub schema: std::sync::Mutex<Option<Schema>>,
    pub rows: std::sync::Mutex<Vec<Vec<Value>>>,
    /// Where chunks go instead of `rows`, and their size in rows.
    pub stream: Option<(std::sync::mpsc::SyncSender<Captured>, usize)>,
    /// Store typed output rows in a new durable file.
    pub durable_path: Option<PathBuf>,
    /// Output step names and their durable files for a multi-output run.
    pub durable_outputs: std::collections::HashMap<String, PathBuf>,
}

/// What a streaming [`Capture`] sends: the columns once, then rows.
#[derive(Debug)]
pub enum Captured {
    Schema(Schema),
    Rows(Vec<Vec<Value>>),
}

impl Capture {
    pub fn new(step: impl Into<String>) -> Capture {
        Capture {
            step: step.into(),
            ..Capture::default()
        }
    }

    /// Capture an output to disk without holding the rows in memory.
    pub fn durable(step: impl Into<String>, path: PathBuf) -> Capture {
        Capture {
            step: step.into(),
            durable_path: Some(path),
            ..Capture::default()
        }
    }

    /// Capture multiple output steps in one execution.
    pub fn durable_outputs(outputs: std::collections::HashMap<String, PathBuf>) -> Capture {
        Capture {
            durable_outputs: outputs,
            ..Capture::default()
        }
    }

    /// Sends the columns and then chunks of `chunk` rows to `to`; the run
    /// stops with an error when the reader is gone.
    pub fn streaming(
        step: impl Into<String>,
        to: std::sync::mpsc::SyncSender<Captured>,
        chunk: usize,
    ) -> Capture {
        Capture {
            step: step.into(),
            stream: Some((to, chunk.max(1))),
            ..Capture::default()
        }
    }
}

/// A bounded, single-use typed capture for partial reruns.
#[derive(Debug)]
pub struct BoundedCapture {
    pub step: String,
    schema: std::sync::Mutex<Option<Schema>>,
    rows: std::sync::Mutex<Vec<hoppin_core::data::Row>>,
    max_rows: usize,
    max_bytes: usize,
    bytes: std::sync::atomic::AtomicUsize,
    overflow: std::sync::atomic::AtomicBool,
    started: std::sync::atomic::AtomicBool,
    completed: std::sync::atomic::AtomicBool,
}

impl BoundedCapture {
    pub fn new(step: impl Into<String>, max_rows: usize, max_bytes: usize) -> Self {
        Self {
            step: step.into(),
            schema: Default::default(),
            rows: Default::default(),
            max_rows,
            max_bytes,
            bytes: Default::default(),
            overflow: Default::default(),
            started: Default::default(),
            completed: Default::default(),
        }
    }
    /// Returns a reusable snapshot only after the entire run succeeded.
    pub fn snapshot(&self) -> Result<CachedRows, String> {
        use std::sync::atomic::Ordering;
        if self.overflow.load(Ordering::Acquire) {
            return Err("capture limit exceeded".into());
        }
        if !self.completed.load(Ordering::Acquire) {
            return Err("capture has not completed successfully".into());
        }
        let schema = self
            .schema
            .lock()
            .map_err(|_| "capture lock poisoned")?
            .clone()
            .ok_or("capture has no schema")?;
        let rows = self
            .rows
            .lock()
            .map_err(|_| "capture lock poisoned")?
            .clone();
        CachedRows::new(schema, rows)
    }
    pub(crate) fn begin(&self, schema: &Schema) {
        *self.schema.lock().expect("capture") = Some(schema.clone());
    }
    pub(crate) fn keep(
        &self,
        row: &hoppin_core::data::Row,
    ) -> Result<(), hoppin_core::data::DataError> {
        use std::sync::atomic::Ordering;
        let mut rows = self.rows.lock().expect("capture");
        let size = row
            .values
            .iter()
            .fold(std::mem::size_of::<hoppin_core::data::Row>(), |n, v| {
                let heap = match v {
                    Value::Text(s) | Value::Decimal(s) => s.len(),
                    _ => 0,
                };
                n.saturating_add(std::mem::size_of::<Value>())
                    .saturating_add(heap)
            });
        let used = self.bytes.load(Ordering::Relaxed);
        if rows.len() >= self.max_rows || size > self.max_bytes.saturating_sub(used) {
            self.overflow.store(true, Ordering::Release);
            return Err(hoppin_core::data::DataError::new(
                Default::default(),
                "capture limit exceeded",
            ));
        }
        rows.push(row.clone());
        self.bytes.store(used + size, Ordering::Relaxed);
        Ok(())
    }
}

/// Typed rows for a single reusable input. They retain NULL, empty text,
/// column types, order, and the source row numbers.
#[derive(Debug, Clone)]
pub struct CachedRows {
    schema: Schema,
    rows: Vec<hoppin_core::data::Row>,
}

impl CachedRows {
    pub fn new(schema: Schema, rows: Vec<hoppin_core::data::Row>) -> Result<Self, String> {
        for row in &rows {
            if row.values.len() != schema.fields.len() {
                return Err(format!(
                    "cached row {} has {} values for {} columns",
                    row.row,
                    row.values.len(),
                    schema.fields.len()
                ));
            }
            for (field, value) in schema.fields.iter().zip(&row.values) {
                if let Some(actual) = value.data_type() {
                    if std::mem::discriminant(&actual) != std::mem::discriminant(&field.ty) {
                        return Err(format!(
                            "cached row {}: column `{}` has the wrong type",
                            row.row, field.name
                        ));
                    }
                } else if !field.nullable {
                    return Err(format!(
                        "cached row {}: column `{}` cannot be NULL",
                        row.row, field.name
                    ));
                }
            }
        }
        Ok(Self { schema, rows })
    }
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    pub fn rows(&self) -> &[hoppin_core::data::Row] {
        &self.rows
    }
}

pub(crate) struct CachedSource {
    name: String,
    data: std::sync::Arc<CachedRows>,
    next: usize,
}
impl CachedSource {
    pub(crate) fn new(name: String, data: std::sync::Arc<CachedRows>) -> Self {
        Self {
            name,
            data,
            next: 0,
        }
    }
}
impl RecordSource for CachedSource {
    fn schema(&self) -> &Schema {
        &self.data.schema
    }
    fn next_item(
        &mut self,
    ) -> Result<Option<hoppin_core::data::Item>, hoppin_core::data::DataError> {
        let row = self.data.rows.get(self.next).cloned();
        if row.is_some() {
            self.next += 1;
        }
        Ok(row.map(hoppin_core::data::Item::Row))
    }
    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Message of the error a cancelled run ends with.
pub const CANCELLED: &str = "the run was cancelled; nothing was written";

/// Each step's counts so far, updated after every batch of rows (1024)
/// while a pipeline runs. Read with [`Progress::snapshot`] from another
/// thread.
#[derive(Debug, Default)]
pub struct Progress {
    profile_steps: bool,
    steps: std::sync::Mutex<Vec<StepReport>>,
    /// Outputs as the run ended: written, rolled back or not uploaded.
    outputs: std::sync::Mutex<Vec<(String, OutputState)>>,
    /// The outputs were written but the checkpoint was not saved.
    checkpoint_unsaved: std::sync::atomic::AtomicBool,
    data_failure: std::sync::atomic::AtomicBool,
}

/// What became of one output (or a step that writes, such as `dimension`)
/// when the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputState {
    /// Committed: its rows are in the file or table.
    Written,
    /// Nothing of it was written.
    RolledBack,
    /// Committed to the staging copy, but the upload (S3, SFTP) failed.
    NotUploaded,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// Enable per-step row processing timing; this adds overhead per row.
    pub fn profiled() -> Progress {
        Progress {
            profile_steps: true,
            ..Progress::default()
        }
    }

    /// The counts so far, in the order steps first reported.
    pub fn snapshot(&self) -> Vec<StepReport> {
        self.steps.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// What became of each output, once the run has ended (outputs that
    /// never got to write are not listed).
    pub fn outputs(&self) -> Vec<(String, OutputState)> {
        self.outputs.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub(crate) fn mark_data_failure(&self) {
        self.data_failure
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn data_failed(&self) -> bool {
        self.data_failure.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the outputs were written but the incremental checkpoint was
    /// not saved (the next run reads the same rows again).
    pub fn checkpoint_unsaved(&self) -> bool {
        self.checkpoint_unsaved
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn set_output(&self, name: &str, state: OutputState) {
        let Ok(mut v) = self.outputs.lock() else {
            return;
        };
        match v.iter_mut().find(|(n, _)| n == name) {
            Some(o) => o.1 = state,
            None => v.push((name.to_string(), state)),
        }
    }

    pub(crate) fn set(&self, rep: &StepReport) {
        let Ok(mut v) = self.steps.lock() else { return };
        match v.iter_mut().find(|r| r.name == rep.name) {
            Some(r) => r.clone_from(rep),
            None => v.push(rep.clone()),
        }
    }
}

/// Where a parameter's value came from (`hoppin vars`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `--param NAME=VALUE`
    Param,
    /// An environment variable.
    Environment,
    /// `--env-file`
    EnvFile,
    /// The default under `[parameters]`.
    Default,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Param => "--param",
            Source::Environment => "environment variable",
            Source::EnvFile => "environment file",
            Source::Default => "default",
        }
    }
}

impl RunOptions {
    /// A value given outside the file: `--param`, then the environment
    /// variable (with `use_env`), then the environment file.
    pub fn given(&self, name: &str) -> Option<(String, Source)> {
        if let Some((_, v)) = self.params.iter().rev().find(|(k, _)| k == name) {
            return Some((v.clone(), Source::Param));
        }
        if self.use_env
            && let Ok(v) = std::env::var(name)
        {
            return Some((v, Source::Environment));
        }
        self.env_file
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| (v.clone(), Source::EnvFile))
            .or_else(|| (name == "HOPPIN_DIR").then(|| (self.definition_dir(), Source::Default)))
            .or_else(|| (name == "HOPPIN_TEMP").then(|| (temp_dir(), Source::Default)))
    }

    /// `${HOPPIN_DIR}`: the folder of the definition file being run, as an
    /// absolute path with `/` separators.
    pub fn definition_dir(&self) -> String {
        let dir = std::path::absolute(&self.base_dir).unwrap_or_else(|_| self.base_dir.clone());
        let s = dir.to_string_lossy().replace('\\', "/");
        match s.strip_suffix('/') {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => s,
        }
    }
}

/// `${HOPPIN_TEMP}`: the system's folder for temporary files, with `/`
/// separators and no `/` at the end.
pub fn temp_dir() -> String {
    let s = std::env::temp_dir().to_string_lossy().replace('\\', "/");
    match s.strip_suffix('/') {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => s,
    }
}

/// Reads an environment file: `NAME=VALUE` lines; `#` starts a comment
/// line, `export ` before a name and quotes around a value are allowed.
pub fn read_env_file(path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the environment file {}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!(
                "{} line {}: write NAME=VALUE, for example YM=202611 (got `{line}`)",
                path.display(),
                i + 1
            ));
        };
        let v = v.trim();
        let v = if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')))
        {
            &v[1..v.len() - 1]
        } else {
            v
        };
        out.push((k.trim().to_string(), v.to_string()));
    }
    Ok(out)
}

/// Where a pipeline reads or writes.
#[derive(Debug, Clone)]
pub enum Endpoint {
    File(PathBuf),
    /// A file in object storage, read from or written to `local` (a
    /// temporary copy that lives as long as the endpoint).
    Remote {
        remote: Box<crate::remote::Remote>,
        local: PathBuf,
        staging: std::sync::Arc<crate::remote::Staging>,
    },
    /// A table or query in a database (`url` may hold a password).
    Db {
        url: String,
        what: String,
    },
    /// A web API (`url` may hold a key in its query).
    Url(String),
    /// Rows written in the definition (`data-grid`).
    Inline,
}

impl Endpoint {
    /// For messages: the path, or the table at the URL without its password.
    pub fn display(&self) -> String {
        match self {
            Endpoint::File(p) => p.display().to_string(),
            Endpoint::Remote { remote, .. } => remote.to_string(),
            Endpoint::Db { url, what } => format!("{what} at {}", hoppin_db::redact_url(url)),
            Endpoint::Url(url) => crate::rest::redact(url),
            Endpoint::Inline => "rows in the definition".into(),
        }
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Endpoint::File(p) | Endpoint::Remote { local: p, .. } => Some(p),
            Endpoint::Db { .. } | Endpoint::Url(_) | Endpoint::Inline => None,
        }
    }
}

/// What a run did.
#[derive(Debug, Clone)]
pub struct RunResult {
    /// Input steps and where they read.
    pub inputs: Vec<(String, Endpoint)>,
    /// Output steps and where they wrote.
    pub outputs: Vec<(String, Endpoint)>,
    /// Totals: rows read by the inputs, written by the outputs, left out by
    /// filters, rejected (not sent to an error route).
    pub report: RunReport,
    /// Each step's counts, in plan order.
    pub steps: Vec<StepReport>,
    /// Checkpoints saved for incremental inputs: (step, mark).
    pub checkpoints: Vec<(String, crate::checkpoint::Mark)>,
    /// Values kept by `set-variables` steps: (variable, value).
    pub variables: Vec<(String, String)>,
    /// Rows kept by `to-result` steps (`None`: the pipeline has none).
    pub rows: Option<crate::flow::ResultRows>,
}

/// Counts for one step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepReport {
    pub name: String,
    pub kind: &'static str,
    /// Time inside row processing calls, excluding setup, commit and queue waits.
    /// `None` means profiling was disabled.
    pub processing_ns: Option<u64>,
    /// Rows received (for an input: rows read).
    pub rows_in: u64,
    /// Rows sent on (for an output: rows written).
    pub rows_out: u64,
    /// Rows a filter left out (with no `false` route).
    pub skipped: u64,
    /// Rows rejected and reported (no `error` route).
    pub rejected: u64,
    /// Rows sent to the `false` route.
    pub to_false: u64,
    /// Rows sent to the `error` route.
    pub to_error: u64,
}

/// A checked plan: the steps in run order with every `${...}` replaced, the
/// links between them and the columns each step produces.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<StepDef>,
    pub base_dir: PathBuf,
    pub links: Vec<HopDef>,
    /// Steps that deal rows out in turn instead of copying.
    pub distribute: Vec<String>,
    pub inputs: Vec<(String, Endpoint)>,
    pub outputs: Vec<(String, Endpoint)>,
    /// Columns each step produces (for an output: the columns it writes),
    /// same order as `steps`.
    pub schemas: Vec<Schema>,
    /// Incremental inputs.
    pub checkpoints: Vec<crate::checkpoint::Point>,
}

impl Plan {
    pub(crate) fn index(&self, name: &str) -> usize {
        self.steps
            .iter()
            .position(|s| s.name == name)
            .expect("checked")
    }

    /// Columns on a route out of step `i`.
    pub(crate) fn route_schema(&self, i: usize, when: Route, inputs: &[Schema]) -> Schema {
        match when {
            Route::Rows | Route::True => self.schemas[i].clone(),
            Route::False => inputs[i].clone(),
            Route::Error => {
                let mut fields = inputs[i].fields.clone();
                for c in crate::definition::ERROR_COLUMNS {
                    fields.push(hoppin_core::data::Field::new(
                        c,
                        hoppin_core::data::DataType::String,
                    ));
                }
                Schema::new(fields)
            }
        }
    }
}

/// `from-result` steps become data grids with the rows the pipeline before
/// handed on, by column name (a column it did not have is NULL).
fn with_result_rows(def: &PipelineDef, rows: Option<&crate::flow::ResultRows>) -> PipelineDef {
    let mut d = def.clone();
    for s in &mut d.steps {
        if let StepKind::FromResult { columns } = &s.kind {
            let columns = match (columns.is_empty(), rows) {
                (true, Some((names, _))) => names.clone(),
                _ => columns.clone(),
            };
            let columns = &columns;
            let grid = match rows {
                Some((names, rows)) => {
                    let at: Vec<Option<usize>> = columns
                        .iter()
                        .map(|c| names.iter().position(|n| n == c))
                        .collect();
                    rows.iter()
                        .map(|r| {
                            at.iter()
                                .map(|i| i.and_then(|i| r.get(i).cloned()).unwrap_or_default())
                                .collect()
                        })
                        .collect()
                }
                None => Vec::new(),
            };
            s.kind = StepKind::DataGrid {
                columns: columns.clone(),
                rows: grid,
                repeat: 1,
            };
        }
    }
    d
}

/// The name of the input that reads a `db-lookup` step's table.
pub fn lookup_table_step(name: &str) -> String {
    format!("{name} (lookup table)")
}

/// A `db-lookup` step is a `lookup` whose table comes from a `db-input`:
/// adds that input and its hop.
fn expand(def: &PipelineDef) -> std::borrow::Cow<'_, PipelineDef> {
    if !def
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::DbLookup { .. } | StepKind::DbSync { .. }))
    {
        return std::borrow::Cow::Borrowed(def);
    }
    let mut d = def.clone();
    d.hops = def.links();
    d.steps.clear();
    for s in &def.steps {
        if let StepKind::DbSync {
            url,
            table,
            keys,
            update,
            flag,
            insert_when,
            update_when,
            delete_when,
        } = &s.kind
        {
            // A switch on the flag, then for each operation the flag column
            // is removed and the rows go to a db-output in that mode.
            let mut cases = Vec::new();
            for (value, mode, part) in [
                (delete_when, crate::definition::MergeMode::Delete, "delete"),
                (update_when, crate::definition::MergeMode::Update, "update"),
                (
                    insert_when,
                    crate::definition::MergeMode::InsertNew,
                    "insert",
                ),
            ] {
                let drop = format!("{} ({part})", s.name);
                let out = format!("{} ({part} rows)", s.name);
                cases.push((value.clone(), drop.clone()));
                d.steps.push(StepDef {
                    name: drop.clone(),
                    kind: StepKind::Remove {
                        columns: vec![flag.clone()],
                    },
                    note: None,
                });
                d.steps.push(StepDef {
                    name: out.clone(),
                    kind: StepKind::DbOutput {
                        url: url.clone(),
                        table: table.clone(),
                        truncate: false,
                        min_rows: 0,
                        work_table: None,
                        mode: Some(mode),
                        stage: None,
                        stage_url: None,
                        keys: keys.clone(),
                        update: if mode == crate::definition::MergeMode::Update {
                            update.clone()
                        } else {
                            Vec::new()
                        },
                    },
                    note: None,
                });
                d.hops.push(HopDef {
                    from: s.name.clone(),
                    to: drop.clone(),
                    when: Route::Rows,
                });
                d.hops.push(HopDef {
                    from: drop,
                    to: out,
                    when: Route::Rows,
                });
            }
            d.steps.push(StepDef {
                name: s.name.clone(),
                kind: StepKind::Switch {
                    column: flag.clone(),
                    cases,
                    default: None,
                    contains: false,
                },
                note: s.note.clone(),
            });
            continue;
        }
        let StepKind::DbLookup {
            url,
            table,
            query,
            keys,
            values,
            defaults,
            memory,
        } = &s.kind
        else {
            d.steps.push(s.clone());
            continue;
        };
        let from = lookup_table_step(&s.name);
        d.steps.push(StepDef {
            name: from.clone(),
            kind: StepKind::DbInput {
                url: url.clone(),
                query: query.clone(),
                table: table.clone(),
                incremental: None,
                incremental_key: Vec::new(),
                lookback: None,
                nulls_every_run: false,
            },
            note: None,
        });
        d.hops.push(HopDef {
            from: from.clone(),
            to: s.name.clone(),
            when: Route::Rows,
        });
        d.steps.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::Lookup {
                from,
                keys: keys.clone(),
                values: values.clone(),
                defaults: defaults.clone(),
                // As Apache Hop's database lookup: the first row a query
                // returns for a key.
                first: true,
                memory: memory.clone(),
            },
            note: s.note.clone(),
        });
    }
    std::borrow::Cow::Owned(d)
}

/// Replaces parameters, orders the steps and checks the shape of the graph.
fn prepare(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
    local_preview: Option<&LocalPreview<'_>>,
) -> Result<Plan, String> {
    let expanded = expand(def);
    let filled;
    let def = if expanded
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::FromResult { .. }))
    {
        filled = with_result_rows(&expanded, opts.result_rows.as_ref());
        &filled
    } else {
        &*expanded
    };
    let used = referenced(def);
    for (k, _) in &opts.params {
        // Declared, or used as `${NAME}` (a password inside a URL default).
        if !def.parameters.iter().any(|(p, _)| p == k) && !used.contains(k) {
            let mut known: Vec<&str> = def.parameters.iter().map(|(p, _)| p.as_str()).collect();
            for u in &used {
                if !known.contains(&u.as_str()) {
                    known.push(u);
                }
            }
            let hint = closest(k, known.iter().copied())
                .map(|c| format!(" (did you mean {c}?)"))
                .unwrap_or_default();
            return Err(format!(
                "unknown parameter {k}{hint}; the pipeline's parameters: {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
    }
    if def.steps.is_empty() {
        return Err("the pipeline has no steps".into());
    }
    let values = Values {
        def,
        opts,
        missing: std::cell::RefCell::new(Vec::new()),
        started_utc: chrono::Utc::now().to_rfc3339(),
    };
    let inner_missing = &values.missing;
    let lookup = |name: &str| values.get(name, 0);
    let mut missing: Vec<String> = Vec::new();
    let mut sub = |s: &str| -> String {
        substitute(s, &lookup).unwrap_or_else(|m| {
            for n in m {
                if !missing.contains(&n) {
                    missing.push(n);
                }
            }
            s.to_string()
        })
    };
    let order = def.order()?;
    // The parent's values, for the pipelines and workflows `run-each` runs.
    let mut inherit: Vec<(String, String)> = Vec::new();
    let runs_others = def
        .steps
        .iter()
        .any(|s| matches!(s.kind, StepKind::RunEach(_)));
    for n in def
        .parameters
        .iter()
        .map(|(k, _)| k)
        .chain(used.iter())
        .filter(|_| runs_others)
    {
        if !inherit.iter().any(|(k, _)| k == n)
            && let Some(v) = values.get(n, 0)
        {
            inherit.push((n.clone(), v));
        }
    }
    let mut steps: Vec<StepDef> = order
        .into_iter()
        .map(|s| {
            let mut s = s.clone();
            s.kind = map_text(&s.kind, &mut sub);
            if let StepKind::RunEach(r) = &mut s.kind {
                r.inherit = inherit.clone();
                r.base_dir = opts.base_dir.clone();
                r.env_file = opts.env_file.clone();
            }
            s
        })
        .collect();
    for m in inner_missing.take() {
        if !missing.contains(&m) {
            missing.push(m);
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|m| format!("${{{m}}}")).collect();
        return Err(format!(
            "no value for {}: add it under [parameters], pass --param {}=..., or set the environment variable",
            list.join(", "),
            missing[0]
        ));
    }
    if let Some(preview) = local_preview {
        for step in &mut steps {
            preview.check(step, &opts.base_dir)?;
        }
    }
    if !steps.iter().any(|s| s.kind.is_input()) {
        return Err(
            "the pipeline has no input: add a csv-input, excel-input, json-input, parquet-input, rest-input or db-input step"
                .into(),
        );
    }
    let mut staging: Option<std::sync::Arc<crate::remote::Staging>> = None;
    let mut staged = 0;
    let mut end = |k: &StepKind| -> Result<Endpoint, String> {
        Ok(match k {
            StepKind::CsvInput { file, .. }
            | StepKind::ExcelInput { file, .. }
            | StepKind::CsvOutput { file, .. }
            | StepKind::ExcelOutput { file }
            | StepKind::JsonInput { file, .. }
            | StepKind::JsonOutput { file, .. }
            | StepKind::JsonGroupFile { file, .. }
            | StepKind::XmlOutput { file, .. }
            | StepKind::ParquetInput { file, .. }
            | StepKind::XmlInput { file, .. }
            | StepKind::ParquetOutput { file, .. } => match crate::remote::Remote::parse(file) {
                None if !k.file_headers().is_empty() => {
                    return Err(format!(
                        "`headers` are sent only when `file` is a web address (https://...), not {file}"
                    ));
                }
                None => Endpoint::File(resolve_path(file, &opts.base_dir)),
                Some(remote) => {
                    if matches!(
                        k,
                        StepKind::CsvInput {
                            missing_columns: Some(_),
                            ..
                        }
                    ) {
                        return Err("optional CSV input supports local paths only".into());
                    }
                    if matches!(
                        k,
                        StepKind::CsvInput {
                            expected_files: Some(_),
                            ..
                        }
                    ) {
                        return Err("CSV expected-files supports local paths only".into());
                    }
                    if matches!(
                        k,
                        StepKind::CsvInput {
                            min_modified_unix: Some(_),
                            ..
                        }
                    ) {
                        return Err("CSV min-modified-unix supports local paths only".into());
                    }
                    if matches!(
                        k,
                        StepKind::CsvInput {
                            expected_sha256: Some(_),
                            ..
                        } | StepKind::CsvInput {
                            expected_bytes: Some(_),
                            ..
                        }
                    ) {
                        return Err("verified CSV input supports local paths only".into());
                    }
                    let mut remote = remote?;
                    match &mut remote {
                        crate::remote::Remote::Web(w) => {
                            if k.is_output() {
                                return Err(format!(
                                    "{w}: writing to a web address is not supported; write to a local file, s3:// or sftp://, or send rows with an `http` step"
                                ));
                            }
                            w.headers = k.file_headers().to_vec();
                        }
                        _ if !k.file_headers().is_empty() => {
                            return Err(format!(
                                "`headers` are sent only when `file` is a web address (https://...), not {remote}"
                            ));
                        }
                        _ => {}
                    }
                    let s = match &staging {
                        Some(s) => s.clone(),
                        None => staging.insert(crate::remote::Staging::new()?).clone(),
                    };
                    staged += 1;
                    Endpoint::Remote {
                        local: s.path(staged, &remote),
                        remote: Box::new(remote),
                        staging: s,
                    }
                }
            },
            StepKind::RestInput { url, .. } => Endpoint::Url(url.clone()),
            StepKind::KafkaInput(k) => Endpoint::Url(format!("kafka://{}/{}", k.servers, k.topic)),
            StepKind::DataGrid { .. } => Endpoint::Inline,
            StepKind::PropertiesInput { file, .. } => {
                if crate::remote::Remote::parse(file).is_some() {
                    return Err(format!(
                        "properties-input reads local files only for now, not {file}"
                    ));
                }
                Endpoint::File(resolve_path(file, &opts.base_dir))
            }
            StepKind::FileList { folder, .. } => {
                if crate::remote::Remote::parse(folder).is_some() {
                    return Err(format!(
                        "file-list reads local folders only for now, not {folder}"
                    ));
                }
                Endpoint::File(resolve_path(folder, &opts.base_dir))
            }
            StepKind::DbInput { url, table, .. } => Endpoint::Db {
                url: url.clone(),
                what: table.clone().unwrap_or_else(|| "query".into()),
            },
            StepKind::DbOutput { url, table, .. } => Endpoint::Db {
                url: url.clone(),
                what: table.clone(),
            },
            _ => unreachable!("only inputs and outputs"),
        })
    };
    let mut cache_names = std::collections::BTreeSet::new();
    for (name, _) in cached {
        if !cache_names.insert(name) {
            return Err(format!("duplicate cached input `{name}`"));
        }
        if !steps.iter().any(|s| {
            s.name == *name && matches!(&s.kind, StepKind::DataGrid { rows, .. } if rows.is_empty())
        }) {
            return Err(format!(
                "cached input `{name}` must name an empty data-grid placeholder"
            ));
        }
    }
    let mut inputs: Vec<(String, Endpoint)> = Vec::new();
    let mut outputs: Vec<(String, Endpoint)> = Vec::new();
    for s in &steps {
        if s.kind.is_input() {
            let e = end(&s.kind).map_err(|e| format!("step `{}`: {e}", s.name))?;
            if let Endpoint::Remote { remote, local, .. } = &e {
                crate::remote::prepare_parent(local)?;
                remote
                    .download(local)
                    .map_err(|e| format!("step `{}`: {e}", s.name))?;
            }
            inputs.push((s.name.clone(), e));
        } else if s.kind.is_output() {
            let e = end(&s.kind).map_err(|e| format!("step `{}`: {e}", s.name))?;
            outputs.push((s.name.clone(), e));
        }
    }
    for (i, (name, o)) in outputs.iter().enumerate() {
        let Endpoint::Remote { remote: r, .. } = o else {
            continue;
        };
        for (other, e) in inputs.iter().chain(&outputs[..i]) {
            if let Endpoint::Remote { remote, .. } = e
                && remote == r
            {
                return Err(format!(
                    "`{name}` and `{other}` both use {r}; write to another file"
                ));
            }
        }
    }
    for (i, (name, o)) in outputs.iter().enumerate() {
        let Some(o) = o.path() else { continue };
        for (input, e) in &inputs {
            if let Some(p) = e.path()
                && same_file(p, o)
            {
                return Err(format!(
                    "output `{name}` would write {}, which input `{input}` reads; write to another file",
                    o.display()
                ));
            }
        }
        for (other, e) in &outputs[..i] {
            if e.path().is_some_and(|p| p == o || same_file(p, o)) {
                return Err(format!(
                    "outputs `{other}` and `{name}` both write {}",
                    o.display()
                ));
            }
        }
    }
    let checkpoints = checkpoints(&steps, opts)?;
    let mut distribute: Vec<String> = def.distribute.iter().cloned().collect();
    distribute.retain(|d| steps.iter().any(|s| s.name == *d));
    Ok(Plan {
        steps,
        base_dir: opts.base_dir.clone(),
        links: def.links(),
        distribute,
        inputs,
        outputs,
        schemas: Vec::new(),
        checkpoints,
    })
}

/// The incremental inputs with their saved marks.
fn checkpoints(
    steps: &[StepDef],
    opts: &RunOptions,
) -> Result<Vec<crate::checkpoint::Point>, String> {
    let mut points = Vec::new();
    let mut saved = None;
    for s in steps {
        let StepKind::DbInput {
            incremental: Some(column),
            incremental_key,
            lookback,
            nulls_every_run,
            ..
        } = &s.kind
        else {
            continue;
        };
        let Some(path) = &opts.state_file else {
            return Err(format!(
                "step `{}`: `incremental` keeps its checkpoint next to the definition file; \
                 run the pipeline from a file",
                s.name
            ));
        };
        if saved.is_none() {
            saved = Some(match crate::checkpoint::load(path) {
                // --full reads everything: a broken file does not matter.
                Err(_) if opts.full => Vec::new(),
                r => r?,
            });
        }
        let mark = saved
            .as_ref()
            .and_then(|all| all.iter().find(|(step, _)| *step == s.name))
            .map(|(_, m)| m.clone());
        let since = match mark {
            _ if opts.full => None,
            Some(m) if m.column != *column => {
                return Err(format!(
                    "step `{}`: the saved checkpoint is on column `{}`, not `{column}`; \
                     run once with --full to read everything and start over",
                    s.name, m.column
                ));
            }
            m => m,
        };
        let lookback = lookback
            .as_deref()
            .map(crate::checkpoint::Lookback::parse)
            .transpose()
            .map_err(|e| format!("step `{}`: {e}", s.name))?;
        if lookback.is_some() || *nulls_every_run {
            // Rows are read again: adding them would load them twice.
            for o in steps {
                if let StepKind::DbOutput {
                    mode: None,
                    truncate: false,
                    ..
                } = &o.kind
                {
                    let why = if lookback.is_some() {
                        "`lookback` reads some rows again"
                    } else {
                        "incremental-nulls = \"every-run\" reads rows with no value again"
                    };
                    return Err(format!(
                        "step `{}`: {why}, and db-output `{}` adds every row it gets, so \
                         they would be loaded twice; use mode = \"upsert\" (or \"insert-new\") \
                         on `{}`",
                        s.name, o.name, o.name
                    ));
                }
            }
        }
        points.push(crate::checkpoint::Point::new(
            &s.name,
            crate::checkpoint::Settings {
                column: column.clone(),
                key: incremental_key.clone(),
                lookback,
                nulls_every_run: *nulls_every_run,
            },
            since,
        ));
    }
    Ok(points)
}

/// Opens the inputs and checks every step's columns without writing
/// anything (`hoppin run --check`).
pub fn plan(def: &PipelineDef, opts: &RunOptions) -> Result<Plan, String> {
    plan_cached(def, opts, &[])
}

/// Resolve step settings for a saved rejection without opening its inputs.
pub fn resolve_replay_steps(def: &PipelineDef, opts: &RunOptions) -> Result<Vec<StepDef>, String> {
    let expanded = expand(def);
    let used = referenced(&expanded);
    for (name, _) in &opts.params {
        if !expanded.parameters.iter().any(|(key, _)| key == name) && !used.contains(name) {
            return Err(format!("unknown parameter {name}"));
        }
    }
    let values = Values {
        def: &expanded,
        opts,
        missing: std::cell::RefCell::new(Vec::new()),
        started_utc: chrono::Utc::now().to_rfc3339(),
    };
    let mut missing = Vec::new();
    let mut sub = |text: &str| {
        substitute(text, &|name| values.get(name, 0)).unwrap_or_else(|names| {
            for name in names {
                if !missing.contains(&name) {
                    missing.push(name);
                }
            }
            text.to_string()
        })
    };
    let steps = expanded
        .order()?
        .into_iter()
        .map(|step| {
            let mut step = step.clone();
            step.kind = map_text(&step.kind, &mut sub);
            step
        })
        .collect();
    for name in values.missing.take() {
        if !missing.contains(&name) {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return Err(format!("no value for {}", missing.join(", ")));
    }
    Ok(steps)
}

/// Checks a pipeline using typed snapshots for named empty data-grid placeholders.
/// `Plan::inputs` still describes the placeholder as inline data.
pub fn plan_cached(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
) -> Result<Plan, String> {
    let plan = prepare(def, opts, cached, None)?;
    let built = graph::build_cached(plan, cached)?;
    Ok(built.into_plan())
}

/// Runs the pipeline. Outputs are committed together at the end, so a
/// failed run leaves no half-written file and no partial table load
/// (several databases commit one after the other).
pub fn run(def: &PipelineDef, opts: &RunOptions) -> Result<RunResult, String> {
    run_cached(def, opts, &[], None)
}

/// Runs with typed snapshots replacing explicitly named empty data-grid placeholders.
/// `RunResult::inputs` still describes the placeholder as inline data. A bounded
/// capture is single-use and is available only after the entire run succeeds.
pub fn run_cached(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
    capture: Option<std::sync::Arc<BoundedCapture>>,
) -> Result<RunResult, String> {
    run_cached_inner(def, opts, cached, capture, None, None)
}

/// Runs a cached pipeline with a conditional breakpoint before one
/// single-input transform. A cancellation flag is required to stop a paused run.
pub fn run_cached_debug(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
    capture: Option<std::sync::Arc<BoundedCapture>>,
    breakpoint: std::sync::Arc<crate::debug::Breakpoint>,
) -> Result<RunResult, String> {
    breakpoint.claim()?;
    let result = run_cached_inner(def, opts, cached, capture, Some(breakpoint.clone()), None);
    breakpoint.finish();
    result
}

fn run_cached_inner(
    def: &PipelineDef,
    opts: &RunOptions,
    cached: &[(String, std::sync::Arc<CachedRows>)],
    capture: Option<std::sync::Arc<BoundedCapture>>,
    breakpoint: Option<std::sync::Arc<crate::debug::Breakpoint>>,
    local_preview: Option<&LocalPreview<'_>>,
) -> Result<RunResult, String> {
    if let Some(capture) = &capture
        && capture
            .started
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    {
        return Err("a bounded capture can only be used for one run".into());
    }
    let plan = prepare(def, opts, cached, local_preview)?;
    if (opts.fail_on_rejected || def.fail_on_rejected)
        && let Some(step) = plan
            .steps
            .iter()
            .find(|s| s.kind.writes() && !s.kind.is_output())
    {
        return Err(format!(
            "step `{}`: fail-on-rejected requires deferred outputs; move this action to a later workflow step",
            step.name
        ));
    }
    if let Some(capture) = &capture {
        if !plan
            .steps
            .iter()
            .any(|step| step.name == capture.step && step.kind.is_output())
        {
            return Err(format!(
                "bounded capture `{}` must name an output step",
                capture.step
            ));
        }
        if opts
            .capture
            .as_ref()
            .is_some_and(|other| other.step == capture.step)
        {
            return Err(format!("output `{}` cannot use two captures", capture.step));
        }
    }
    if let Some(bp) = &breakpoint {
        if opts.cancel.is_none() {
            return Err("a breakpoint run needs a cancellation flag".into());
        }
        let target = plan
            .steps
            .iter()
            .find(|s| s.name == bp.step())
            .ok_or("breakpoint step not found")?;
        let incoming = plan.links.iter().filter(|h| h.to == target.name).count();
        if target.kind.is_input()
            || target.kind.is_output()
            || target.kind.second_input().is_some()
            || incoming != 1
        {
            return Err("breakpoints require a single-input transform".into());
        }
    }
    if cached.is_empty()
        && capture.is_none()
        && !(opts.fail_on_rejected || def.fail_on_rejected)
        && breakpoint.is_none()
        && let Some(result) = crate::snowflake_pushdown::try_run(&plan, opts)?
    {
        return Ok(result);
    }
    let built = graph::build_cached(plan, cached)?;
    if let Some(bp) = &breakpoint {
        bp.arm(
            built
                .input_schema(bp.step())
                .ok_or("breakpoint step not found")?,
        )?;
    }
    let r = graph::execute(
        built,
        &def.name,
        graph::Watch {
            profile_steps: opts.progress.as_ref().is_some_and(|p| p.profile_steps),
            progress: opts.progress.clone(),
            cancel: opts.cancel.clone(),
            reject_file: opts.reject_file.clone(),
            fail_on_rejected: opts.fail_on_rejected || def.fail_on_rejected,
            capture: opts.capture.clone(),
            bounded_capture: capture.clone(),
            breakpoint: breakpoint.clone(),
        },
    )?;
    // Every output has committed: copy the staged files to their places.
    for (name, e) in &r.outputs {
        if let Endpoint::Remote { remote, local, .. } = e {
            // Hop can intentionally leave no file for empty input. No staged
            // file means there is nothing to upload in this one output mode.
            if !local.exists()
                && def.steps.iter().any(|step| {
                    step.name == *name
                        && matches!(
                            step.kind,
                            StepKind::JsonGroupFile {
                                create_empty: false,
                                ..
                            }
                        )
                })
            {
                continue;
            }
            remote.upload(local).map_err(|e| {
                if let Some(p) = &opts.progress {
                    p.set_output(name, OutputState::NotUploaded);
                }
                format!("step `{name}`: {e} (the other outputs are written; run again to upload)")
            })?;
        }
    }
    if let Some(path) = &opts.state_file
        && !r.checkpoints.is_empty()
    {
        crate::checkpoint::save(path, &r.checkpoints).map_err(|e| {
            if let Some(p) = &opts.progress {
                p.checkpoint_unsaved
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            format!(
                "the outputs are written, but the checkpoint was not saved ({e}); \
                 the next run reads the same rows again"
            )
        })?;
    }
    if let Some(capture) = &capture {
        capture
            .completed
            .store(true, std::sync::atomic::Ordering::Release);
    }
    Ok(r)
}

/// Parameter values: `--param`, then the environment, then the default in
/// the file. A default may use other values, such as
/// `DWH_URL = "postgres://etl:${DWH_PASSWORD}@${DWH_HOST}/dwh"`.
struct Values<'a> {
    def: &'a PipelineDef,
    opts: &'a RunOptions,
    /// Names used inside defaults that have no value.
    missing: std::cell::RefCell<Vec<String>>,
    started_utc: String,
}

/// Every `${NAME}` the definition's steps and parameter defaults use.
pub(crate) fn referenced(def: &PipelineDef) -> Vec<String> {
    let names = std::cell::RefCell::new(Vec::<String>::new());
    let note = |n: &str| {
        let mut v = names.borrow_mut();
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
        None
    };
    let mut scan = |t: &str| {
        let _ = substitute(t, &note);
        t.to_string()
    };
    for s in &def.steps {
        let _ = map_text(&s.kind, &mut scan);
    }
    for (_, v) in &def.parameters {
        scan(v);
    }
    names.into_inner()
}

impl Values<'_> {
    fn get(&self, name: &str, depth: usize) -> Option<String> {
        if name == "HOPPIN_RUN_STARTED_UTC" {
            return Some(self.started_utc.clone());
        }
        if let Some((v, _)) = self.opts.given(name) {
            return Some(v);
        }
        let default = self
            .def
            .parameters
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())?;
        if depth >= 8 {
            return Some(default);
        }
        Some(
            substitute(&default, &|n| self.get(n, depth + 1)).unwrap_or_else(|m| {
                let mut missing = self.missing.borrow_mut();
                for n in m {
                    if !missing.contains(&n) {
                        missing.push(n);
                    }
                }
                default
            }),
        )
    }
}

fn explode_with(
    e: &crate::json::Explode,
    f: &mut impl FnMut(&str) -> String,
) -> crate::json::Explode {
    crate::json::Explode {
        paths: e.paths.iter().map(|p| f(p)).collect(),
        index: e.index.iter().map(|p| f(p)).collect(),
        keep_empty: e.keep_empty,
    }
}

fn map_pairs(v: &[(String, String)], f: &mut impl FnMut(&str) -> String) -> Vec<(String, String)> {
    v.iter().map(|(k, v)| (k.clone(), f(v))).collect()
}

fn map_text(k: &StepKind, f: &mut impl FnMut(&str) -> String) -> StepKind {
    let o = |v: &Option<String>, f: &mut dyn FnMut(&str) -> String| v.as_deref().map(f);
    match k {
        StepKind::CsvInput {
            file,
            encoding,
            delimiter,
            enclosure,
            null_values,
            missing_columns,
            blank_row_columns,
            file_row_number,
            quoted_empty,
            min_file_rows,
            expected_files,
            expected_sha256,
            expected_bytes,
            min_modified_unix,
            header,
            window,
            headers,
        } => StepKind::CsvInput {
            window: *window,
            blank_row_columns: *blank_row_columns,
            file_row_number: file_row_number.clone(),
            quoted_empty: quoted_empty.clone(),
            file: f(file),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
            enclosure: o(enclosure, f),
            null_values: null_values.clone(),
            missing_columns: missing_columns.clone(),
            min_file_rows: *min_file_rows,
            min_modified_unix: o(min_modified_unix, f),
            expected_sha256: expected_sha256.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, digest)| (f(name), f(digest)))
                    .collect()
            }),
            expected_bytes: expected_bytes.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, count)| (f(name), *count))
                    .collect()
            }),
            expected_files: expected_files.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, count)| (f(name), *count))
                    .collect()
            }),
            header: *header,
            headers: map_pairs(headers, f),
        },
        StepKind::ExcelInput {
            file,
            xlsx_calamine,
            sheet,
            header_row,
            range,
            headers,
        } => StepKind::ExcelInput {
            file: f(file),
            xlsx_calamine: *xlsx_calamine,
            sheet: o(sheet, f),
            header_row: *header_row,
            range: o(range, f),
            headers: map_pairs(headers, f),
        },
        StepKind::CsvOutput {
            file,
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
            quote_all,
            min_rows,
            null_token,
            encoding,
            delimiter,
        } => StepKind::CsvOutput {
            file: f(file),
            header: *header,
            footer: *footer,
            line_ending: line_ending.clone(),
            ending_line: o(ending_line, f),
            enclosure: o(enclosure, f),
            trim_columns: trim_columns.clone(),
            null_tokens: null_tokens.clone(),
            hop_compat: *hop_compat,
            hop_enclosure_fix_disabled: *hop_enclosure_fix_disabled,
            validate_csv: *validate_csv,
            quote_all: *quote_all,
            min_rows: *min_rows,
            null_token: null_token.clone(),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
        },
        StepKind::ExcelOutput { file } => StepKind::ExcelOutput { file: f(file) },
        StepKind::JsonInput {
            file,
            format,
            path,
            columns,
            explode,
            headers,
        } => StepKind::JsonInput {
            file: f(file),
            format: o(format, f),
            path: o(path, f),
            columns: columns.iter().map(|c| f(c)).collect(),
            explode: explode_with(explode, f),
            headers: map_pairs(headers, f),
        },
        StepKind::JsonOutput { file, format } => StepKind::JsonOutput {
            file: f(file),
            format: o(format, f),
        },
        StepKind::JsonGroupFile {
            file,
            config,
            key_elements,
            newline,
            create_empty,
        } => StepKind::JsonGroupFile {
            file: f(file),
            config: Box::new(crate::json_group::JsonGroupConfig {
                output: f(&config.output),
                keys: config.keys.iter().map(|key| f(key)).collect(),
                fields: config
                    .fields
                    .iter()
                    .map(|field| crate::json_group::JsonField {
                        column: f(&field.column),
                        element: f(&field.element),
                        ..field.clone()
                    })
                    .collect(),
                block: f(&config.block),
                size: config.size.as_deref().map(&mut *f),
                ..config.as_ref().clone()
            }),
            key_elements: key_elements.iter().map(|key| f(key)).collect(),
            newline: *newline,
            create_empty: *create_empty,
        },
        StepKind::XmlOutput {
            file,
            template,
            compact,
            empty_elements,
        } => StepKind::XmlOutput {
            file: f(file),
            template: f(template),
            compact: *compact,
            empty_elements: *empty_elements,
        },
        StepKind::XmlInput {
            file,
            r#loop,
            fields,
            headers,
        } => StepKind::XmlInput {
            file: f(file),
            r#loop: f(r#loop),
            fields: fields.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            headers: map_pairs(headers, f),
        },
        StepKind::ParquetInput {
            file,
            columns,
            headers,
        } => StepKind::ParquetInput {
            file: f(file),
            columns: columns.iter().map(|c| f(c)).collect(),
            headers: map_pairs(headers, f),
        },
        StepKind::ParquetOutput { file, compression } => StepKind::ParquetOutput {
            file: f(file),
            compression: o(compression, f),
        },
        StepKind::RestInput {
            url,
            method,
            headers,
            body,
            path,
            columns,
            explode,
            next,
            cursor_param,
            page_param,
            page_start,
            max_pages,
        } => StepKind::RestInput {
            url: f(url),
            method: o(method, f),
            headers: headers.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
            body: o(body, f),
            path: o(path, f),
            columns: columns.iter().map(|c| f(c)).collect(),
            explode: explode_with(explode, f),
            next: o(next, f),
            cursor_param: o(cursor_param, f),
            page_param: o(page_param, f),
            page_start: *page_start,
            max_pages: *max_pages,
        },
        StepKind::DbInput {
            url,
            query,
            table,
            incremental,
            incremental_key,
            lookback,
            nulls_every_run,
        } => StepKind::DbInput {
            url: f(url),
            query: o(query, f),
            table: o(table, f),
            incremental: o(incremental, f),
            incremental_key: incremental_key.iter().map(|c| f(c)).collect(),
            lookback: o(lookback, f),
            nulls_every_run: *nulls_every_run,
        },
        StepKind::DbSync {
            url,
            table,
            keys,
            update,
            flag,
            insert_when,
            update_when,
            delete_when,
        } => StepKind::DbSync {
            url: f(url),
            table: f(table),
            keys: keys.clone(),
            update: update.clone(),
            flag: flag.clone(),
            insert_when: f(insert_when),
            update_when: f(update_when),
            delete_when: f(delete_when),
        },
        StepKind::DbOutput {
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
        } => StepKind::DbOutput {
            url: f(url),
            table: f(table),
            truncate: *truncate,
            min_rows: *min_rows,
            work_table: work_table.as_ref().map(|s| f(s)),
            mode: *mode,
            keys: keys.iter().map(|c| f(c)).collect(),
            update: update.iter().map(|c| f(c)).collect(),
            stage: stage.as_ref().map(|s| f(s)),
            stage_url: stage_url.as_ref().map(|s| f(s)),
        },
        StepKind::Select {
            columns,
            keep_unspecified,
        } => StepKind::Select {
            keep_unspecified: *keep_unspecified,
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::Remove { columns } => StepKind::Remove {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::CopyField { from, to } => StepKind::CopyField {
            from: f(from),
            to: f(to),
        },
        StepKind::SetConstant {
            column,
            value,
            resolve,
        } => StepKind::SetConstant {
            column: f(column),
            value: if *resolve { o(value, f) } else { value.clone() },
            resolve: *resolve,
        },
        StepKind::Rename { columns } => StepKind::Rename {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Constant { columns } => StepKind::Constant {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Cast { columns } => StepKind::Cast {
            columns: columns.iter().map(|(a, t)| (f(a), *t)).collect(),
        },
        StepKind::Filter { condition } => StepKind::Filter {
            condition: f(condition),
        },
        StepKind::HopRowStatus {
            cases,
            otherwise,
            string_fields,
        } => StepKind::HopRowStatus {
            cases: cases
                .iter()
                .map(|(condition, status)| (f(condition), status.clone()))
                .collect(),
            otherwise: otherwise.clone(),
            string_fields: string_fields.clone(),
        },
        StepKind::HopYearGuard {
            field,
            year,
            footer_values,
        } => StepKind::HopYearGuard {
            field: field.clone(),
            year: f(year),
            footer_values: footer_values.clone(),
        },
        StepKind::Calc { columns } => StepKind::Calc {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Map {
            column,
            to,
            values,
            default,
        } => StepKind::Map {
            column: f(column),
            to: o(to, f),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            default: o(default, f),
        },
        StepKind::IfNull { columns, all } => StepKind::IfNull {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
            all: o(all, f),
        },
        StepKind::Sort { columns, memory } => StepKind::Sort {
            columns: columns.iter().map(|c| f(c)).collect(),
            memory: o(memory, f),
        },
        StepKind::GroupBy {
            group,
            aggregates,
            memory,
            ignore_field,
        } => StepKind::GroupBy {
            group: group.iter().map(|c| f(c)).collect(),
            aggregates: aggregates.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
            ignore_field: o(ignore_field, f),
        },
        StepKind::GroupByAll {
            group,
            aggregates,
            memory,
            line_number,
            ignore_field,
        } => StepKind::GroupByAll {
            group: group.iter().map(|c| f(c)).collect(),
            aggregates: aggregates.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
            line_number: o(line_number, f),
            ignore_field: o(ignore_field, f),
        },
        StepKind::Unique { columns } => StepKind::Unique {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::UniqueConsecutive {
            columns,
            count,
            ignore_case,
        } => StepKind::UniqueConsecutive {
            columns: columns.iter().map(|c| f(c)).collect(),
            count: o(count, f),
            ignore_case: ignore_case.iter().map(|c| f(c)).collect(),
        },
        StepKind::Join {
            left,
            right,
            keys,
            right_keys,
            how,
            memory,
        } => StepKind::Join {
            left: f(left),
            right: f(right),
            keys: keys.iter().map(|c| f(c)).collect(),
            right_keys: right_keys.iter().map(|c| f(c)).collect(),
            how: f(how),
            memory: o(memory, f),
        },
        StepKind::Lookup {
            from,
            keys,
            values,
            defaults,
            first,
            memory,
        } => StepKind::Lookup {
            first: *first,
            from: f(from),
            keys: keys.iter().map(|(a, b)| (f(a), f(b))).collect(),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            defaults: defaults.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
        },
        StepKind::Switch {
            column,
            cases,
            default,
            contains,
        } => StepKind::Switch {
            column: f(column),
            cases: cases.iter().map(|(a, b)| (f(a), f(b))).collect(),
            default: o(default, f),
            contains: *contains,
        },
        StepKind::Append { head, tail, memory } => StepKind::Append {
            head: f(head),
            tail: f(tail),
            memory: o(memory, f),
        },
        StepKind::DbLookup {
            url,
            table,
            query,
            keys,
            values,
            defaults,
            memory,
        } => StepKind::DbLookup {
            url: f(url),
            table: o(table, f),
            query: o(query, f),
            keys: keys.iter().map(|(a, b)| (f(a), f(b))).collect(),
            values: values.iter().map(|(a, b)| (f(a), f(b))).collect(),
            defaults: defaults.iter().map(|(a, b)| (f(a), f(b))).collect(),
            memory: o(memory, f),
        },
        StepKind::Split {
            column,
            separator,
            regex,
            into,
            keep,
            append,
        } => StepKind::Split {
            column: f(column),
            separator: f(separator),
            regex: *regex,
            into: into.iter().map(|c| f(c)).collect(),
            keep: *keep,
            append: *append,
        },
        StepKind::Flatten { column, into } => StepKind::Flatten {
            column: f(column),
            into: into.iter().map(|c| f(c)).collect(),
        },
        StepKind::JsonExplode {
            column,
            path,
            fields,
            number,
            keep_empty,
            keep,
        } => StepKind::JsonExplode {
            column: f(column),
            path: o(path, f),
            fields: fields.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            number: o(number, f),
            keep_empty: *keep_empty,
            keep: *keep,
        },
        StepKind::YamlFields { column, fields } => StepKind::YamlFields {
            column: f(column),
            fields: fields
                .iter()
                .map(|(name, path)| (name.clone(), f(path)))
                .collect(),
        },
        StepKind::DetectLastRow { column } => StepKind::DetectLastRow {
            column: o(column, f),
        },
        StepKind::FileExists {
            column,
            result,
            file_type,
        } => StepKind::FileExists {
            column: f(column),
            result: f(result),
            file_type: o(file_type, f),
        },
        StepKind::CloneRows {
            count,
            count_column,
            flag,
            number,
        } => StepKind::CloneRows {
            count: *count,
            count_column: o(count_column, f),
            flag: o(flag, f),
            number: o(number, f),
        },
        StepKind::SplitRows {
            column,
            separator,
            regex,
            to,
            number,
            enclosure,
        } => StepKind::SplitRows {
            column: f(column),
            separator: f(separator),
            regex: *regex,
            to: o(to, f),
            number: o(number, f),
            enclosure: enclosure.clone(),
        },
        StepKind::HopFieldSplit {
            column,
            separator,
            enclosure,
            escape,
            into,
            keep,
        } => StepKind::HopFieldSplit {
            column: f(column),
            separator: f(separator),
            enclosure: f(enclosure),
            escape: o(escape, f),
            into: into.iter().map(|v| f(v)).collect(),
            keep: *keep,
        },
        StepKind::CsvFields { columns, header } => StepKind::CsvFields {
            columns: columns.iter().map(|v| f(v)).collect(),
            header: *header,
        },
        StepKind::JsonGroup(config) => {
            StepKind::JsonGroup(Box::new(crate::json_group::JsonGroupConfig {
                output: f(&config.output),
                keys: config.keys.iter().map(|key| f(key)).collect(),
                fields: config
                    .fields
                    .iter()
                    .map(|field| crate::json_group::JsonField {
                        column: f(&field.column),
                        element: f(&field.element),
                        ..field.clone()
                    })
                    .collect(),
                block: f(&config.block),
                size: config.size.as_deref().map(&mut *f),
                ..config.as_ref().clone()
            }))
        }
        StepKind::Mask(columns) => StepKind::Mask(Box::new(
            columns
                .iter()
                .map(|c| crate::mask::MaskColumn {
                    column: f(&c.column),
                    pattern: c.pattern.as_deref().map(&mut *f),
                    prefix: f(&c.prefix),
                    suffix: f(&c.suffix),
                    ..c.clone()
                })
                .collect(),
        )),
        StepKind::Sequence {
            column,
            start,
            increment,
            max,
            reset,
        } => StepKind::Sequence {
            column: f(column),
            start: *start,
            increment: *increment,
            max: *max,
            reset: reset.iter().map(|c| f(c)).collect(),
        },
        StepKind::Pivot {
            key,
            group,
            columns,
            memory,
        } => StepKind::Pivot {
            key: f(key),
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::definition::PivotColumn {
                    name: f(&c.name),
                    key: f(&c.key),
                    value: f(&c.value),
                    aggregate: f(&c.aggregate),
                })
                .collect(),
            memory: o(memory, f),
        },
        StepKind::HopPivot {
            key,
            group,
            columns,
            memory,
        } => StepKind::HopPivot {
            key: f(key),
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::definition::PivotColumn {
                    name: f(&c.name),
                    key: f(&c.key),
                    value: f(&c.value),
                    aggregate: f(&c.aggregate),
                })
                .collect(),
            memory: o(memory, f),
        },
        StepKind::Diff {
            reference,
            compare,
            keys,
            values,
            flag,
            changes,
            keep,
            align,
            memory,
        } => StepKind::Diff {
            reference: f(reference),
            compare: f(compare),
            keys: keys.iter().map(|c| f(c)).collect(),
            values: values.iter().map(|c| f(c)).collect(),
            flag: f(flag),
            changes: o(changes, f),
            keep: keep.iter().map(|(a, b)| (f(a), f(b))).collect(),
            align: *align,
            memory: o(memory, f),
        },
        StepKind::Dimension(d) => {
            let mut p = |v: &[(String, String)]| -> Vec<(String, String)> {
                v.iter().map(|(a, b)| (f(a), f(b))).collect()
            };
            let (keys, fields, update, update_all) =
                (p(&d.keys), p(&d.fields), p(&d.update), p(&d.update_all));
            StepKind::Dimension(Box::new(crate::dimension::DimensionSpec {
                url: f(&d.url),
                table: f(&d.table),
                keys,
                fields,
                update,
                update_all,
                key: f(&d.key),
                output: o(&d.output, f),
                version: o(&d.version, f),
                valid_from: f(&d.valid_from),
                valid_to: f(&d.valid_to),
                date: o(&d.date, f),
                start: f(&d.start),
                end: f(&d.end),
            }))
        }
        StepKind::Window { group, columns } => StepKind::Window {
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::KafkaInput(k) => {
            StepKind::KafkaInput(Box::new(crate::kafka::KafkaInputOptions {
                servers: f(&k.servers),
                topic: f(&k.topic),
                ..(**k).clone()
            }))
        }
        StepKind::KafkaOutput(k) => {
            StepKind::KafkaOutput(Box::new(crate::kafka::KafkaOutputOptions {
                servers: f(&k.servers),
                topic: f(&k.topic),
                ..(**k).clone()
            }))
        }
        StepKind::DbQuery(d) => StepKind::DbQuery(Box::new(crate::db_query::DbQueryOptions {
            url: f(&d.url),
            copy_expected_rows: o(&d.copy_expected_rows, f),
            query: if d.literal_sql {
                d.query.clone()
            } else {
                f(&d.query)
            },
            ..(**d).clone()
        })),
        StepKind::IfNullType { values } => StepKind::IfNullType {
            values: values.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
        },
        StepKind::Repeat { group, columns } => StepKind::Repeat {
            group: group.iter().map(|c| f(c)).collect(),
            columns: columns
                .iter()
                .map(|c| crate::repeat::RepeatColumn {
                    to: f(&c.to),
                    from: f(&c.from),
                    take: match &c.take {
                        crate::repeat::Take::When(w) => crate::repeat::Take::When(f(w)),
                        crate::repeat::Take::HopWhen { indicator, value } => {
                            crate::repeat::Take::HopWhen {
                                indicator: f(indicator),
                                value: value.clone(),
                            }
                        }
                        t => t.clone(),
                    },
                })
                .collect(),
        },
        StepKind::Unpivot { key, columns } => StepKind::Unpivot {
            key: f(key),
            columns: columns.iter().map(|(a, b, c)| (f(a), f(b), f(c))).collect(),
        },
        StepKind::Validate { rules, all } => StepKind::Validate {
            rules: rules
                .iter()
                .map(|r| crate::validate::Rule {
                    column: f(&r.column),
                    min: o(&r.min, f),
                    max: o(&r.max, f),
                    pattern: o(&r.pattern, f),
                    not_starts_with: o(&r.not_starts_with, f),
                    not_ends_with: o(&r.not_ends_with, f),
                    message: o(&r.message, f),
                    allowed: r.allowed.iter().map(|a| f(a)).collect(),
                    ..r.clone()
                })
                .collect(),
            all: *all,
        },
        StepKind::Pass => StepKind::Pass,
        StepKind::Delay { millis } => StepKind::Delay { millis: *millis },
        StepKind::DynamicDelay {
            amount,
            scale,
            timeout_field,
            scale_field,
        } => StepKind::DynamicDelay {
            amount: *amount,
            scale: *scale,
            timeout_field: timeout_field.as_ref().map(|s| f(s)),
            scale_field: scale_field.as_ref().map(|s| f(s)),
        },
        StepKind::DetectEmpty => StepKind::DetectEmpty,
        StepKind::ToResult => StepKind::ToResult,
        StepKind::FromResult { columns } => StepKind::FromResult {
            columns: columns.clone(),
        },
        StepKind::SetVariables { columns, defaults } => StepKind::SetVariables {
            columns: columns.clone(),
            defaults: defaults.iter().map(|(k, v)| (k.clone(), f(v))).collect(),
        },
        StepKind::RunEach(r) => StepKind::RunEach(Box::new(crate::run_each::RunEachOptions {
            file: f(&r.file),
            values: r.values.iter().map(|(a, b)| (a.clone(), f(b))).collect(),
            ..(**r).clone()
        })),
        StepKind::Http(h) => {
            let url = h.url.as_deref().map(&mut *f);
            let method = h.method.as_deref().map(&mut *f);
            let content_type = h.content_type.as_deref().map(&mut *f);
            let headers = h.headers.iter().map(|(a, b)| (a.clone(), f(b))).collect();
            StepKind::Http(Box::new(crate::http::HttpOptions {
                url,
                url_column: h.url_column.clone(),
                method,
                method_column: h.method_column.clone(),
                headers,
                header_columns: h.header_columns.clone(),
                params: h.params.clone(),
                body_column: h.body_column.clone(),
                content_type,
                result: h.result.clone(),
                status: h.status.clone(),
                time: h.time.clone(),
                response_headers: h.response_headers.clone(),
                ..(**h).clone()
            }))
        }
        StepKind::PropertiesInput { file, required } => StepKind::PropertiesInput {
            file: f(file),
            required: *required,
        },
        StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex,
            subfolders,
            types,
            fail_if_none,
            content,
        } => StepKind::FileList {
            folder: f(folder),
            pattern: f(pattern),
            regex: o(regex, f),
            exclude_regex: o(exclude_regex, f),
            subfolders: *subfolders,
            types: *types,
            fail_if_none: *fail_if_none,
            content: *content,
        },
        StepKind::DataGrid {
            columns,
            rows,
            repeat,
        } => StepKind::DataGrid {
            columns: columns.clone(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|v| f(v)).collect())
                .collect(),
            repeat: *repeat,
        },
        StepKind::Abort { threshold, message } => StepKind::Abort {
            threshold: *threshold,
            message: o(message, f),
        },
        StepKind::Log {
            columns,
            limit,
            message,
        } => StepKind::Log {
            columns: columns.clone(),
            limit: *limit,
            message: o(message, f),
        },
    }
}

fn encoding(name: &Option<String>, step: &StepDef) -> Result<Option<TextEncoding>, String> {
    match name.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some(e) => e
            .parse::<TextEncoding>()
            .map(Some)
            .map_err(|_| format!("step `{}`: unknown encoding `{e}` (for example UTF-8, Shift_JIS, CP932, EUC-JP, GB18030, Big5, EUC-KR)", step.name)),
    }
}

fn delimiter(d: &Option<String>, step: &StepDef) -> Result<Option<u8>, String> {
    match d.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some("\\t" | "tab" | "\t") => Ok(Some(b'\t')),
        Some(s) if s.len() == 1 && s.is_ascii() => Ok(Some(s.as_bytes()[0])),
        Some(s) => Err(format!(
            "step `{}`: the delimiter must be one character (`,`, `;`, `|` or tab), not `{s}`",
            step.name
        )),
    }
}

pub(crate) fn open_source(
    step: &StepDef,
    input: &Endpoint,
    point: Option<crate::checkpoint::Point>,
) -> Result<Box<dyn RecordSource>, String> {
    if let StepKind::DbInput {
        url, query, table, ..
    } = &step.kind
    {
        return crate::db_step::open_source(url, query.as_deref(), table.as_deref(), point)
            .map_err(|e| format!("step `{}`: {e}", step.name));
    }
    if let StepKind::DataGrid {
        columns,
        rows,
        repeat,
    } = &step.kind
    {
        return Ok(Box::new(crate::flow::GridSource::new(
            &step.name,
            columns,
            rows.clone(),
            *repeat,
        )));
    }
    if let StepKind::KafkaInput(k) = &step.kind {
        return Ok(Box::new(
            crate::kafka::KafkaSource::open(&step.name, (**k).clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let StepKind::PropertiesInput { required, .. } = &step.kind {
        let file = input.path().expect("a file");
        return Ok(Box::new(
            crate::flow::PropertiesSource::open(file, *required)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let StepKind::FileList {
        pattern,
        regex,
        exclude_regex,
        subfolders,
        types,
        fail_if_none,
        content,
        ..
    } = &step.kind
    {
        let folder = input.path().expect("a folder");
        let err = |e: String| format!("step `{}`: {e}", step.name);
        let re = match regex {
            Some(r) => Some(regex::Regex::new(r).map_err(|e| err(format!("`regex`: {e}")))?),
            None => None,
        };
        let exclude = exclude_regex
            .as_ref()
            .map(|r| regex::Regex::new(&format!(r"\A(?:{r})\z")))
            .transpose()
            .map_err(|e| err(format!("`exclude-regex`: {e}")))?;
        let mut source = crate::flow::FileListSource::open_excluding(
            folder,
            pattern,
            re.as_ref(),
            exclude.as_ref(),
            *subfolders,
            *types,
            *fail_if_none,
        )
        .map_err(err)?;
        if *content {
            source = source.with_content();
        }
        return Ok(Box::new(source));
    }
    if let StepKind::RestInput {
        columns, explode, ..
    } = &step.kind
    {
        let o = step.kind.rest_options().expect("a rest-input step");
        let err = |e: String| format!("step `{}`: {e}", step.name);
        let mut pager = crate::rest::Pager::new(o).map_err(err)?;
        let name = input.display();
        return Ok(Box::new(
            crate::json::JsonSource::from_pages(
                name,
                Box::new(move || pager.next_page()),
                columns,
                explode,
            )
            .map_err(err)?,
        ));
    }
    let path = input.path().expect("a file input");
    let (missing_columns, minimum, expected_files, min_modified) = match &step.kind {
        StepKind::CsvInput {
            missing_columns,
            min_file_rows,
            expected_files,
            min_modified_unix,
            ..
        } => (
            missing_columns.as_ref(),
            *min_file_rows,
            expected_files.as_ref(),
            min_modified_unix.as_ref(),
        ),
        _ => (None, 0, None, None),
    };
    if let StepKind::CsvInput {
        expected_sha256,
        expected_bytes,
        ..
    } = &step.kind
    {
        let required: std::collections::BTreeSet<_> = expected_files
            .into_iter()
            .flatten()
            .map(|(name, _)| name.as_str())
            .collect();
        if let Some(hashes) = expected_sha256 {
            let names: std::collections::BTreeSet<_> =
                hashes.iter().map(|(name, _)| name.as_str()).collect();
            if required.is_empty() || names.len() != hashes.len() || names != required {
                return Err("expected-sha256 must contain exactly the expected file names".into());
            }
            for (_, hash) in hashes {
                crate::definition::parse_sha256(hash)?;
            }
        }
        if let Some(sizes) = expected_bytes {
            if expected_sha256.is_none() {
                return Err("expected-bytes requires expected-sha256".into());
            }
            let names: std::collections::BTreeSet<_> =
                sizes.iter().map(|(name, _)| name.as_str()).collect();
            if names.len() != sizes.len() || !names.is_subset(&required) {
                return Err("expected-bytes must name distinct expected files".into());
            }
        }
    }
    let cutoff = min_modified
        .map(|value| -> Result<_, String> {
            if expected_files.is_none() {
                return Err("min-modified-unix requires expected-files".into());
            }
            let seconds = value
                .parse::<u64>()
                .map_err(|_| "min-modified-unix must resolve to positive Unix seconds")?;
            if seconds == 0 {
                return Err("min-modified-unix must resolve to positive Unix seconds".into());
            }
            std::time::UNIX_EPOCH
                .checked_add(std::time::Duration::from_secs(seconds))
                .ok_or_else(|| "min-modified-unix is out of range".into())
        })
        .transpose()?;
    let check_modified = |file: &Path| -> Result<(), String> {
        if let Some(cutoff) = cutoff {
            let modified = std::fs::metadata(file)
                .and_then(|m| m.modified())
                .map_err(|e| {
                    format!(
                        "step `{}`: cannot inspect modification time of {}: {e}",
                        step.name,
                        file.display()
                    )
                })?;
            if modified < cutoff {
                return Err(format!(
                    "step `{}`: {} is older than min-modified-unix",
                    step.name,
                    file.display()
                ));
            }
        }
        Ok(())
    };
    if let Some(expected) = expected_files {
        let mut names = std::collections::BTreeSet::new();
        for (name, count) in expected {
            crate::definition::validate_expected_file_name(name)?;
            if name.contains("${") || !names.insert(name) {
                return Err(format!(
                    "step `{}`: expected file names must resolve to distinct basenames",
                    step.name
                ));
            }
            if *count < minimum {
                return Err(format!(
                    "step `{}`: expected count is below min-file-rows",
                    step.name
                ));
            }
        }
        if expected.is_empty() {
            return Err(format!(
                "step `{}`: expected-files cannot be empty",
                step.name
            ));
        }
    }
    let empty = || -> Result<Box<dyn RecordSource>, String> {
        if minimum > 0 {
            return Err(format!(
                "step `{}`: no input file arrived; at least {minimum} data rows per file required",
                step.name
            ));
        }
        Ok(Box::new(crate::flow::GridSource::new(
            &step.name,
            missing_columns.expect("optional schema"),
            Vec::new(),
            0,
        )))
    };
    let wrap = |source: Box<dyn RecordSource>, expected: Option<u64>| -> Box<dyn RecordSource> {
        if let Some(count) = expected {
            Box::new(crate::multi::MinimumRowsSource::exact(
                source, minimum, count,
            ))
        } else if minimum == 0 {
            source
        } else {
            Box::new(crate::multi::MinimumRowsSource::new(source, minimum))
        }
    };
    if !path.is_file() && crate::multi::is_pattern(path) {
        let files = if missing_columns.is_some() || expected_files.is_some() {
            crate::multi::matching_optional(path)
        } else {
            crate::multi::matching(path)
        }
        .map_err(|e| format!("step `{}`: {e}", step.name))?;
        if let Some(expected) = expected_files {
            let actual: std::collections::BTreeSet<_> = files
                .iter()
                .map(|file| {
                    file.file_name()
                        .and_then(|name| name.to_str())
                        .ok_or("CSV file name must be UTF-8")
                })
                .collect::<Result<_, _>>()?;
            let required: std::collections::BTreeSet<_> =
                expected.iter().map(|(name, _)| name.as_str()).collect();
            if actual.len() != files.len() {
                return Err(format!(
                    "step `{}`: CSV files have duplicate basenames",
                    step.name
                ));
            }
            if actual != required {
                let missing = required.difference(&actual).copied().collect::<Vec<_>>();
                let unexpected = actual.difference(&required).copied().collect::<Vec<_>>();
                return Err(format!(
                    "step `{}`: CSV file set differs; missing: {}; unexpected: {}",
                    step.name,
                    missing.join(", "),
                    unexpected.join(", ")
                ));
            }
        }
        if files.is_empty() {
            return empty();
        }
        let mut sources = Vec::new();
        for file in &files {
            check_modified(file)?;
            let source = open_file(step, file)?;
            if (minimum > 0 || expected_files.is_some()) && source.schema().fields.is_empty() {
                return Err(format!(
                    "step `{}`: {} has no columns or data rows",
                    step.name,
                    file.display()
                ));
            }
            let expected = expected_files.and_then(|items| {
                file.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| {
                        items
                            .iter()
                            .find(|(item, _)| item == name)
                            .map(|(_, count)| *count)
                    })
            });
            sources.push(wrap(source, expected));
        }
        return Ok(Box::new(
            crate::multi::MultiSource::new(sources)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        ));
    }
    if let Some(expected) = expected_files {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("CSV file name must be UTF-8")?;
        if expected.len() != 1 || expected[0].0 != name {
            return Err(format!(
                "step `{}`: CSV input file does not match expected-files",
                step.name
            ));
        }
        if !crate::workflow::checked_files(path, false)
            .map_err(|e| format!("step `{}`: {e}", step.name))?
        {
            return Err(format!(
                "step `{}`: required CSV file is missing: {name}",
                step.name
            ));
        }
    }
    if missing_columns.is_some()
        && !crate::workflow::checked_files(path, false)
            .map_err(|e| format!("step `{}`: {e}", step.name))?
    {
        return empty();
    }
    check_modified(path)?;
    let source = open_file(step, path)?;
    if expected_files.is_some() && source.schema().fields.is_empty() {
        return Err(format!(
            "step `{}`: {} has no columns or data rows",
            step.name,
            path.display()
        ));
    }
    Ok(wrap(source, expected_files.map(|files| files[0].1)))
}

/// A file input step reading `path`.
fn open_file(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    let err = |e: String| format!("step `{}`: {}: {e}", step.name, path.display());
    if !path.is_file() {
        return Err(err("the file does not exist".into()));
    }
    Ok(match &step.kind {
        StepKind::CsvInput {
            encoding: enc,
            delimiter: del,
            enclosure,
            null_values,
            expected_sha256,
            expected_bytes,
            header,
            window,
            blank_row_columns,
            file_row_number,
            quoted_empty,
            ..
        } => {
            let quote = crate::definition::csv_enclosure(enclosure.as_deref()).map_err(err)?;
            let mut options = CsvOptions {
                quote,
                encoding: encoding(enc, step)?,
                delimiter: match del.as_deref() {
                    Some(s)
                        if quote == 0
                            && s.chars().count() > 1
                            && !matches!(s, "\\t" | "tab" | "auto") =>
                    {
                        None
                    }
                    _ => delimiter(del, step)?,
                },
                separator_text: del.clone().filter(|s| {
                    quote == 0
                        && s.chars().count() > 1
                        && !matches!(s.as_str(), "\\t" | "tab" | "auto")
                }),
                blank_row_fields: blank_row_columns.map(|n| n as usize),
                quoted_empty: quoted_empty.clone(),
                header: match header {
                    None => HeaderMode::Auto,
                    Some(true) => HeaderMode::Yes,
                    Some(false) => HeaderMode::No,
                },
                ..CsvOptions::default()
            };
            if let Some(values) = null_values {
                options.null_values.clone_from(values);
            }
            let source: Box<dyn RecordSource> = if let Some(hashes) = expected_sha256 {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| err("CSV filename is not UTF-8".into()))?;
                let digest = hashes
                    .iter()
                    .find(|(key, _)| key == name)
                    .ok_or_else(|| err("missing expected digest".into()))?;
                let digest = crate::definition::parse_sha256(&digest.1).map_err(err)?;
                let size = expected_bytes
                    .as_ref()
                    .and_then(|sizes| sizes.iter().find(|(key, _)| key == name).map(|(_, n)| *n));
                Box::new(
                    CsvSource::open_verified_window(path, options, *window, digest, size)
                        .map_err(|e| err(e.message))?,
                )
            } else {
                Box::new(
                    CsvSource::open_window(path, options, *window).map_err(|e| err(e.message))?,
                )
            };
            match file_row_number {
                Some(column) => {
                    Box::new(crate::multi::NumberedSource::new(source, column).map_err(&err)?)
                }
                None => source,
            }
        }
        StepKind::ExcelInput {
            sheet,
            xlsx_calamine,
            header_row,
            range,
            ..
        } => {
            let range = range
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(|e: String| err(format!("`range`: {e}")))?;
            let options = ExcelOptions {
                range,
                xlsx_calamine: *xlsx_calamine,
                sheet: sheet.clone().map(SheetRef::Name),
                header: match header_row {
                    None => HeaderRow::Auto,
                    Some(0) => HeaderRow::None,
                    Some(n) => HeaderRow::Row(*n),
                },
                ..ExcelOptions::default()
            };
            Box::new(ExcelSource::open(path, options).map_err(|e| err(e.to_string()))?)
        }
        StepKind::JsonInput {
            format,
            path: at,
            columns,
            explode,
            ..
        } => {
            let format = crate::json::JsonFormat::parse(format.as_deref())
                .map_err(|e| format!("step `{}`: {e}", step.name))?;
            Box::new(
                crate::json::JsonSource::open(path, format, at.as_deref(), columns, explode)
                    .map_err(err)?,
            )
        }
        StepKind::ParquetInput { columns, .. } => {
            Box::new(crate::parquet::ParquetSource::open(path, columns).map_err(err)?)
        }
        StepKind::XmlInput { r#loop, fields, .. } => {
            Box::new(crate::xml::XmlSource::open(path, r#loop, fields).map_err(err)?)
        }
        _ => unreachable!("checked"),
    })
}

pub(crate) fn transform(step: &StepDef) -> Result<Option<Box<dyn Transform + Send>>, String> {
    let mem = |m: &Option<String>| -> Result<Option<usize>, String> {
        m.as_deref()
            .map(crate::spill::parse_memory)
            .transpose()
            .map_err(|e| format!("step `{}`: {e}", step.name))
    };
    Ok(match &step.kind {
        StepKind::Delay { millis } => Some(Box::new(crate::transform::Delay::new(*millis))),
        StepKind::DynamicDelay {
            amount,
            scale,
            timeout_field,
            scale_field,
        } => Some(Box::new(crate::transform::DynamicDelay::new(
            *amount,
            *scale,
            timeout_field.clone(),
            scale_field.clone(),
        ))),
        StepKind::Select {
            columns,
            keep_unspecified,
        } => Some(Box::new(
            Select::new(columns.clone()).keeping_unspecified(*keep_unspecified),
        )),
        StepKind::Remove { columns } => Some(Box::new(Remove::new(columns.clone()))),
        StepKind::CopyField { from, to } => Some(Box::new(crate::copy_field::CopyField::new(
            from.clone(),
            to.clone(),
        ))),
        StepKind::SetConstant { column, value, .. } => Some(Box::new(
            crate::set_constant::SetConstant::new(column.clone(), value.clone()),
        )),
        StepKind::Rename { columns } => Some(Box::new(Rename::new(columns.clone()))),
        StepKind::Cast { columns } => Some(Box::new(Cast::new(columns.clone()))),
        StepKind::Filter { condition } => {
            Some(Box::new(Where::new(condition).map_err(|e| {
                format!("step `{}`: condition: {e}", step.name)
            })?))
        }
        StepKind::HopRowStatus {
            cases,
            otherwise,
            string_fields,
        } => Some(Box::new(
            crate::hop_row_status::HopRowStatus::new(cases, otherwise, string_fields)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::HopYearGuard {
            field,
            year,
            footer_values,
        } => Some(Box::new(
            crate::hop_year_guard::HopYearGuard::new(field, year, footer_values)
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Calc { columns } => Some(Box::new(
            Calc::new(columns.clone()).map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Map {
            column,
            to,
            values,
            default,
        } => Some(Box::new(MapValues::new(
            column.clone(),
            to.clone(),
            values.clone(),
            default.clone(),
        ))),
        StepKind::IfNull { columns, all } => {
            Some(Box::new(IfNull::new(columns.clone(), all.clone())))
        }
        StepKind::Sort { columns, memory } => Some(Box::new(Sort::new(
            columns.iter().map(|c| sort_key(c)).collect(),
            mem(memory)?,
        ))),
        StepKind::GroupBy {
            group,
            aggregates,
            memory,
            ignore_field,
        } => Some(Box::new(
            GroupBy::new(
                group.clone(),
                aggregates
                    .iter()
                    .map(|(c, a)| {
                        Aggregate::parse(a)
                            .map(|a| (c.clone(), a))
                            .map_err(|e| format!("step `{}`: aggregates.{c}: {e}", step.name))
                    })
                    .collect::<Result<_, _>>()?,
                mem(memory)?,
            )
            .with_ignore_field(ignore_field.clone()),
        )),
        StepKind::GroupByAll {
            group,
            aggregates,
            memory,
            line_number,
            ignore_field,
        } => Some(Box::new(
            GroupByAll::new(
                group.clone(),
                aggregates
                    .iter()
                    .map(|(c, a)| {
                        Aggregate::parse(a)
                            .map(|a| (c.clone(), a))
                            .map_err(|e| format!("step `{}`: aggregates.{c}: {e}", step.name))
                    })
                    .collect::<Result<_, _>>()?,
                mem(memory)?,
                line_number.clone(),
            )
            .with_ignore_field(ignore_field.clone()),
        )),
        StepKind::Unique { columns } => Some(Box::new(Unique::new(columns.clone()))),
        StepKind::UniqueConsecutive {
            columns,
            count,
            ignore_case,
        } => Some(Box::new(
            UniqueConsecutive::new(columns.clone(), count.clone())
                .with_ignore_case(ignore_case.clone()),
        )),
        StepKind::Join {
            keys,
            right_keys,
            how,
            memory,
            ..
        } => Some(Box::new(Join::new(
            JoinType::parse(how).map_err(|e| format!("step `{}`: how: {e}", step.name))?,
            keys.clone(),
            if right_keys.is_empty() {
                keys.clone()
            } else {
                right_keys.clone()
            },
            mem(memory)?,
        ))),
        StepKind::Switch {
            column,
            cases,
            default,
            contains,
        } => Some(Box::new(crate::transform::Switch::new(
            column.clone(),
            cases.clone(),
            default.is_some(),
            *contains,
        ))),
        StepKind::Flatten { column, into } => Some(Box::new(crate::flatten::Flatten::new(
            column.clone(),
            into.clone(),
        ))),
        StepKind::Split {
            column,
            separator,
            regex,
            into,
            keep,
            append,
        } => Some(Box::new(
            crate::transform::Split::new(
                column.clone(),
                separator_of(step, separator, *regex)?,
                into.clone(),
                *keep,
            )
            .append_kept(*append),
        )),
        StepKind::DetectLastRow { column } => Some(Box::new(crate::transform::DetectLastRow::new(
            column.clone(),
        ))),
        StepKind::CloneRows {
            count,
            count_column,
            flag,
            number,
        } => Some(Box::new(crate::transform::CloneRows::new(
            *count,
            count_column.clone(),
            flag.clone(),
            number.clone(),
        ))),
        StepKind::SplitRows {
            column,
            separator,
            regex,
            to,
            number,
            enclosure,
        } => Some(Box::new(crate::transform::SplitRows::new(
            column.clone(),
            match enclosure.as_deref().and_then(|e| e.chars().next()) {
                Some(q) => crate::transform::Separator::Enclosed(separator.clone(), q),
                None => separator_of(step, separator, *regex)?,
            },
            to.clone(),
            number.clone(),
        ))),
        StepKind::JsonExplode {
            column,
            path,
            fields,
            number,
            keep_empty,
            keep,
        } => Some(Box::new(
            crate::json::JsonExplode::new(
                column.clone(),
                path.as_deref(),
                fields,
                number.clone(),
                *keep_empty,
                *keep,
            )
            .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::YamlFields { column, fields } => Some(Box::new(
            crate::json::YamlFields::new(column.clone(), fields.clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::HopFieldSplit {
            column,
            separator,
            enclosure,
            escape,
            into,
            keep,
        } => Some(Box::new(
            crate::hop_field_split::HopFieldSplit::new(
                column.clone(),
                separator.clone(),
                enclosure.clone(),
                into.clone(),
                *keep,
            )
            .with_escape(escape.clone()),
        )),
        StepKind::CsvFields { columns, header } => Some(Box::new(
            crate::transform::CsvFields::new(columns.clone(), *header),
        )),
        StepKind::JsonGroup(config) => Some(Box::new(crate::json_group::JsonGroup::new(
            config.as_ref().clone(),
        ))),
        StepKind::Mask(columns) => Some(Box::new(crate::mask::Mask::new(columns.to_vec()))),
        StepKind::Sequence {
            column,
            start,
            increment,
            max,
            reset,
        } => Some(Box::new(crate::transform::Sequence::new(
            column.clone(),
            *start,
            *increment,
            *max,
            reset.clone(),
        ))),
        StepKind::Pivot {
            key,
            group,
            columns,
            memory,
        } => Some(Box::new(crate::pivot::Pivot::new(
            key.clone(),
            group.clone(),
            columns
                .iter()
                .map(|c| {
                    Ok(crate::pivot::PivotTarget {
                        name: c.name.clone(),
                        key: c.key.clone(),
                        value: c.value.clone(),
                        func: crate::pivot::agg_fn(&c.aggregate)
                            .map_err(|e| format!("step `{}`: {}: {e}", step.name, c.name))?,
                    })
                })
                .collect::<Result<_, String>>()?,
            mem(memory)?,
        ))),
        StepKind::HopPivot {
            key,
            group,
            columns,
            memory,
        } => Some(Box::new(
            crate::pivot::Pivot::new(
                key.clone(),
                group.clone(),
                columns
                    .iter()
                    .map(|c| {
                        Ok(crate::pivot::PivotTarget {
                            name: c.name.clone(),
                            key: c.key.clone(),
                            value: c.value.clone(),
                            func: crate::pivot::agg_fn(&c.aggregate)
                                .map_err(|e| format!("step `{}`: {}: {e}", step.name, c.name))?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
                mem(memory)?,
            )
            .consecutive(),
        )),
        StepKind::Diff {
            keys,
            values,
            flag,
            changes,
            keep,
            align,
            memory,
            ..
        } => Some(Box::new(
            crate::join::Diff::new(keys.clone(), values.clone(), flag.clone(), mem(memory)?)
                .with_changes(changes.clone())
                .with_keep(keep.clone())
                .aligned(*align),
        )),
        StepKind::Dimension(d) => Some(Box::new(crate::dimension::Dimension::new((**d).clone()))),
        StepKind::KafkaOutput(k) => Some(Box::new(crate::kafka::KafkaOutput::new(
            &step.name,
            (**k).clone(),
        ))),
        StepKind::DbQuery(d) => Some(Box::new(crate::db_query::DbQuery::new(
            &step.name,
            (**d).clone(),
        ))),
        StepKind::IfNullType { values } => Some(Box::new(crate::if_null_type::IfNullType::new(
            values.clone(),
        ))),
        StepKind::Repeat { group, columns } => Some(Box::new(
            crate::repeat::Repeat::new(group.clone(), columns.clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Window { group, columns } => Some(Box::new(crate::window::Window::new(
            group.clone(),
            columns
                .iter()
                .map(|(c, f)| {
                    crate::window::WindowFn::parse(c, f)
                        .map_err(|e| format!("step `{}`: columns.{c}: {e}", step.name))
                })
                .collect::<Result<_, _>>()?,
        ))),
        StepKind::Unpivot { key, columns } => Some(Box::new(crate::pivot::Unpivot::new(
            key.clone(),
            columns.clone(),
        ))),
        StepKind::Validate { rules, all } => Some(Box::new(crate::validate::Validate::new(
            rules.clone(),
            *all,
        ))),
        StepKind::Append { memory, .. } => Some(Box::new(Append::new(mem(memory)?))),
        StepKind::Lookup {
            keys,
            values,
            defaults,
            first,
            memory,
            ..
        } => {
            let mut l = Lookup::new(keys.clone(), values.clone(), defaults.clone(), mem(memory)?);
            l.keep_first(*first);
            Some(Box::new(l))
        }
        StepKind::Constant { columns } => {
            // Several constants: one AddConstant each.
            let mut chain: Vec<Box<dyn Transform + Send>> = Vec::new();
            for (c, v) in columns {
                chain.push(Box::new(AddConstant::new(
                    c.clone(),
                    Value::Text(v.clone()),
                )));
            }
            Some(Box::new(Chain(chain)))
        }
        StepKind::RunEach(r) => Some(Box::new(crate::run_each::RunEach::new(
            &step.name,
            (**r).clone(),
        ))),
        StepKind::Http(h) => Some(Box::new(
            crate::http::Http::new(&step.name, (**h).clone())
                .map_err(|e| format!("step `{}`: {e}", step.name))?,
        )),
        StepKind::Abort { threshold, message } => Some(Box::new(crate::flow::Abort::new(
            &step.name,
            *threshold,
            message.clone(),
        ))),
        StepKind::Log {
            columns,
            limit,
            message,
        } => Some(Box::new(crate::flow::Log::new(
            &step.name,
            columns.clone(),
            *limit,
            message.clone(),
        ))),
        StepKind::DetectEmpty => Some(Box::new(crate::flow::DetectEmpty::default())),
        // Inputs and outputs pass their rows unchanged.
        _ => None,
    })
}

fn separator_of(
    step: &StepDef,
    s: &str,
    regex: bool,
) -> Result<crate::transform::Separator, String> {
    Ok(if regex {
        crate::transform::Separator::Pattern(
            regex::Regex::new(s)
                .map_err(|e| format!("step `{}`: pattern `{s}`: {e}", step.name))?,
        )
    } else {
        crate::transform::Separator::Text(s.to_string())
    })
}

/// Several transforms as one step.
struct Chain(Vec<Box<dyn Transform + Send>>);

impl Transform for Chain {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, hoppin_core::data::DataError> {
        let mut s = input.clone();
        for t in &mut self.0 {
            s = t.output_schema(&s)?;
        }
        Ok(s)
    }

    fn apply(
        &mut self,
        mut row: hoppin_core::data::Row,
    ) -> Result<crate::Outcome, hoppin_core::data::DataError> {
        // Only constants: every transform keeps the row.
        for t in &mut self.0 {
            match t.apply(row)? {
                crate::Outcome::Keep(r) => row = r,
                other => return Ok(other),
            }
        }
        Ok(crate::Outcome::Keep(row))
    }
}

/// Opens a file that an output step wrote, for reading back (`hoppin hop
/// compare`): the same encoding and delimiter, a header row.
pub fn read_output(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    if matches!(&step.kind, StepKind::CsvOutput { null_tokens, .. } if !null_tokens.is_empty())
        || matches!(&step.kind, StepKind::CsvOutput { line_ending: Some(ending), .. } if ending == "none")
        || matches!(
            &step.kind,
            StepKind::CsvOutput { header: false, .. }
                | StepKind::CsvOutput { footer: true, .. }
                | StepKind::CsvOutput {
                    ending_line: Some(_),
                    ..
                }
        )
    {
        return Err(format!(
            "step `{}`: automatic output comparison requires a CSV header, record terminator and no footer, ending line or per-field null tokens",
            step.name
        ));
    }
    let kind = match &step.kind {
        StepKind::CsvOutput {
            null_token,
            encoding,
            delimiter,
            enclosure,
            header,
            ..
        } => StepKind::CsvInput {
            window: Default::default(),
            missing_columns: None,
            blank_row_columns: None,
            file_row_number: None,
            quoted_empty: None,
            min_file_rows: 0,
            expected_files: None,
            expected_sha256: None,
            expected_bytes: None,
            min_modified_unix: None,
            headers: Vec::new(),
            file: String::new(),
            encoding: encoding.clone(),
            delimiter: delimiter.clone().or_else(|| Some(",".into())),
            enclosure: enclosure.clone(),
            null_values: null_token.as_ref().map(|token| vec![token.clone()]),
            header: Some(*header),
        },
        StepKind::ExcelOutput { .. } => StepKind::ExcelInput {
            headers: Vec::new(),
            file: String::new(),
            xlsx_calamine: false,
            sheet: None,
            header_row: Some(1),
            range: None,
        },
        StepKind::JsonOutput { format, .. } => StepKind::JsonInput {
            headers: Vec::new(),
            file: String::new(),
            format: format.clone(),
            path: None,
            columns: Vec::new(),
            explode: Default::default(),
        },
        StepKind::ParquetOutput { .. } => StepKind::ParquetInput {
            headers: Vec::new(),
            file: String::new(),
            columns: Vec::new(),
        },
        other => {
            return Err(format!(
                "step `{}`: reading back a {} step is not supported",
                step.name,
                other.type_name()
            ));
        }
    };
    let reader = StepDef {
        name: step.name.clone(),
        kind,
        note: None,
    };
    open_source(&reader, &Endpoint::File(path.to_path_buf()), None)
}

/// The same definition writing to `path` instead (its one file output).
pub fn with_output_file(def: &PipelineDef, path: &Path) -> Result<PipelineDef, String> {
    let mut def = def.clone();
    let outputs: Vec<usize> = (0..def.steps.len())
        .filter(|&i| def.steps[i].kind.is_output())
        .collect();
    let [i] = outputs[..] else {
        return Err(format!(
            "the pipeline has {} outputs; comparing needs exactly one",
            outputs.len()
        ));
    };
    let step = &mut def.steps[i];
    match &mut step.kind {
        StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file }
        | StepKind::JsonOutput { file, .. }
        | StepKind::JsonGroupFile { file, .. }
        | StepKind::XmlOutput { file, .. }
        | StepKind::ParquetOutput { file, .. } => {
            *file = path.to_string_lossy().into_owned();
            Ok(def)
        }
        other => Err(format!(
            "the output step (`{}`) is {}; only file outputs can be redirected",
            step.name,
            other.type_name()
        )),
    }
}
