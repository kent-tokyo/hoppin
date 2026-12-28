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
    /// Run once per run of rows with the same values in these columns
    /// (rows of a group next to each other); the rows go to the child as
    /// result rows (`from-result`).
    pub group: Vec<String>,
    /// Run once per this many rows (with the rows as result rows); a
    /// group also ends where `group` values or the file change.
    pub group_size: Option<usize>,
    /// Output the rows the child hands back (`to-result`) with these
    /// columns and types, instead of the input rows.
    pub results: Vec<(String, DataType)>,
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
    group_at: Vec<usize>,
    names: Vec<String>,
    /// The rows of the group being collected.
    batch: Vec<Row>,
    reference_trace: Option<std::sync::Arc<crate::reference::ReferenceTrace>>,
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
            group_at: Vec::new(),
            names: Vec::new(),
            batch: Vec::new(),
            reference_trace: None,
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
    fn batching(&self) -> bool {
        !self.o.group.is_empty() || self.o.group_size.is_some() || !self.o.results.is_empty()
    }

    fn run_child(
        &self,
        file: &str,
        row_params: Vec<(String, String)>,
        rows: Option<crate::flow::ResultRows>,
    ) -> Result<Option<crate::flow::ResultRows>, String> {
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
            quality_review: None,
            reference_trace: self
                .reference_trace
                .as_ref()
                .map(|t| std::sync::Arc::new(t.child(file))),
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
            result_rows: rows,
            capture: None,
            fail_on_rejected: false,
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
                        Ok(r.rows)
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
                .map(|r| r.rows)
        };
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
        r
    }
}

impl Transform for RunEach {
    fn set_reference_trace(&mut self, trace: std::sync::Arc<crate::reference::ReferenceTrace>) {
        self.reference_trace = Some(trace);
    }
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
        self.group_at = self
            .o
            .group
            .iter()
            .map(|c| {
                input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        format!("group: {}", crate::suggest::unknown_column(c, input)),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        self.names = input.fields.iter().map(|f| f.name.clone()).collect();
        if !self.o.results.is_empty() {
            return Ok(Schema::new(
                self.o
                    .results
                    .iter()
                    .map(|(n, t)| Field::new(n, *t))
                    .collect(),
            ));
        }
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

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if !self.batching() {
            return Ok(match self.run_rows(vec![row])?.pop() {
                Some(r) => Outcome::Keep(r),
                None => Outcome::Skip,
            });
        }
        let ends = self.batch.first().is_some_and(|first| {
            self.o.group_size.is_some_and(|n| self.batch.len() >= n)
                || self
                    .group_at
                    .iter()
                    .chain(self.file_at.iter())
                    .any(|&i| first.values[i] != row.values[i])
        });
        let out = if ends {
            let batch = std::mem::take(&mut self.batch);
            self.run_rows(batch)?
        } else {
            Vec::new()
        };
        self.batch.push(row);
        Ok(if out.is_empty() {
            Outcome::Hold
        } else {
            Outcome::Many(out)
        })
    }

    fn finish(&mut self) -> Result<crate::transform::Rows<'_>, DataError> {
        let batch = std::mem::take(&mut self.batch);
        let out = if batch.is_empty() {
            Vec::new()
        } else {
            self.run_rows(batch)?
        };
        Ok(Box::new(out.into_iter().map(Ok)))
    }
}

impl RunEach {
    /// Runs the child once for `rows` (one row, or a group passed as result
    /// rows) and returns what goes on.
    fn run_rows(&mut self, mut rows: Vec<Row>) -> Result<Vec<Row>, DataError> {
        let first = &rows[0];
        let at = first.row;
        let mut params: Vec<(String, String)> = self.o.values.clone();
        for ((k, _), &i) in self.o.params.iter().zip(&self.columns) {
            params.push((k.clone(), first.values[i].to_string()));
        }
        let file = match self.file_at {
            Some(i) if first.values[i].is_null() => {
                return Err(DataError::new(
                    Location::default().with_row(at),
                    format!(
                        "step `{}` (run-each): the file name in `{}` is empty",
                        self.step,
                        self.o.file_column.as_deref().unwrap_or_default()
                    ),
                ));
            }
            Some(i) => first.values[i].to_string(),
            None => self.o.file.clone(),
        };
        let given = self.batching().then(|| {
            (
                self.names.clone(),
                rows.iter()
                    .map(|r| {
                        r.values
                            .iter()
                            .map(|v| match v {
                                Value::Null => String::new(),
                                v => v.to_string(),
                            })
                            .collect()
                    })
                    .collect(),
            )
        });
        let outcome = self.run_child(&file, params, given);
        if let Err(e) = &outcome
            && !self.keep_going
        {
            return Err(DataError::new(
                Location::default().with_row(at),
                format!("step `{}` (run-each) ran {file}: {e}", self.step),
            ));
        }
        if !self.o.results.is_empty() {
            let Ok(Some((cols, data))) = outcome else {
                return Ok(Vec::new());
            };
            let mut idx = Vec::new();
            for (n, _) in &self.o.results {
                idx.push(cols.iter().position(|c| c == n).ok_or_else(|| {
                    DataError::new(
                        Location::default().with_row(at),
                        format!(
                            "step `{}` (run-each): {file} hands back no column `{n}` (it has {})",
                            self.step,
                            cols.join(", ")
                        ),
                    )
                })?);
            }
            let mut out = Vec::with_capacity(data.len());
            for (k, d) in data.into_iter().enumerate() {
                let mut values = Vec::with_capacity(idx.len());
                for (&i, (n, t)) in idx.iter().zip(&self.o.results) {
                    let text = d.get(i).cloned().unwrap_or_default();
                    values.push(if text.is_empty() {
                        Value::Null
                    } else {
                        crate::transform::cast(&Value::Text(text), *t).map_err(|e| {
                            DataError::new(
                                Location::default().with_row(at),
                                format!(
                                    "step `{}` (run-each): result column `{n}`: {e}",
                                    self.step
                                ),
                            )
                        })?
                    });
                }
                out.push(Row {
                    row: at + k as u64,
                    values,
                });
            }
            return Ok(out);
        }
        let ok = outcome.is_ok();
        let message = outcome.err();
        for row in &mut rows {
            if self.o.result.is_some() {
                row.values.push(Value::Bool(ok));
            }
            if self.o.errors.is_some() {
                row.values.push(Value::Int(i64::from(!ok)));
            }
            if self.o.message.is_some() {
                row.values
                    .push(message.clone().map_or(Value::Null, Value::Text));
            }
        }
        Ok(rows)
    }
}
