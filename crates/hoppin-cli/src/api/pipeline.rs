//! Pipelines: read, check and run a definition file (feature `pipeline`).
//!
//! ```no_run
//! use hoppin::pipeline::{Pipeline, RunOptions};
//!
//! let pipeline = Pipeline::open("sales.hoppin.toml")?;
//! let report = pipeline.run(&RunOptions::new().param("YM", "202611"))?;
//! println!("{} read, {} written", report.rows_read, report.rows_written);
//! # Ok::<(), hoppin::Error>(())
//! ```
//!
//! A run blocks until it has ended and starts its own threads and Tokio
//! runtime. From asynchronous code, call it in
//! `tokio::task::spawn_blocking`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use hoppin_engine::definition::{self, PipelineDef};
use hoppin_engine::{checkpoint, design, runner, workflow};

use super::Error;
use super::data::{Rejected, Schema, Value};

/// How to run a pipeline or a workflow. The defaults are those of
/// `hoppin run`.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    params: Vec<(String, String)>,
    env_files: Vec<PathBuf>,
    ignore_env: bool,
    full: bool,
    fail_on_rejected: bool,
    reject_file: Option<PathBuf>,
    cancel: Option<Arc<AtomicBool>>,
}

impl RunOptions {
    pub fn new() -> RunOptions {
        RunOptions::default()
    }

    /// The value of `${name}`. It wins over environment variables,
    /// environment files and the defaults in the definition.
    pub fn param(mut self, name: impl Into<String>, value: impl Into<String>) -> RunOptions {
        self.params.push((name.into(), value.into()));
        self
    }

    /// Reads more values from a file of `NAME=VALUE` lines. They are used
    /// after environment variables and before the defaults.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> RunOptions {
        self.env_files.push(path.into());
        self
    }

    /// Whether `${NAME}` may come from the environment variables of this
    /// process (default: yes).
    pub fn use_env(mut self, yes: bool) -> RunOptions {
        self.ignore_env = !yes;
        self
    }

    /// Makes incremental inputs read every row, not only those after the
    /// saved checkpoint.
    pub fn full(mut self, yes: bool) -> RunOptions {
        self.full = yes;
        self
    }

    /// Writes nothing and fails when any row is rejected.
    pub fn fail_on_rejected(mut self, yes: bool) -> RunOptions {
        self.fail_on_rejected = yes;
        self
    }

    /// Writes every rejected row to this CSV file. The report holds only
    /// the first ones.
    pub fn reject_file(mut self, path: impl Into<PathBuf>) -> RunOptions {
        self.reject_file = Some(path.into());
        self
    }

    /// Set the flag to `true` from another thread to stop the run. A
    /// pipeline then writes nothing and ends with an error; a workflow stops
    /// before its next action.
    pub fn cancel_flag(mut self, flag: Arc<AtomicBool>) -> RunOptions {
        self.cancel = Some(flag);
        self
    }

    pub(super) fn engine(&self, base_dir: &Path) -> Result<runner::RunOptions, Error> {
        let mut env_file = Vec::new();
        for f in &self.env_files {
            env_file.extend(runner::read_env_file(f).map_err(Error::new)?);
        }
        Ok(runner::RunOptions {
            base_dir: base_dir.to_path_buf(),
            params: self.params.clone(),
            use_env: !self.ignore_env,
            env_file,
            full: self.full,
            cancel: self.cancel.clone(),
            reject_file: self.reject_file.clone(),
            fail_on_rejected: self.fail_on_rejected,
            ..runner::RunOptions::default()
        })
    }
}

/// A pipeline definition.
#[derive(Debug, Clone)]
pub struct Pipeline {
    def: PipelineDef,
    base_dir: PathBuf,
    state_file: Option<PathBuf>,
}

impl Pipeline {
    /// Reads a definition file. Relative paths in it start from its folder,
    /// and incremental inputs keep their checkpoints next to it.
    pub fn open(path: impl AsRef<Path>) -> Result<Pipeline, Error> {
        let path = path.as_ref();
        let text = read_text(path)?;
        let def = parse(&text).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        Ok(Pipeline {
            def,
            base_dir: folder_of(path),
            state_file: Some(checkpoint::state_file(path)),
        })
    }

    /// Reads a definition from text. Relative paths in it start from
    /// `base_dir`. Without a file there is no place for checkpoints, so
    /// incremental inputs fail.
    pub fn parse(toml: &str, base_dir: impl Into<PathBuf>) -> Result<Pipeline, Error> {
        Ok(Pipeline {
            def: parse(toml).map_err(Error::new)?,
            base_dir: base_dir.into(),
            state_file: None,
        })
    }

    #[cfg(feature = "hop")]
    pub(super) fn imported(def: PipelineDef, base_dir: PathBuf) -> Pipeline {
        Pipeline {
            def,
            base_dir,
            state_file: None,
        }
    }

    /// The `name` in the definition; empty when it has none.
    pub fn name(&self) -> &str {
        &self.def.name
    }

    /// The definition as text, ready to save.
    pub fn to_toml(&self) -> String {
        self.def.to_toml()
    }

    /// Opens the inputs and works out every step's columns, like
    /// `hoppin run --check`. Nothing is written.
    pub fn check(&self, options: &RunOptions) -> Result<PipelineCheck, Error> {
        let opts = self.engine(options)?;
        let plan = runner::plan(&self.def, &opts).map_err(Error::new)?;
        Ok(PipelineCheck {
            steps: plan
                .steps
                .iter()
                .zip(plan.schemas)
                .map(|(step, columns)| StepColumns {
                    name: step.name.clone(),
                    kind: step.kind.type_name().to_string(),
                    columns,
                })
                .collect(),
            findings: findings(design::check_pipeline(&self.def, &opts)),
        })
    }

    /// Runs the pipeline. Outputs appear only when every step has finished.
    ///
    /// Rows that a step could not accept do not make the run fail: look at
    /// [`RunReport::rows_rejected`], or use
    /// [`RunOptions::fail_on_rejected`].
    pub fn run(&self, options: &RunOptions) -> Result<RunReport, Error> {
        runner::run(&self.def, &self.engine(options)?)
            .map(RunReport::from)
            .map_err(Error::new)
    }

    /// Runs the pipeline and returns the rows of the output step `output`
    /// instead of writing them. Other output steps still write. All rows are
    /// held in memory.
    pub fn collect(&self, output: &str, options: &RunOptions) -> Result<Collected, Error> {
        let outputs: Vec<&str> = self
            .def
            .steps
            .iter()
            .filter(|s| s.kind.is_output())
            .map(|s| s.name.as_str())
            .collect();
        if !outputs.contains(&output) {
            return Err(Error::new(format!(
                "`{output}` is not an output step of this pipeline (output steps: {})",
                outputs.join(", ")
            )));
        }
        let capture = Arc::new(runner::Capture::new(output));
        let opts = runner::RunOptions {
            capture: Some(capture.clone()),
            ..self.engine(options)?
        };
        let report = runner::run(&self.def, &opts).map_err(Error::new)?.into();
        let schema = capture.schema.lock().expect("capture").take();
        let rows = std::mem::take(&mut *capture.rows.lock().expect("capture"));
        Ok(Collected {
            schema: schema.unwrap_or_default(),
            rows,
            report,
        })
    }

    fn engine(&self, options: &RunOptions) -> Result<runner::RunOptions, Error> {
        Ok(runner::RunOptions {
            state_file: self.state_file.clone(),
            ..options.engine(&self.base_dir)?
        })
    }
}

fn parse(toml: &str) -> Result<PipelineDef, String> {
    if workflow::is_workflow(toml) {
        return Err("this is a workflow; open it with hoppin::workflow::Workflow".into());
    }
    definition::parse(toml)
}

pub(super) fn read_text(path: &Path) -> Result<String, Error> {
    std::fs::read_to_string(path)
        .map_err(|e| Error::new(format!("cannot read {}: {e}", path.display())))
}

pub(super) fn folder_of(file: &Path) -> PathBuf {
    file.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// What [`Pipeline::check`] found.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PipelineCheck {
    /// In the order they run.
    pub steps: Vec<StepColumns>,
    /// Likely mistakes in the design. They do not stop a run.
    pub findings: Vec<Finding>,
}

/// The columns a step produces.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StepColumns {
    pub name: String,
    /// The step's `type`, such as `csv-input`.
    pub kind: String,
    pub columns: Schema,
}

/// A likely mistake in the design of a pipeline or workflow. Findings that
/// the definition lists in `accept-findings` are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// `true`: some run gives a wrong result. `false`: fine if it is meant
    /// that way.
    pub is_warning: bool,
    /// A fixed name for this kind of problem.
    pub code: String,
    /// The step or action it is about.
    pub at: String,
    pub message: String,
}

pub(super) fn findings(found: Vec<design::Finding>) -> Vec<Finding> {
    found
        .into_iter()
        .filter(|f| !f.accepted)
        .map(|f| Finding {
            is_warning: f.level == design::Level::Warning,
            code: f.code.to_string(),
            at: f.at,
            message: f.message,
        })
        .collect()
}

/// What a pipeline run did.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[must_use = "rows may have been rejected"]
pub struct RunReport {
    pub rows_read: u64,
    pub rows_written: u64,
    /// Rows that filters left out.
    pub rows_left_out: u64,
    /// Rows that a step could not accept and no `error` route took.
    pub rows_rejected: u64,
    /// The first rejected rows, with the reasons.
    pub rejects: Vec<Rejected>,
    pub elapsed: Duration,
    /// In the order they run.
    pub steps: Vec<StepReport>,
}

/// Row counts of one step.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StepReport {
    pub name: String,
    /// The step's `type`, such as `csv-input`.
    pub kind: String,
    pub rows_in: u64,
    pub rows_out: u64,
    pub rows_left_out: u64,
    pub rows_rejected: u64,
    pub to_false_route: u64,
    pub to_error_route: u64,
}

impl From<runner::RunResult> for RunReport {
    fn from(r: runner::RunResult) -> RunReport {
        RunReport {
            rows_read: r.report.read,
            rows_written: r.report.written,
            rows_left_out: r.report.skipped,
            rows_rejected: r.report.rejected,
            rejects: r.report.rejects,
            elapsed: r.report.elapsed,
            steps: r
                .steps
                .into_iter()
                .map(|s| StepReport {
                    name: s.name,
                    kind: s.kind.to_string(),
                    rows_in: s.rows_in,
                    rows_out: s.rows_out,
                    rows_left_out: s.skipped,
                    rows_rejected: s.rejected,
                    to_false_route: s.to_false,
                    to_error_route: s.to_error,
                })
                .collect(),
        }
    }
}

/// Rows kept in memory by [`Pipeline::collect`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Collected {
    pub schema: Schema,
    /// One value per column of `schema`.
    pub rows: Vec<Vec<Value>>,
    pub report: RunReport,
}
