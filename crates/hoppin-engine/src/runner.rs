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
use hoppin_csv::{CsvOptions, CsvSource, HeaderMode, StructuredSource};
use hoppin_encoding::TextEncoding;
use hoppin_excel::{ExcelOptions, ExcelSource, HeaderRow, SheetRef, SheetSelection};

mod capture;
mod prepare;
mod sources;
mod substitute;
mod transforms;

pub(crate) use capture::CachedSource;
pub use capture::{BoundedCapture, CachedRows, Capture, Captured, LocalPreview};
pub use prepare::lookup_table_step;
use prepare::{expand, own_functions, prepare, with_files, write_out_functions};
pub(crate) use sources::open_source;
pub use sources::{read_output, with_output_file};
pub(crate) use substitute::referenced;
use substitute::{Values, map_text};
pub(crate) use transforms::transform;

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
    /// Collect content-bound quality holds, or recheck previously approved
    /// exceptions. The caller authenticates and persists its decisions.
    pub quality_review: Option<std::sync::Arc<crate::reliability::QualityReview>>,
    /// Typed, pinned reference inputs actually consumed, including failed reads.
    pub reference_trace: Option<std::sync::Arc<crate::reference::ReferenceTrace>>,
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
    pub references: Vec<crate::reference::ReferenceUse>,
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
    /// Why rows were rejected, by column and kind of problem.
    pub reasons: Vec<Reason>,
}

/// Rows rejected for one kind of problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub column: Option<String>,
    /// The message with the values taken out; `(other reasons)` after
    /// [`MAX_REASONS`] kinds.
    pub reason: String,
    pub rows: u64,
}

/// Kinds of problem counted apart in one step.
pub const MAX_REASONS: usize = 20;

impl StepReport {
    /// Counts a rejected row.
    pub(crate) fn reject(&mut self, column: Option<&str>, reason: &str) {
        self.rejected += 1;
        let (mut column, mut reason) = (column.map(str::to_string), without_values(reason));
        let same = |r: &Reason, column: &Option<String>, reason: &str| {
            r.column == *column && r.reason == reason
        };
        if !self.reasons.iter().any(|r| same(r, &column, &reason))
            && self.reasons.len() >= MAX_REASONS
        {
            (column, reason) = (None, "(other reasons)".into());
        }
        match self.reasons.iter_mut().find(|r| same(r, &column, &reason)) {
            Some(r) => r.rows += 1,
            None => self.reasons.push(Reason {
                column,
                reason,
                rows: 1,
            }),
        }
    }
}

/// A message with what it quotes (values, mostly) replaced, so that rows
/// with the same problem count together.
fn without_values(reason: &str) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut chars = reason.chars();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '`' || c == '"' {
            let mut escaped = false;
            for d in chars.by_ref() {
                if d == c && !escaped {
                    break;
                }
                escaped = d == '\\' && !escaped;
            }
            out.push('…');
            out.push(c);
        }
    }
    out
}

/// A checked plan: the steps in run order with every `${...}` replaced, the
/// links between them and the columns each step produces.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<StepDef>,
    pub base_dir: PathBuf,
    /// The pipeline's functions, those of its files included. The steps'
    /// expressions have their calls written out already.
    pub functions: Vec<(String, String)>,
    pub links: Vec<HopDef>,
    /// Steps that deal rows out in turn instead of copying.
    pub distribute: Vec<String>,
    pub inputs: Vec<(String, Endpoint)>,
    pub outputs: Vec<(String, Endpoint)>,
    /// Columns each step produces (for an output: the columns it writes),
    /// same order as `steps`.
    pub schemas: Vec<Schema>,
    /// How each step will do its work, where it has something to say (a
    /// `sql` step: with or without SQLite).
    pub how: Vec<Option<String>>,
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
    let functions = own_functions(&expanded, &mut sub);
    let files: Vec<String> = expanded.function_files.iter().map(|f| sub(f)).collect();
    let mut steps: Vec<StepDef> = expanded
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
    let functions = with_files(functions, &files, &opts.base_dir, &values)?;
    write_out_functions(&mut steps, &functions)?;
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
        && opts.quality_review.is_none()
        && let Some(result) = crate::snowflake_pushdown::try_run(&plan, opts)?
    {
        return Ok(result);
    }
    if let Some(review) = &opts.quality_review {
        if plan
            .steps
            .iter()
            .any(|s| s.kind.writes() && !s.kind.is_output())
        {
            return Err(
                "quality review requires deferred outputs; immediate side effects cannot be paused"
                    .into(),
            );
        }
        let mut resolved = def.clone();
        resolved.steps = plan.steps.clone();
        resolved.parameters.clear();
        resolved.functions = plan.functions.clone();
        resolved.function_files.clear();
        resolved.hops = plan.links.clone();
        let base = hoppin_core::paths::canonicalize(&plan.base_dir)
            .map_err(|e| format!("quality review base directory: {e}"))?;
        let binding =
            serde_json::to_string(&(resolved.to_toml(), base)).map_err(|e| e.to_string())?;
        review.bind(&binding)?;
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
            quality_review: opts.quality_review.clone(),
            reference_trace: opts.reference_trace.clone(),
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
                            } | StepKind::JsonBlockFile {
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
