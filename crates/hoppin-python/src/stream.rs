//! Rows of a pipeline step handed to Python as Arrow record batches through
//! the Arrow C stream interface (`__arrow_c_stream__`), with no temporary
//! file and no Python object per value. The pipeline runs on its own
//! thread; batches come as the step produces them, so a reader that takes
//! one batch at a time holds only a few batches in memory.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use arrow_array::ffi_stream::FFI_ArrowArrayStream;
use arrow_array::{RecordBatch, RecordBatchReader};
use arrow_schema::{ArrowError, SchemaRef};
use hoppin_core::data::{DataType, Field, Value};
use hoppin_engine::definition;
use hoppin_engine::parquet::{arrow_schema, record_batch};
use hoppin_engine::runner::{self, Capture, Captured, RunResult};
use pyo3::prelude::*;
use pyo3::types::PyCapsule;

use crate::py::{err, options, pipeline_result};

type Outcome = Arc<Mutex<Option<Result<RunResult, String>>>>;

/// Batches read from the pipeline's thread.
struct Batches {
    rx: Option<Receiver<Captured>>,
    schema: SchemaRef,
    fields: Vec<Field>,
    first: Option<Vec<Vec<Value>>>,
    n: u64,
    worker: Option<JoinHandle<()>>,
    outcome: Outcome,
}

impl Batches {
    /// The run's error once its thread is done (`None`: it went well).
    fn failure(&mut self) -> Option<String> {
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        match self.outcome.lock().expect("outcome").as_ref() {
            Some(Err(e)) => Some(e.clone()),
            Some(Ok(_)) => None,
            None => Some("the pipeline stopped unexpectedly".into()),
        }
    }
}

impl Iterator for Batches {
    type Item = Result<RecordBatch, ArrowError>;

    fn next(&mut self) -> Option<Self::Item> {
        let rows = match self.first.take() {
            Some(rows) => rows,
            None => loop {
                let rx = self.rx.as_ref()?;
                match rx.recv() {
                    Ok(Captured::Rows(rows)) => break rows,
                    Ok(Captured::Schema(_)) => continue,
                    Err(_) => {
                        self.rx = None;
                        return self
                            .failure()
                            .map(|e| Err(ArrowError::ExternalError(e.into())));
                    }
                }
            },
        };
        let first = self.n + 1;
        self.n += rows.len() as u64;
        match record_batch(self.schema.clone(), &self.fields, &rows, first) {
            Ok(b) => Some(Ok(b)),
            Err(e) => {
                // Stop the pipeline: it fails on its next chunk.
                self.rx = None;
                Some(Err(ArrowError::ExternalError(e.into())))
            }
        }
    }
}

impl RecordBatchReader for Batches {
    fn schema(&self) -> SchemaRef {
        self.schema.clone()
    }
}

/// Digits after the point of a decimal value (trailing zeros left out).
fn decimals(v: &Value) -> u8 {
    match v {
        Value::Decimal(t) => t
            .split_once('.')
            .map_or(0, |(_, f)| f.trim_end_matches('0').len() as u8),
        Value::Float(x) => decimals(&Value::Decimal(x.to_string())),
        _ => 0,
    }
}

/// Columns for Arrow: a decimal column whose first rows have more digits
/// after the point than its type says (a database may not report the
/// scale) gets the scale they need.
fn arrow_fields(fields: &[Field], rows: &[Vec<Value>]) -> Vec<Field> {
    fields
        .iter()
        .enumerate()
        .map(|(c, f)| {
            let mut f = f.clone();
            if let DataType::Decimal { precision, scale } = f.ty {
                let need = rows
                    .iter()
                    .filter_map(|r| r.get(c))
                    .map(decimals)
                    .max()
                    .unwrap_or(0);
                if need > scale {
                    f.ty = DataType::Decimal {
                        precision: 38.max(precision),
                        scale: need.min(38),
                    };
                }
            }
            f
        })
        .collect()
}

/// The rows of a pipeline step as an Arrow stream (`__arrow_c_stream__`);
/// read it once, with pyarrow, polars, DuckDB or any Arrow library.
#[pyclass(module = "hoppin._hoppin", name = "ArrowStream")]
pub struct ArrowStream {
    reader: Mutex<Option<Batches>>,
    outcome: Outcome,
    columns: Vec<String>,
    types: Vec<String>,
}

#[pymethods]
impl ArrowStream {
    /// Column names.
    #[getter]
    fn columns(&self) -> Vec<String> {
        self.columns.clone()
    }

    /// Hoppin types of the columns (`integer`, `decimal(12,2)`, ...).
    #[getter]
    fn types(&self) -> Vec<String> {
        self.types.clone()
    }

    /// What the run did, once every batch is read (else `None`).
    fn report(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        match self.outcome.lock().expect("outcome").as_ref() {
            Some(Ok(r)) => Ok(Some(pipeline_result(py, r)?)),
            _ => Ok(None),
        }
    }

    #[pyo3(signature = (requested_schema=None))]
    fn __arrow_c_stream__<'py>(
        &self,
        py: Python<'py>,
        requested_schema: Option<Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyCapsule>> {
        let _ = requested_schema;
        let reader = self
            .reader
            .lock()
            .expect("reader")
            .take()
            .ok_or_else(|| err("the rows were read already; run the pipeline again".into()))?;
        let stream = FFI_ArrowArrayStream::new(Box::new(reader));
        PyCapsule::new_with_value(py, stream, c"arrow_array_stream")
    }
}

/// Runs a pipeline (TOML text) on its own thread and returns the rows of
/// `step` (a `parquet-output` the Python package adds; nothing is written)
/// as an Arrow stream, in batches of `batch_size` rows.
#[pyfunction]
#[pyo3(signature = (src, base_dir, step, params=None, batch_size=65536))]
pub fn stream_toml(
    py: Python<'_>,
    src: String,
    base_dir: PathBuf,
    step: String,
    params: Option<Vec<(String, String)>>,
    batch_size: usize,
) -> PyResult<ArrowStream> {
    let def = definition::parse(&src).map_err(err)?;
    let (tx, rx) = sync_channel(2);
    let capture = Arc::new(Capture::streaming(step.clone(), tx, batch_size));
    let opts = runner::RunOptions {
        capture: Some(capture),
        ..options(base_dir, params, None, false).map_err(err)?
    };
    let outcome: Outcome = Arc::default();
    let done = outcome.clone();
    let worker = std::thread::Builder::new()
        .name("hoppin-stream".into())
        .spawn(move || {
            let r = runner::run(&def, &opts);
            *done.lock().expect("outcome") = Some(r);
            // The capture (and its sender) goes with `opts` here: the
            // reader then sees the end.
            drop(opts);
        })
        .map_err(|e| err(format!("could not start the pipeline: {e}")))?;
    let mut batches = Batches {
        rx: Some(rx),
        schema: arrow_schema(&[]),
        fields: Vec::new(),
        first: None,
        n: 0,
        worker: Some(worker),
        outcome: outcome.clone(),
    };
    // The columns, then the first rows (to size decimal columns), waiting
    // without the GIL and letting Ctrl+C through.
    let mut fields = None;
    loop {
        let rx = batches.rx.take().expect("open");
        let (rx, got) = py.detach(move || {
            let got = rx.recv_timeout(Duration::from_millis(200));
            (rx, got)
        });
        batches.rx = Some(rx);
        match got {
            Ok(Captured::Schema(s)) => fields = Some(s.fields),
            Ok(Captured::Rows(rows)) => {
                batches.first = Some(rows);
                break;
            }
            Err(RecvTimeoutError::Timeout) => py.check_signals()?,
            Err(RecvTimeoutError::Disconnected) => {
                batches.rx = None;
                if let Some(e) = py.detach(|| batches.failure()) {
                    return Err(err(e));
                }
                break;
            }
        }
    }
    let Some(fields) = fields else {
        return Err(err(format!("the step `{step}` gave no columns")));
    };
    let fields = arrow_fields(&fields, batches.first.as_deref().unwrap_or(&[]));
    batches.schema = arrow_schema(&fields);
    let columns = fields.iter().map(|f| f.name.clone()).collect();
    let types = fields.iter().map(|f| f.ty.to_string()).collect();
    batches.fields = fields;
    Ok(ArrowStream {
        reader: Mutex::new(Some(batches)),
        outcome,
        columns,
        types,
    })
}
