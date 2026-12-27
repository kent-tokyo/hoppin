//! Apache Hop projects: what it takes to move them, and importing their
//! files (feature `hop`).
//!
//! ```no_run
//! use hoppin::hop::{self, Definition};
//! use hoppin::pipeline::RunOptions;
//!
//! let imported = hop::import("sales.hpl", &[])?;
//! for note in &imported.notes {
//!     eprintln!("check: {note}");
//! }
//! if let Definition::Pipeline(pipeline) = &imported.definition {
//!     let report = pipeline.run(&RunOptions::new())?;
//!     println!("{} rows written", report.rows_written);
//! }
//! # Ok::<(), hoppin::Error>(())
//! ```

use std::path::{Path, PathBuf};

use hoppin_hop::model::Kind;
use hoppin_hop::{HopFile, analyze as report};

use super::Error;
use super::pipeline::{Pipeline, folder_of};
use super::workflow::Workflow;

/// An imported pipeline or workflow.
#[derive(Debug, Clone)]
pub enum Definition {
    Pipeline(Pipeline),
    Workflow(Workflow),
}

impl Definition {
    /// The definition as text, ready to save.
    pub fn to_toml(&self) -> String {
        match self {
            Definition::Pipeline(p) => p.to_toml(),
            Definition::Workflow(w) => w.to_toml(),
        }
    }
}

/// The result of [`import`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Imported {
    /// Relative paths in it start from the folder of the Hop file.
    pub definition: Definition,
    /// Settings that were not carried over or that behave differently.
    pub notes: Vec<String>,
    /// The Hop files a workflow runs, relative to its folder unless
    /// absolute. The definition expects each of them imported and saved
    /// under [`imported_name`].
    pub runs: Vec<PathBuf>,
}

/// Converts one `.hpl` or `.hwf` file and writes nothing. `env_files` are Hop
/// environment files whose variables become parameters.
pub fn import(path: impl AsRef<Path>, env_files: &[PathBuf]) -> Result<Imported, Error> {
    let path = path.as_ref();
    let file = HopFile::read(path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
    let base_dir = folder_of(path);
    match file.kind {
        Kind::Pipeline => {
            let i = hoppin_hop::import::import(path, env_files).map_err(Error::new)?;
            Ok(Imported {
                definition: Definition::Pipeline(Pipeline::imported(i.definition, base_dir)),
                notes: i.notes,
                runs: Vec::new(),
            })
        }
        Kind::Workflow => {
            let i = hoppin_hop::import_wf::import_workflow(path, env_files).map_err(Error::new)?;
            Ok(Imported {
                definition: Definition::Workflow(Workflow::imported(i.definition, base_dir)),
                notes: i.notes,
                runs: i.runs,
            })
        }
    }
}

/// The file name an imported Hop file is expected under: `sales.hpl` gives
/// `sales.hoppin.toml`.
pub fn imported_name(file: &str) -> String {
    hoppin_hop::import_wf::imported_name(file)
}

/// How ready a Hop file is for this version of Hoppin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Readiness {
    /// Converts, and nothing is left out.
    Ready,
    /// Converts, but some settings need checking.
    ReadyWithWarnings,
    /// Its steps are supported, but a setting stops the import or needs a
    /// manual change.
    Partial,
    /// Needs a later version of Hoppin.
    Planned,
    /// Needs a rewrite, or a plugin that is not planned.
    Unsupported,
}

/// What [`analyze`] says about one file.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FileReport {
    /// Relative to the project folder.
    pub path: PathBuf,
    pub is_workflow: bool,
    pub readiness: Readiness,
    /// Why it is not simply ready.
    pub notes: Vec<String>,
    /// Settings to check, such as undefined variables and missing files.
    pub warnings: Vec<String>,
}

/// The result of [`analyze`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Analysis {
    pub files: Vec<FileReport>,
    /// Files that could not be read, with the reasons.
    pub unreadable: Vec<(PathBuf, String)>,
}

/// Reads a Hop project folder, or a single file, and says how ready each
/// pipeline and workflow is. Nothing is changed or run. `env_files` are Hop
/// environment files whose variables count as defined.
pub fn analyze(path: impl AsRef<Path>, env_files: &[PathBuf]) -> Result<Analysis, Error> {
    let r = report::analyze(path.as_ref(), env_files).map_err(Error::new)?;
    Ok(Analysis {
        files: r
            .files
            .into_iter()
            .map(|f| FileReport {
                path: f.path,
                is_workflow: f.kind == Kind::Workflow,
                readiness: match f.status {
                    report::Status::Ready => Readiness::Ready,
                    report::Status::ReadyWithWarnings => Readiness::ReadyWithWarnings,
                    report::Status::Partial => Readiness::Partial,
                    report::Status::Planned => Readiness::Planned,
                    report::Status::Unsupported => Readiness::Unsupported,
                },
                notes: f.status_notes,
                warnings: f.warnings,
            })
            .collect(),
        unreadable: r
            .unreadable
            .into_iter()
            .map(|u| (u.path, u.error))
            .collect(),
    })
}
