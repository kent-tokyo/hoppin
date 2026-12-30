//! Looking at rows without writing them: local preview, captures and cached rows.

use super::*;

/// Restrict an editor preview to local inputs and its temporary output sinks.
pub struct LocalPreview<'a> {
    pub roots: &'a [PathBuf],
    pub scratch: &'a Path,
}

impl LocalPreview<'_> {
    pub fn plan(&self, def: &PipelineDef, opts: &RunOptions) -> Result<Plan, String> {
        let plan = prepare(def, opts, &[], Some(self))?;
        Ok(graph::build_cached(plan, &[])?.into_plan())
    }

    pub fn run(&self, def: &PipelineDef, opts: &RunOptions) -> Result<RunResult, String> {
        run_cached_inner(def, opts, &[], None, None, Some(self))
    }

    /// Keeps a preview to a regular local file inside the allowed folders.
    fn local_input(&self, name: &str, file: &mut String, base_dir: &Path) -> Result<(), String> {
        if crate::remote::Remote::parse(file).is_some() {
            return Err(format!("step `{name}`: previews require local input files"));
        }
        let (archive, entry) = crate::archive::split(file);
        let entry = entry.map(str::to_string);
        let path = resolve_path(archive, base_dir);
        let real = hoppin_core::paths::canonicalize(&path)
            .map_err(|e| format!("step `{name}`: {}: {e}", path.display()))?;
        if !self.roots.is_empty() && !self.roots.iter().any(|root| real.starts_with(root)) {
            return Err(format!(
                "step `{name}`: input is outside the allowed folders (--root)"
            ));
        }
        if !real.is_file() {
            return Err(format!(
                "step `{name}`: preview input must be a regular file"
            ));
        }
        *file = real
            .into_os_string()
            .into_string()
            .map_err(|_| format!("step `{name}`: preview input path is not UTF-8"))?;
        if let Some(entry) = entry {
            file.push('!');
            file.push_str(&entry);
        }
        Ok(())
    }

    pub(super) fn function_file(&self, file: &mut String, base_dir: &Path) -> Result<(), String> {
        self.local_input("functions", file, base_dir)
            .map_err(|e| e.replacen("step `functions`", "function-files", 1))
    }

    pub(super) fn check(&self, step: &mut StepDef, base_dir: &Path) -> Result<(), String> {
        let name = &step.name;
        match &mut step.kind {
            StepKind::CsvInput { file, .. }
            | StepKind::ExcelInput { file, .. }
            | StepKind::JsonInput { file, .. }
            | StepKind::XmlInput { file, .. }
            | StepKind::ParquetInput { file, .. }
            | StepKind::PropertiesInput { file, .. } => self.local_input(name, file, base_dir)?,
            StepKind::ReferenceInput(i) => self.local_input(name, &mut i.file, base_dir)?,
            StepKind::FormatInput(i) => {
                self.local_input(name, &mut i.file, base_dir)?;
                if let crate::formats::InputFormat::FixedWidth(r) = &mut i.format
                    && let Some(copybook) = &mut r.copybook
                {
                    self.local_input(name, copybook, base_dir)?;
                }
            }
            // The preview builder uses CSV sinks in a private temporary
            // directory to collect each route's rows and counts.
            StepKind::CsvOutput { file, .. } if Path::new(file).parent() == Some(self.scratch) => {}
            StepKind::Reliability(c) if matches!(&**c,crate::reliability::Definition::ExternalUdf(u) if u.transport=="wasm") => {
                if let crate::reliability::Definition::ExternalUdf(c) = &mut **c {
                    self.local_input(
                        name,
                        c.module.as_mut().ok_or("WASM module is required")?,
                        base_dir,
                    )?;
                }
            }
            StepKind::Reliability(c)
                if !matches!(**c, crate::reliability::Definition::ExternalUdf(_)) =>
            {
                if let crate::reliability::Definition::QualityGate(c) = &mut **c
                    && let Some(file) = &mut c.rules_file
                {
                    self.local_input(name, file, base_dir)?;
                }
            }
            StepKind::DataGrid { .. }
            | StepKind::Select { .. }
            | StepKind::Remove { .. }
            | StepKind::CopyField { .. }
            | StepKind::Rename { .. }
            | StepKind::Constant { .. }
            | StepKind::Cast { .. }
            | StepKind::Filter { .. }
            | StepKind::HopRowStatus { .. }
            | StepKind::HopYearGuard { .. }
            | StepKind::Calc { .. }
            | StepKind::Map { .. }
            | StepKind::IfNull { .. }
            | StepKind::Sort { .. }
            | StepKind::GroupBy { .. }
            | StepKind::GroupByAll { .. }
            | StepKind::Unique { .. }
            | StepKind::UniqueConsecutive { .. }
            | StepKind::Join { .. }
            | StepKind::Lookup { .. }
            | StepKind::Switch { .. }
            | StepKind::Append { .. }
            | StepKind::Validate { .. }
            | StepKind::Sequence { .. }
            | StepKind::Mask(_)
            | StepKind::JavaScript(_)
            | StepKind::Split { .. }
            | StepKind::SplitRows { .. }
            | StepKind::Flatten { .. }
            | StepKind::DetectLastRow { .. }
            | StepKind::CloneRows { .. }
            | StepKind::JsonExplode { .. }
            | StepKind::XmlExplode { .. }
            | StepKind::YamlFields { .. }
            | StepKind::CsvFields { .. }
            | StepKind::HopFieldSplit { .. }
            | StepKind::JsonGroup(_)
            | StepKind::Pivot { .. }
            | StepKind::HopPivot { .. }
            | StepKind::Unpivot { .. }
            | StepKind::Window { .. }
            | StepKind::Sql(_)
            | StepKind::Repeat { .. }
            | StepKind::IfNullType { .. }
            | StepKind::Diff { .. }
            | StepKind::Pass
            | StepKind::Delay { .. }
            | StepKind::DynamicDelay { .. }
            | StepKind::Abort { .. }
            | StepKind::DetectEmpty => {}
            kind => {
                return Err(format!(
                    "step `{name}`: {} is unavailable in local previews",
                    kind.type_name()
                ));
            }
        }
        Ok(())
    }
}

/// Rows of one output step, kept in memory instead of written
/// ([`RunOptions::capture`]): the step's columns and every row it got, or
/// (with [`Capture::streaming`]) the columns and then the rows in chunks,
/// sent to a reader as they come.
#[derive(Debug, Default)]
pub struct Capture {
    /// The output step whose rows are kept.
    pub step: String,
    pub schema: std::sync::Mutex<Option<Schema>>,
    pub rows: std::sync::Mutex<Vec<Vec<Value>>>,
    /// Where chunks go instead of `rows`, and their size in rows.
    pub stream: Option<(std::sync::mpsc::SyncSender<Captured>, usize)>,
    /// Store typed output rows in a new durable file.
    pub durable_path: Option<PathBuf>,
    /// Output step names and their durable files for a multi-output run.
    pub durable_outputs: std::collections::HashMap<String, PathBuf>,
}

/// What a streaming [`Capture`] sends: the columns once, then rows.
#[derive(Debug)]
pub enum Captured {
    Schema(Schema),
    Rows(Vec<Vec<Value>>),
}

impl Capture {
    pub fn new(step: impl Into<String>) -> Capture {
        Capture {
            step: step.into(),
            ..Capture::default()
        }
    }

    /// Capture an output to disk without holding the rows in memory.
    pub fn durable(step: impl Into<String>, path: PathBuf) -> Capture {
        Capture {
            step: step.into(),
            durable_path: Some(path),
            ..Capture::default()
        }
    }

    /// Capture multiple output steps in one execution.
    pub fn durable_outputs(outputs: std::collections::HashMap<String, PathBuf>) -> Capture {
        Capture {
            durable_outputs: outputs,
            ..Capture::default()
        }
    }

    /// Sends the columns and then chunks of `chunk` rows to `to`; the run
    /// stops with an error when the reader is gone.
    pub fn streaming(
        step: impl Into<String>,
        to: std::sync::mpsc::SyncSender<Captured>,
        chunk: usize,
    ) -> Capture {
        Capture {
            step: step.into(),
            stream: Some((to, chunk.max(1))),
            ..Capture::default()
        }
    }
}

/// A bounded, single-use typed capture for partial reruns.
#[derive(Debug)]
pub struct BoundedCapture {
    pub step: String,
    pub(super) schema: std::sync::Mutex<Option<Schema>>,
    pub(super) rows: std::sync::Mutex<Vec<hoppin_core::data::Row>>,
    pub(super) max_rows: usize,
    pub(super) max_bytes: usize,
    pub(super) bytes: std::sync::atomic::AtomicUsize,
    pub(super) overflow: std::sync::atomic::AtomicBool,
    pub(super) started: std::sync::atomic::AtomicBool,
    pub(super) completed: std::sync::atomic::AtomicBool,
}

impl BoundedCapture {
    pub fn new(step: impl Into<String>, max_rows: usize, max_bytes: usize) -> Self {
        Self {
            step: step.into(),
            schema: Default::default(),
            rows: Default::default(),
            max_rows,
            max_bytes,
            bytes: Default::default(),
            overflow: Default::default(),
            started: Default::default(),
            completed: Default::default(),
        }
    }
    /// Returns a reusable snapshot only after the entire run succeeded.
    pub fn snapshot(&self) -> Result<CachedRows, String> {
        use std::sync::atomic::Ordering;
        if self.overflow.load(Ordering::Acquire) {
            return Err("capture limit exceeded".into());
        }
        if !self.completed.load(Ordering::Acquire) {
            return Err("capture has not completed successfully".into());
        }
        let schema = self
            .schema
            .lock()
            .map_err(|_| "capture lock poisoned")?
            .clone()
            .ok_or("capture has no schema")?;
        let rows = self
            .rows
            .lock()
            .map_err(|_| "capture lock poisoned")?
            .clone();
        CachedRows::new(schema, rows)
    }
    pub(crate) fn begin(&self, schema: &Schema) {
        *self.schema.lock().expect("capture") = Some(schema.clone());
    }
    pub(crate) fn keep(
        &self,
        row: &hoppin_core::data::Row,
    ) -> Result<(), hoppin_core::data::DataError> {
        use std::sync::atomic::Ordering;
        let mut rows = self.rows.lock().expect("capture");
        let size = row
            .values
            .iter()
            .fold(std::mem::size_of::<hoppin_core::data::Row>(), |n, v| {
                let heap = match v {
                    Value::Text(s) | Value::Decimal(s) => s.len(),
                    _ => 0,
                };
                n.saturating_add(std::mem::size_of::<Value>())
                    .saturating_add(heap)
            });
        let used = self.bytes.load(Ordering::Relaxed);
        if rows.len() >= self.max_rows || size > self.max_bytes.saturating_sub(used) {
            self.overflow.store(true, Ordering::Release);
            return Err(hoppin_core::data::DataError::new(
                Default::default(),
                "capture limit exceeded",
            ));
        }
        rows.push(row.clone());
        self.bytes.store(used + size, Ordering::Relaxed);
        Ok(())
    }
}

/// Typed rows for a single reusable input. They retain NULL, empty text,
/// column types, order, and the source row numbers.
#[derive(Debug, Clone)]
pub struct CachedRows {
    pub(super) schema: Schema,
    pub(super) rows: Vec<hoppin_core::data::Row>,
}

impl CachedRows {
    pub fn new(schema: Schema, rows: Vec<hoppin_core::data::Row>) -> Result<Self, String> {
        for row in &rows {
            if row.values.len() != schema.fields.len() {
                return Err(format!(
                    "cached row {} has {} values for {} columns",
                    row.row,
                    row.values.len(),
                    schema.fields.len()
                ));
            }
            for (field, value) in schema.fields.iter().zip(&row.values) {
                if let Some(actual) = value.data_type() {
                    if std::mem::discriminant(&actual) != std::mem::discriminant(&field.ty) {
                        return Err(format!(
                            "cached row {}: column `{}` has the wrong type",
                            row.row, field.name
                        ));
                    }
                } else if !field.nullable {
                    return Err(format!(
                        "cached row {}: column `{}` cannot be NULL",
                        row.row, field.name
                    ));
                }
            }
        }
        Ok(Self { schema, rows })
    }
    pub fn schema(&self) -> &Schema {
        &self.schema
    }
    pub fn rows(&self) -> &[hoppin_core::data::Row] {
        &self.rows
    }
}

pub(crate) struct CachedSource {
    pub(super) name: String,
    pub(super) data: std::sync::Arc<CachedRows>,
    pub(super) next: usize,
}

impl CachedSource {
    pub(crate) fn new(name: String, data: std::sync::Arc<CachedRows>) -> Self {
        Self {
            name,
            data,
            next: 0,
        }
    }
}

impl RecordSource for CachedSource {
    fn schema(&self) -> &Schema {
        &self.data.schema
    }
    fn next_item(
        &mut self,
    ) -> Result<Option<hoppin_core::data::Item>, hoppin_core::data::DataError> {
        let row = self.data.rows.get(self.next).cloned();
        if row.is_some() {
            self.next += 1;
        }
        Ok(row.map(hoppin_core::data::Item::Row))
    }
    fn name(&self) -> String {
        self.name.clone()
    }
}
