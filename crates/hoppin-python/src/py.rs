//! The `_hoppin` module: run a definition file, run a definition given as
//! TOML text (or keep its output rows in memory), check one, and import
//! Apache Hop files. Every run releases the GIL. The Python package
//! (`python/hoppin`) builds pipelines and tables on top of them.

use std::path::{Path, PathBuf};

use hoppin_core::data::Value;
use hoppin_engine::definition;
use hoppin_engine::runner::{self, RunOptions, RunResult};
use hoppin_engine::workflow::{self, WorkflowResult};
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

create_exception!(
    hoppin,
    HoppinError,
    PyException,
    "A run or a definition failed."
);

pub(crate) fn err(e: String) -> PyErr {
    HoppinError::new_err(e)
}

/// Options shared by the run functions.
pub(crate) fn options(
    base_dir: PathBuf,
    params: Option<Vec<(String, String)>>,
    env_file: Option<PathBuf>,
    full: bool,
) -> Result<RunOptions, String> {
    let env_file = match env_file {
        Some(f) => runner::read_env_file(&f)?,
        None => Vec::new(),
    };
    Ok(RunOptions {
        base_dir,
        params: params.unwrap_or_default(),
        use_env: true,
        env_file,
        full,
        ..RunOptions::default()
    })
}

fn folder_of(file: &Path) -> PathBuf {
    file.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

enum Outcome {
    Pipeline(Box<RunResult>),
    Workflow(WorkflowResult),
}

/// Runs a pipeline or workflow definition file (`hoppin run`).
#[pyfunction]
#[pyo3(signature = (path, params=None, env_file=None, full=false, fail_on_rejected=false))]
fn run_file(
    py: Python<'_>,
    path: PathBuf,
    params: Option<Vec<(String, String)>>,
    env_file: Option<PathBuf>,
    full: bool,
    fail_on_rejected: bool,
) -> PyResult<Py<PyAny>> {
    let outcome = py
        .detach(|| -> Result<Outcome, String> {
            let src = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let opts = options(folder_of(&path), params, env_file, full)?;
            if workflow::is_workflow(&src) {
                let def = workflow::parse(&src).map_err(|e| format!("{}: {e}", path.display()))?;
                return workflow::run(&def, &opts).map(Outcome::Workflow);
            }
            let mut def = definition::read(&path)?;
            def.fail_on_rejected |= fail_on_rejected;
            let opts = RunOptions {
                state_file: Some(hoppin_engine::checkpoint::state_file(&path)),
                ..opts
            };
            runner::run(&def, &opts).map(|r| Outcome::Pipeline(Box::new(r)))
        })
        .map_err(err)?;
    match outcome {
        Outcome::Pipeline(r) => pipeline_result(py, &r),
        Outcome::Workflow(r) => workflow_result(py, &r),
    }
}

/// Runs a pipeline definition given as TOML text; relative paths are
/// relative to `base_dir`.
#[pyfunction]
#[pyo3(signature = (src, base_dir, params=None, fail_on_rejected=false))]
fn run_toml(
    py: Python<'_>,
    src: String,
    base_dir: PathBuf,
    params: Option<Vec<(String, String)>>,
    fail_on_rejected: bool,
) -> PyResult<Py<PyAny>> {
    let r = py
        .detach(|| -> Result<RunResult, String> {
            let mut def = definition::parse(&src)?;
            def.fail_on_rejected |= fail_on_rejected;
            runner::run(&def, &options(base_dir, params, None, false)?)
        })
        .map_err(err)?;
    pipeline_result(py, &r)
}

/// A step's name, type and columns (name, type).
type StepColumns = (String, String, Vec<(String, String)>);

/// Checks a pipeline definition given as TOML text and returns the columns
/// after each step: `[(step, type, [(column, type)])]`.
#[pyfunction]
#[pyo3(signature = (src, base_dir, params=None))]
fn check_toml(
    py: Python<'_>,
    src: String,
    base_dir: PathBuf,
    params: Option<Vec<(String, String)>>,
) -> PyResult<Vec<StepColumns>> {
    py.detach(|| -> Result<_, String> {
        let def = definition::parse(&src)?;
        let plan = runner::plan(&def, &options(base_dir, params, None, false)?)?;
        Ok(plan
            .steps
            .iter()
            .zip(&plan.schemas)
            .map(|(s, schema)| {
                let cols = schema
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.to_string()))
                    .collect();
                (s.name.clone(), s.kind.type_name().to_string(), cols)
            })
            .collect())
    })
    .map_err(err)
}

/// One file `import_hop` converted: `(hop_file, definition_file, kind,
/// toml, notes)`.
type ImportedFile = (PathBuf, PathBuf, String, String, Vec<String>);

/// What `import_hop` returns: the files and the problems.
type ImportedHop = (Vec<ImportedFile>, Vec<(PathBuf, String)>);

/// Imports an Apache Hop `.hpl` or `.hwf` file in memory (nothing is
/// written). A workflow brings every pipeline and workflow it runs.
/// Returns `(files, problems)`: the converted files, the top one first,
/// and `(file, message)` for each file a workflow runs that could not be
/// imported.
#[pyfunction]
#[pyo3(signature = (path, env_files=None))]
fn import_hop(
    py: Python<'_>,
    path: PathBuf,
    env_files: Option<Vec<PathBuf>>,
) -> PyResult<ImportedHop> {
    use hoppin_hop::model::{HopFile, Kind};
    let env = env_files.unwrap_or_default();
    py.detach(|| -> Result<_, String> {
        let mut files: Vec<ImportedFile> = Vec::new();
        let mut problems = Vec::new();
        let mut done: Vec<PathBuf> = Vec::new();
        let mut queue = vec![path.clone()];
        while let Some(src) = queue.pop() {
            let key = hoppin_core::paths::canonicalize(&src).unwrap_or_else(|_| src.clone());
            if done.contains(&key) {
                continue;
            }
            done.push(key);
            let top = src == path;
            if !top && !src.exists() {
                problems.push((src, "the file does not exist".to_string()));
                continue;
            }
            let result = match HopFile::read(&src).map(|f| f.kind) {
                Ok(Kind::Pipeline) => hoppin_hop::import::import(&src, &env)
                    .map(|i| ("pipeline", i.definition.to_toml(), i.notes, Vec::new())),
                Ok(Kind::Workflow) => hoppin_hop::import_wf::import_workflow(&src, &env)
                    .map(|i| ("workflow", i.definition.to_toml(), i.notes, i.runs)),
                Err(e) => Err(format!("{}: {e}", src.display())),
            };
            match result {
                Ok((kind, text, notes, runs)) => {
                    let name = src
                        .file_name()
                        .map(|n| hoppin_hop::import_wf::imported_name(&n.to_string_lossy()))
                        .unwrap_or_default();
                    let dst = src.with_file_name(name);
                    files.push((src, dst, kind.to_string(), text, notes));
                    queue.extend(runs.into_iter().rev());
                }
                Err(e) if top => return Err(e),
                Err(e) => problems.push((src, e)),
            }
        }
        Ok((files, problems))
    })
    .map_err(err)
}

/// `hoppin hop analyze` on a folder or file: the report as JSON text.
#[pyfunction]
#[pyo3(signature = (path, env_files=None))]
fn analyze_hop(py: Python<'_>, path: PathBuf, env_files: Option<Vec<PathBuf>>) -> PyResult<String> {
    let env = env_files.unwrap_or_default();
    py.detach(|| {
        let report = hoppin_hop::analyze::analyze(&path, &env)?;
        serde_json::to_string(&report).map_err(|e| e.to_string())
    })
    .map_err(err)
}

/// Checks a workflow definition given as TOML text.
#[pyfunction]
fn check_workflow_toml(src: String) -> PyResult<usize> {
    workflow::parse(&src).map(|d| d.actions.len()).map_err(err)
}

/// Runs a pipeline definition given as TOML text and keeps the rows of
/// its output step `step` in memory instead of writing them: `(columns,
/// types, rows, report)`, each row a tuple of Python values (int, float,
/// bool, str, Decimal, date, datetime or None).
#[pyfunction]
#[pyo3(signature = (src, base_dir, step, params=None))]
fn collect_toml(
    py: Python<'_>,
    src: String,
    base_dir: PathBuf,
    step: String,
    params: Option<Vec<(String, String)>>,
) -> PyResult<Py<PyAny>> {
    let capture = std::sync::Arc::new(runner::Capture::new(step));
    let r = py
        .detach(|| -> Result<RunResult, String> {
            let def = definition::parse(&src)?;
            let opts = RunOptions {
                capture: Some(capture.clone()),
                ..options(base_dir, params, None, false)?
            };
            runner::run(&def, &opts)
        })
        .map_err(err)?;
    let report = pipeline_result(py, &r)?;
    let (names, types): (Vec<String>, Vec<String>) = capture
        .schema
        .lock()
        .expect("capture")
        .as_ref()
        .map(|s| {
            s.fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.to_string()))
                .unzip()
        })
        .unwrap_or_default();
    let rows = std::mem::take(&mut *capture.rows.lock().expect("capture"));
    let conv = Converter::new(py)?;
    let out = PyList::empty(py);
    let mut values = Vec::with_capacity(names.len());
    for row in rows {
        for value in &row {
            values.push(conv.value(py, value)?);
        }
        out.append(PyTuple::new(py, values.drain(..))?)?;
    }
    Ok((names, types, out, report)
        .into_pyobject(py)?
        .into_any()
        .unbind())
}

/// Python classes for values that have no built-in conversion.
struct Converter {
    decimal: Py<PyAny>,
    date: Py<PyAny>,
    datetime: Py<PyAny>,
}

impl Converter {
    fn new(py: Python<'_>) -> PyResult<Converter> {
        let dt = py.import("datetime")?;
        Ok(Converter {
            decimal: py.import("decimal")?.getattr("Decimal")?.unbind(),
            date: dt.getattr("date")?.unbind(),
            datetime: dt.getattr("datetime")?.unbind(),
        })
    }

    fn value(&self, py: Python<'_>, v: &Value) -> PyResult<Py<PyAny>> {
        Ok(match v {
            Value::Null => py.None(),
            Value::Bool(b) => b.into_pyobject(py)?.to_owned().into_any().unbind(),
            Value::Int(i) => i.into_pyobject(py)?.into_any().unbind(),
            Value::Float(x) => x.into_pyobject(py)?.into_any().unbind(),
            Value::Text(s) => s.into_pyobject(py)?.into_any().unbind(),
            Value::Decimal(s) => self.decimal.call1(py, (s,))?,
            Value::Date(d) => self.date.call1(py, (d.year, d.month, d.day))?,
            Value::Timestamp(t) => self.datetime.call1(
                py,
                (
                    t.date.year,
                    t.date.month,
                    t.date.day,
                    t.hour,
                    t.minute,
                    t.second,
                    t.nanos / 1000,
                ),
            )?,
        })
    }
}

/// `success`, `rejected_rows` (finished, but some rows were left out) or
/// `failed`.
fn status(ok: bool, rejected: u64) -> &'static str {
    match (ok, rejected) {
        (false, _) => "failed",
        (true, 0) => "success",
        _ => "rejected_rows",
    }
}

pub(crate) fn pipeline_result(py: Python<'_>, r: &RunResult) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    let rep = &r.report;
    d.set_item("ok", true)?;
    d.set_item("kind", "pipeline")?;
    d.set_item("status", status(true, rep.rejected))?;
    d.set_item("rows_read", rep.read)?;
    d.set_item("rows_written", rep.written)?;
    d.set_item("rows_skipped", rep.skipped)?;
    d.set_item("rows_rejected", rep.rejected)?;
    d.set_item("seconds", rep.elapsed.as_secs_f64())?;
    let ends = |l: &[(String, runner::Endpoint)]| -> PyResult<Bound<'_, PyList>> {
        let out = PyList::empty(py);
        for (step, e) in l {
            let x = PyDict::new(py);
            x.set_item("step", step)?;
            x.set_item("target", e.display())?;
            out.append(x)?;
        }
        Ok(out)
    };
    d.set_item("inputs", ends(&r.inputs)?)?;
    d.set_item("outputs", ends(&r.outputs)?)?;
    let steps = PyList::empty(py);
    for s in &r.steps {
        let x = PyDict::new(py);
        x.set_item("name", &s.name)?;
        x.set_item("type", s.kind)?;
        x.set_item("rows_in", s.rows_in)?;
        x.set_item("rows_out", s.rows_out)?;
        x.set_item("skipped", s.skipped)?;
        x.set_item("rejected", s.rejected)?;
        steps.append(x)?;
    }
    d.set_item("steps", steps)?;
    let rejects = PyList::empty(py);
    for rj in &rep.rejects {
        let x = PyDict::new(py);
        x.set_item("where", rj.location.to_string())?;
        x.set_item("reason", &rj.reason)?;
        rejects.append(x)?;
    }
    d.set_item("rejects", rejects)?;
    let vars = PyDict::new(py);
    for (k, v) in &r.variables {
        vars.set_item(k, v)?;
    }
    d.set_item("variables", vars)?;
    Ok(d.into_any().unbind())
}

fn workflow_result(py: Python<'_>, r: &WorkflowResult) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    d.set_item("ok", r.ok)?;
    d.set_item("kind", "workflow")?;
    let rejected: u64 = r
        .actions
        .iter()
        .filter_map(|a| a.counts.as_ref())
        .map(|c| c.rejected)
        .sum();
    d.set_item("status", status(r.ok, rejected))?;
    d.set_item("rows_rejected", rejected)?;
    d.set_item("seconds", r.elapsed.as_secs_f64())?;
    let actions = PyList::empty(py);
    for a in &r.actions {
        let x = PyDict::new(py);
        x.set_item("name", &a.name)?;
        x.set_item("type", a.kind)?;
        x.set_item("ok", a.ok)?;
        x.set_item("message", &a.message)?;
        x.set_item("seconds", a.elapsed.as_secs_f64())?;
        if let Some(c) = &a.counts {
            x.set_item("rows_read", c.read)?;
            x.set_item("rows_rejected", c.rejected)?;
        }
        actions.append(x)?;
    }
    d.set_item("actions", actions)?;
    Ok(d.into_any().unbind())
}

#[pymodule]
fn _hoppin(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("HoppinError", m.py().get_type::<HoppinError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(run_file, m)?)?;
    m.add_function(wrap_pyfunction!(run_toml, m)?)?;
    m.add_function(wrap_pyfunction!(check_toml, m)?)?;
    m.add_function(wrap_pyfunction!(collect_toml, m)?)?;
    m.add_function(wrap_pyfunction!(crate::stream::stream_toml, m)?)?;
    m.add_class::<crate::stream::ArrowStream>()?;
    m.add_function(wrap_pyfunction!(import_hop, m)?)?;
    m.add_function(wrap_pyfunction!(analyze_hop, m)?)?;
    m.add_function(wrap_pyfunction!(check_workflow_toml, m)?)?;
    Ok(())
}
