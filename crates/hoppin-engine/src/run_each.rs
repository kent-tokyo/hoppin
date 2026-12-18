//! `run-each`: runs another pipeline or workflow once per row, with values
//! from the row as its parameters (Apache Hop's Pipeline executor and
//! Workflow executor with one row per run).
//!
//! The child runs to its end before the next row; its outputs are written
//! when it finishes, whatever happens to the parent run afterwards. A
//! failed child stops the parent run, unless the step adds a `result` or
//! `errors` column: then every row passes on with the outcome.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::runner::RunOptions;
use crate::transform::{Outcome, Transform};

/// Children running now, in every run of this process: past this, a
/// pipeline probably runs itself.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
const MAX_ACTIVE: usize = 32;

/// What `run-each` needs at run time (built by the runner, which resolves
/// the file and the parent's values).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunEachOptions {
    /// The child definition (`.hoppin.toml`, pipeline or workflow).
    pub file: String,
    /// A column with the child's file name, read on each row instead of
    /// `file`. A Hop `.hpl` / `.hwf` name means the `.hoppin.toml` imported
    /// next to it.
    pub file_column: Option<String>,
    /// Child parameter ← column of the row.
    pub params: Vec<(String, String)>,
    /// Child parameter ← fixed text (`${NAME}` filled in from the parent).
    pub values: Vec<(String, String)>,
    /// Column to add: true when the child succeeded.
    pub result: Option<String>,
    /// Column to add: 0 when the child succeeded, 1 when it failed.
    pub errors: Option<String>,
    /// Column to add: the child's error message (NULL when it succeeded).
    pub message: Option<String>,
    /// Set by the runner: the parent's values, passed to the child for the
    /// names it uses (as Hop variables reach child pipelines).
    pub inherit: Vec<(String, String)>,
    /// Set by the runner: the parent definition's folder.
    pub base_dir: PathBuf,
    pub env_file: Vec<(String, String)>,
}

pub struct RunEach {
    step: String,
    o: RunEachOptions,
    columns: Vec<usize>,
    file_at: Option<usize>,
    keep_going: bool,
}

impl RunEach {
    pub fn new(step: &str, o: RunEachOptions) -> RunEach {
        let keep_going = o.result.is_some() || o.errors.is_some() || o.message.is_some();
        RunEach {
            step: step.to_string(),
            o,
            columns: Vec::new(),
            file_at: None,
            keep_going,
        }
    }

    fn path(&self, file: &str) -> PathBuf {
        let file = match file.rsplit_once('.') {
            Some((stem, "hpl" | "hwf")) => format!("{stem}.hoppin.toml"),
            _ => file.to_string(),
        };
        let p = PathBuf::from(file);
        if p.is_absolute() {
            p
        } else {
            self.o.base_dir.join(p)
        }
    }

    /// Runs the child with these parameter values.
    fn run_child(&self, file: &str, row_params: Vec<(String, String)>) -> Result<(), String> {
        let path = self.path(file);
        let src = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let workflow = crate::workflow::is_workflow(&src);
        // The names the child takes.
        let wanted: Vec<String> = if workflow {
            crate::workflow::read(&path)?
                .parameters
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        } else {
            let def = crate::definition::read(&path)?;
            let mut w: Vec<String> = def.parameters.iter().map(|(k, _)| k.clone()).collect();
            for n in crate::runner::referenced(&def) {
                if !w.contains(&n) {
                    w.push(n);
                }
            }
            w
        };
        let mut params: Vec<(String, String)> = Vec::new();
        for (k, v) in self.o.inherit.iter().chain(row_params.iter()) {
            if !wanted.contains(k) {
                if row_params.iter().any(|(r, _)| r == k) {
                    return Err(format!(
                        "{} has no parameter {k}{}",
                        path.display(),
                        crate::suggest::closest(k, wanted.iter().map(String::as_str))
                            .map(|c| format!(" (did you mean {c}?)"))
                            .unwrap_or_default()
                    ));
                }
                continue;
            }
            params.retain(|(p, _)| p != k);
            params.push((k.clone(), v.clone()));
        }
        let opts = RunOptions {
            base_dir: path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
            params,
            use_env: true,
            env_file: self.o.env_file.clone(),
            state_file: Some(crate::checkpoint::state_file(&path)),
            full: false,
            progress: None,
            cancel: None,
            reject_file: None,
            resume_from: None,
            result_rows: None,
        };
        if ACTIVE.fetch_add(1, Ordering::SeqCst) >= MAX_ACTIVE {
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
            return Err(format!(
                "more than {MAX_ACTIVE} runs inside each other; does {} run itself?",
                path.display()
            ));
        }
        let r = if workflow {
            crate::workflow::read(&path)
                .and_then(|def| crate::workflow::run(&def, &opts))
                .and_then(|r| {
                    if r.ok {
                        Ok(())
                    } else {
                        let failed = r
                            .actions
                            .iter()
                            .rev()
                            .find(|a| !a.ok)
                            .map(|a| format!(": action `{}`: {}", a.name, a.message))
                            .unwrap_or_default();
                        Err(format!("the workflow failed{failed}"))
                    }
                })
        } else {
            crate::definition::read(&path)
                .and_then(|def| crate::runner::run(&def, &opts))
                .map(|_| ())
        };
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
        r
    }
}

impl Transform for RunEach {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.columns.clear();
        for (k, c) in &self.o.params {
            let i = input
                .fields
                .iter()
                .position(|f| f.name == *c)
                .ok_or_else(|| {
                    let hint =
                        crate::suggest::closest(c, input.fields.iter().map(|f| f.name.as_str()))
                            .map(|n| format!(" (did you mean {n}?)"))
                            .unwrap_or_default();
                    DataError::new(
                        Location::default(),
                        format!("params.{k}: no column `{c}`{hint}"),
                    )
                })?;
            self.columns.push(i);
        }
        self.file_at = match &self.o.file_column {
            None => None,
            Some(c) => Some(input.index_of(c).ok_or_else(|| {
                DataError::new(
                    Location::default(),
                    format!("file-column: {}", crate::suggest::unknown_column(c, input)),
                )
            })?),
        };
        let mut fields = input.fields.clone();
        let mut add = |name: &Option<String>, ty: DataType| -> Result<(), DataError> {
            if let Some(n) = name {
                if fields.iter().any(|f| f.name == *n) {
                    return Err(DataError::new(
                        Location::default(),
                        format!("column `{n}` already exists; choose another name"),
                    ));
                }
                fields.push(Field::new(n, ty));
            }
            Ok(())
        };
        add(&self.o.result, DataType::Boolean)?;
        add(&self.o.errors, DataType::Integer)?;
        add(&self.o.message, DataType::String)?;
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let mut params: Vec<(String, String)> = self.o.values.clone();
        for ((k, _), &i) in self.o.params.iter().zip(&self.columns) {
            params.push((k.clone(), row.values[i].to_string()));
        }
        let file = match self.file_at {
            Some(i) if row.values[i].is_null() => {
                return Err(DataError::new(
                    Location::default().with_row(row.row),
                    format!(
                        "step `{}` (run-each): the file name in `{}` is empty",
                        self.step,
                        self.o.file_column.as_deref().unwrap_or_default()
                    ),
                ));
            }
            Some(i) => row.values[i].to_string(),
            None => self.o.file.clone(),
        };
        let outcome = self.run_child(&file, params);
        if let Err(e) = &outcome
            && !self.keep_going
        {
            return Err(DataError::new(
                Location::default().with_row(row.row),
                format!("step `{}` (run-each) ran {file}: {e}", self.step),
            ));
        }
        let ok = outcome.is_ok();
        if self.o.result.is_some() {
            row.values.push(Value::Bool(ok));
        }
        if self.o.errors.is_some() {
            row.values.push(Value::Int(i64::from(!ok)));
        }
        if self.o.message.is_some() {
            row.values
                .push(outcome.err().map_or(Value::Null, Value::Text));
        }
        Ok(Outcome::Keep(row))
    }
}
