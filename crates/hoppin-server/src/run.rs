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

mod execute;
mod jobs;
mod listing;
mod preview;
pub use execute::run;
use execute::{Watch, declared, definition_of, options, run_with, settle};
pub(crate) use jobs::start_quality_review;
use jobs::{Job, RunSettings, job, jobs, start_job};
pub use jobs::{
    RunStatus, cancel, is_running, rejected_file, start, start_profiled, start_triggered, status,
};
pub(crate) use jobs::{STARTED_BY, file_running, start_file, start_scheduled};
use listing::kind_of;
pub(crate) use listing::of_files;
pub use listing::{
    RunEntry, RunList, again, history, history_upto, latest, pipeline_of, resume, runs_csv,
};
pub use preview::{
    Column, PREVIEW_ROWS, PreviewAnswer, PreviewRequest, RouteRows, preview, preview_local,
};
use preview::{cut, links, sink_file, writes_while_running};

mod debug_cache;
mod debug_session;
pub use debug_cache::{
    CacheAnswer, CacheRequest, ReplayRequest, cache_inputs, clear_cache, replay_cached, replay_to,
};
pub use debug_session::{
    DebugRequest, DebugStarted, DebugStatus, cancel_debug, debug_status, resume_debug, start_debug,
};

/// Body of `POST /api/pipeline/run`.
#[derive(Debug, Deserialize)]
pub struct RunRequest {
    pub pipeline: Pipeline,
    #[serde(default)]
    pub profile_steps: bool,
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_review: Option<crate::quality::Waiting>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<hoppin_engine::reference::ReferenceUse>,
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
    /// Quality exceptions wait for an authenticated decision; no output committed.
    AwaitingReview,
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

#[cfg(test)]
#[path = "../tests/unit/run_tests.rs"]
mod tests;
