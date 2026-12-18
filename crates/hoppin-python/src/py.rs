//! The `_hoppin` module: run a definition file, run a definition given as
//! TOML text, check one, and read back a Parquet file a run wrote. Every
//! run releases the GIL. The Python package (`python/hoppin`) builds
//! pipelines and tables on top of them.

use std::path::{Path, PathBuf};

use hoppin_core::data::{Item, Value};
use hoppin_engine::definition::{self, StepDef, StepKind};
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

fn err(e: String) -> PyErr {
    HoppinError::new_err(e)
}

/// Options shared by the run functions.
fn options(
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
#[pyo3(signature = (path, params=None, env_file=None, full=false))]
fn run_file(
    py: Python<'_>,
    path: PathBuf,
    params: Option<Vec<(String, String)>>,
    env_file: Option<PathBuf>,
    full: bool,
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
            let def = definition::read(&path)?;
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
#[pyo3(signature = (src, base_dir, params=None))]
fn run_toml(
    py: Python<'_>,
    src: String,
    base_dir: PathBuf,
    params: Option<Vec<(String, String)>>,
) -> PyResult<Py<PyAny>> {
    let r = py
        .detach(|| -> Result<RunResult, String> {
            let def = definition::parse(&src)?;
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

/// Reads a Parquet file that a run wrote: `(columns, types, rows)`, each
/// row a tuple of Python values (int, float, bool, str, Decimal, date,
/// datetime or None).
#[pyfunction]
fn read_parquet(py: Python<'_>, path: PathBuf) -> PyResult<Py<PyAny>> {
    let (fields, rows) = py
        .detach(|| -> Result<_, String> {
            let step = StepDef {
                name: "read".into(),
                kind: StepKind::ParquetOutput {
                    file: String::new(),
                    compression: None,
                },
                note: None,
            };
            let mut src = runner::read_output(&step, &path)?;
            let fields: Vec<(String, String)> = src
                .schema()
                .fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.to_string()))
                .collect();
            let mut rows = Vec::new();
            while let Some(item) = src.next_item().map_err(|e| e.to_string())? {
                match item {
                    Item::Row(r) => rows.push(r.values),
                    Item::Rejected(r) => return Err(format!("{}: {}", r.location, r.reason)),
                }
            }
            Ok((fields, rows))
        })
        .map_err(err)?;
    let conv = Converter::new(py)?;
    let out = PyList::empty(py);
    for row in &rows {
        let vals = row
            .iter()
            .map(|v| conv.value(py, v))
            .collect::<PyResult<Vec<_>>>()?;
        out.append(PyTuple::new(py, vals)?)?;
    }
    let (names, types): (Vec<String>, Vec<String>) = fields.into_iter().unzip();
    Ok((names, types, out).into_pyobject(py)?.into_any().unbind())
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

fn pipeline_result(py: Python<'_>, r: &RunResult) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    let rep = &r.report;
    d.set_item("ok", true)?;
    d.set_item("kind", "pipeline")?;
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
    d.set_item("seconds", r.elapsed.as_secs_f64())?;
    let actions = PyList::empty(py);
    for a in &r.actions {
        let x = PyDict::new(py);
        x.set_item("name", &a.name)?;
        x.set_item("type", a.kind)?;
        x.set_item("ok", a.ok)?;
        x.set_item("message", &a.message)?;
        x.set_item("seconds", a.elapsed.as_secs_f64())?;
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
    m.add_function(wrap_pyfunction!(read_parquet, m)?)?;
    Ok(())
}
