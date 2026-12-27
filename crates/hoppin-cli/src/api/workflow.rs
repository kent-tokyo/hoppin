//! Workflows: run pipelines and other actions in sequence (feature
//! `pipeline`).
//!
//! ```no_run
//! use hoppin::pipeline::RunOptions;
//! use hoppin::workflow::Workflow;
//!
//! let report = Workflow::open("nightly.hoppin.toml")?.run(&RunOptions::new())?;
//! if !report.succeeded {
//!     for action in report.actions.iter().filter(|a| !a.succeeded) {
//!         eprintln!("{}: {}", action.name, action.message);
//!     }
//! }
//! # Ok::<(), hoppin::Error>(())
//! ```

use std::path::{Path, PathBuf};
use std::time::Duration;

use hoppin_engine::design;
use hoppin_engine::workflow::{self, WorkflowDef};

use super::Error;
use super::pipeline::{Finding, RunOptions, findings, folder_of, read_text};

/// A workflow definition.
#[derive(Debug, Clone)]
pub struct Workflow {
    def: WorkflowDef,
    base_dir: PathBuf,
}

impl Workflow {
    /// Reads a definition file. Relative paths in it start from its folder.
    pub fn open(path: impl AsRef<Path>) -> Result<Workflow, Error> {
        let path = path.as_ref();
        let text = read_text(path)?;
        let def = parse(&text).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        Ok(Workflow {
            def,
            base_dir: folder_of(path),
        })
    }

    /// Reads a definition from text. Relative paths in it start from
    /// `base_dir`.
    pub fn parse(toml: &str, base_dir: impl Into<PathBuf>) -> Result<Workflow, Error> {
        Ok(Workflow {
            def: parse(toml).map_err(Error::new)?,
            base_dir: base_dir.into(),
        })
    }

    #[cfg(feature = "hop")]
    pub(super) fn imported(def: WorkflowDef, base_dir: PathBuf) -> Workflow {
        Workflow { def, base_dir }
    }

    /// The `name` in the definition; empty when it has none.
    pub fn name(&self) -> &str {
        &self.def.name
    }

    /// The definition as text, ready to save.
    pub fn to_toml(&self) -> String {
        self.def.to_toml()
    }

    /// Likely mistakes in the design, such as a failure that the result
    /// hides. Nothing is run.
    pub fn check(&self, options: &RunOptions) -> Result<Vec<Finding>, Error> {
        let opts = options.engine(&self.base_dir)?;
        Ok(findings(design::check_workflow(&self.def, &opts)))
    }

    /// Runs the workflow. One that ran and ended in failure is `Ok` with
    /// [`WorkflowReport::succeeded`] `false`; `Err` means it could not be
    /// run.
    pub fn run(&self, options: &RunOptions) -> Result<WorkflowReport, Error> {
        workflow::run(&self.def, &options.engine(&self.base_dir)?)
            .map(WorkflowReport::from)
            .map_err(Error::new)
    }
}

fn parse(toml: &str) -> Result<WorkflowDef, String> {
    if !workflow::is_workflow(toml) && hoppin_engine::definition::parse(toml).is_ok() {
        return Err("this is a pipeline; open it with hoppin::pipeline::Pipeline".into());
    }
    workflow::parse(toml)
}

/// What a workflow run did.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[must_use = "the workflow may have failed"]
pub struct WorkflowReport {
    pub succeeded: bool,
    /// In the order they ran, with those of child workflows.
    pub actions: Vec<ActionReport>,
    pub elapsed: Duration,
}

/// What one action did.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ActionReport {
    pub name: String,
    /// The action's `type`, such as `pipeline`.
    pub kind: String,
    pub succeeded: bool,
    /// A summary, or the error.
    pub message: String,
    pub elapsed: Duration,
    /// How many workflows this one is inside of (0: the one that was run).
    pub depth: usize,
}

impl From<workflow::WorkflowResult> for WorkflowReport {
    fn from(r: workflow::WorkflowResult) -> WorkflowReport {
        WorkflowReport {
            succeeded: r.ok,
            elapsed: r.elapsed,
            actions: r
                .actions
                .into_iter()
                .map(|a| ActionReport {
                    name: a.name,
                    kind: a.kind.to_string(),
                    succeeded: a.ok,
                    message: a.message,
                    elapsed: a.elapsed,
                    depth: a.depth,
                })
                .collect(),
        }
    }
}
