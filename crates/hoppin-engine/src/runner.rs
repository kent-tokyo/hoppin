//! Runs a [`PipelineDef`]: opens the input, chains the transforms and
//! writes the output (Phase 1: one chain from one input to one output).

use std::path::{Path, PathBuf};

use hoppin_core::data::{RecordSource, Schema, Value};
use hoppin_core::output::{OutputFile, same_file};
use hoppin_csv::write::ConvertOptions;
use hoppin_csv::{CsvOptions, CsvSink, CsvSource, HeaderMode};
use hoppin_encoding::TextEncoding;
use hoppin_excel::{ExcelOptions, ExcelSource, HeaderRow, SheetRef, XlsxSink};

use crate::definition::{PipelineDef, StepDef, StepKind, resolve_path, substitute};
use crate::suggest::closest;
use crate::transform::{AddConstant, Cast, Remove, Rename, Select, Transform, Where};
use crate::{Pipeline, RunReport};

/// How to run a definition.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Folder that relative paths are resolved against (the definition
    /// file's folder).
    pub base_dir: PathBuf,
    /// `--param NAME=VALUE`: override defaults and environment variables.
    pub params: Vec<(String, String)>,
    /// Look up environment variables for `${NAME}` (after `params`, before
    /// the defaults in the file).
    pub use_env: bool,
}

/// Where a pipeline reads or writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    File(PathBuf),
    /// A table or query in a database (`url` may hold a password).
    Db {
        url: String,
        what: String,
    },
}

impl Endpoint {
    /// For messages: the path, or the table at the URL without its password.
    pub fn display(&self) -> String {
        match self {
            Endpoint::File(p) => p.display().to_string(),
            Endpoint::Db { url, what } => format!("{what} at {}", hoppin_db::redact_url(url)),
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Endpoint::File(p) => Some(p),
            Endpoint::Db { .. } => None,
        }
    }
}

/// What a run did.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub input: Endpoint,
    pub output: Endpoint,
    pub report: RunReport,
}

/// A checked plan: the steps in order with every `${...}` replaced, and the
/// schema after each step.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<StepDef>,
    pub input: Endpoint,
    pub output: Endpoint,
    /// Schema after each step (same order as `steps`).
    pub schemas: Vec<Schema>,
}

/// Replaces parameters, orders the steps and checks the shape: one input
/// first, one output last, transforms between.
fn prepare(
    def: &PipelineDef,
    opts: &RunOptions,
) -> Result<(Vec<StepDef>, Endpoint, Endpoint), String> {
    for (k, _) in &opts.params {
        if !def.parameters.iter().any(|(p, _)| p == k) {
            let hint = closest(k, def.parameters.iter().map(|(p, _)| p.as_str()))
                .map(|c| format!(" (did you mean {c}?)"))
                .unwrap_or_default();
            let known: Vec<&str> = def.parameters.iter().map(|(p, _)| p.as_str()).collect();
            return Err(format!(
                "unknown parameter {k}{hint}; the pipeline's parameters: {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
    }
    let values = Values {
        def,
        opts,
        missing: std::cell::RefCell::new(Vec::new()),
    };
    let inner_missing = &values.missing;
    let lookup = |name: &str| values.get(name, 0);
    let mut missing: Vec<String> = Vec::new();
    let mut sub = |s: &str| -> String {
        substitute(s, &lookup).unwrap_or_else(|m| {
            for n in m {
                if !missing.contains(&n) {
                    missing.push(n);
                }
            }
            s.to_string()
        })
    };
    let chain = def.chain()?;
    let steps: Vec<StepDef> = chain
        .into_iter()
        .map(|s| {
            let mut s = s.clone();
            s.kind = map_text(&s.kind, &mut sub);
            s
        })
        .collect();
    for m in inner_missing.take() {
        if !missing.contains(&m) {
            missing.push(m);
        }
    }
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|m| format!("${{{m}}}")).collect();
        return Err(format!(
            "no value for {}: add it under [parameters], pass --param {}=..., or set the environment variable",
            list.join(", "),
            missing[0]
        ));
    }
    let first = steps.first().ok_or("the pipeline has no steps")?;
    let last = steps.last().expect("not empty");
    if !first.kind.is_input() {
        return Err(format!(
            "the first step (`{}`) must read data (csv-input, excel-input or db-input), not {}",
            first.name,
            first.kind.type_name()
        ));
    }
    if steps.len() < 2 || !last.kind.is_output() {
        return Err(format!(
            "the last step (`{}`) must write data (csv-output, excel-output or db-output), not {}",
            last.name,
            last.kind.type_name()
        ));
    }
    for s in &steps[1..steps.len() - 1] {
        if s.kind.is_input() || s.kind.is_output() {
            return Err(format!(
                "step `{}` ({}) is in the middle of the chain; several inputs or outputs need the graph engine (roadmap Phase 2)",
                s.name,
                s.kind.type_name()
            ));
        }
    }
    let end = |k: &StepKind| match k {
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file } => Endpoint::File(resolve_path(file, &opts.base_dir)),
        StepKind::DbInput { url, table, .. } => Endpoint::Db {
            url: url.clone(),
            what: table.clone().unwrap_or_else(|| "query".into()),
        },
        StepKind::DbOutput { url, table, .. } => Endpoint::Db {
            url: url.clone(),
            what: table.clone(),
        },
        _ => unreachable!("checked"),
    };
    let input = end(&first.kind);
    let output = end(&last.kind);
    if let (Some(i), Some(o)) = (input.path(), output.path())
        && same_file(i, o)
    {
        return Err(format!(
            "the output {} is the input file; write to another file",
            o.display()
        ));
    }
    Ok((steps, input, output))
}

/// Parameter values: `--param`, then the environment, then the default in
/// the file. A default may use other values, such as
/// `DWH_URL = "postgres://etl:${DWH_PASSWORD}@${DWH_HOST}/dwh"`.
struct Values<'a> {
    def: &'a PipelineDef,
    opts: &'a RunOptions,
    /// Names used inside defaults that have no value.
    missing: std::cell::RefCell<Vec<String>>,
}

impl Values<'_> {
    fn get(&self, name: &str, depth: usize) -> Option<String> {
        if let Some((_, v)) = self.opts.params.iter().rev().find(|(k, _)| k == name) {
            return Some(v.clone());
        }
        if self.opts.use_env
            && let Ok(v) = std::env::var(name)
        {
            return Some(v);
        }
        let default = self
            .def
            .parameters
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())?;
        if depth >= 8 {
            return Some(default);
        }
        Some(
            substitute(&default, &|n| self.get(n, depth + 1)).unwrap_or_else(|m| {
                let mut missing = self.missing.borrow_mut();
                for n in m {
                    if !missing.contains(&n) {
                        missing.push(n);
                    }
                }
                default
            }),
        )
    }
}

fn map_text(k: &StepKind, f: &mut impl FnMut(&str) -> String) -> StepKind {
    let o = |v: &Option<String>, f: &mut dyn FnMut(&str) -> String| v.as_deref().map(f);
    match k {
        StepKind::CsvInput {
            file,
            encoding,
            delimiter,
            header,
        } => StepKind::CsvInput {
            file: f(file),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
            header: *header,
        },
        StepKind::ExcelInput {
            file,
            sheet,
            header_row,
        } => StepKind::ExcelInput {
            file: f(file),
            sheet: o(sheet, f),
            header_row: *header_row,
        },
        StepKind::CsvOutput {
            file,
            encoding,
            delimiter,
        } => StepKind::CsvOutput {
            file: f(file),
            encoding: o(encoding, f),
            delimiter: o(delimiter, f),
        },
        StepKind::ExcelOutput { file } => StepKind::ExcelOutput { file: f(file) },
        StepKind::DbInput { url, query, table } => StepKind::DbInput {
            url: f(url),
            query: o(query, f),
            table: o(table, f),
        },
        StepKind::DbOutput {
            url,
            table,
            truncate,
        } => StepKind::DbOutput {
            url: f(url),
            table: f(table),
            truncate: *truncate,
        },
        StepKind::Select { columns } => StepKind::Select {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::Remove { columns } => StepKind::Remove {
            columns: columns.iter().map(|c| f(c)).collect(),
        },
        StepKind::Rename { columns } => StepKind::Rename {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Constant { columns } => StepKind::Constant {
            columns: columns.iter().map(|(a, b)| (f(a), f(b))).collect(),
        },
        StepKind::Cast { columns } => StepKind::Cast {
            columns: columns.iter().map(|(a, t)| (f(a), *t)).collect(),
        },
        StepKind::Filter { condition } => StepKind::Filter {
            condition: f(condition),
        },
        StepKind::Pass => StepKind::Pass,
    }
}

fn encoding(name: &Option<String>, step: &StepDef) -> Result<Option<TextEncoding>, String> {
    match name.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some(e) => e
            .parse::<TextEncoding>()
            .map(Some)
            .map_err(|_| format!("step `{}`: unknown encoding `{e}` (for example UTF-8, Shift_JIS, CP932, EUC-JP, GB18030, Big5, EUC-KR)", step.name)),
    }
}

fn delimiter(d: &Option<String>, step: &StepDef) -> Result<Option<u8>, String> {
    match d.as_deref() {
        None | Some("" | "auto") => Ok(None),
        Some("\\t" | "tab" | "\t") => Ok(Some(b'\t')),
        Some(s) if s.len() == 1 && s.is_ascii() => Ok(Some(s.as_bytes()[0])),
        Some(s) => Err(format!(
            "step `{}`: the delimiter must be one character (`,`, `;`, `|` or tab), not `{s}`",
            step.name
        )),
    }
}

fn open_source(step: &StepDef, input: &Endpoint) -> Result<Box<dyn RecordSource>, String> {
    if let StepKind::DbInput { url, query, table } = &step.kind {
        return crate::db_step::open_source(url, query.as_deref(), table.as_deref())
            .map_err(|e| format!("step `{}`: {e}", step.name));
    }
    let path = input.path().expect("a file input");
    let err = |e: String| format!("step `{}`: {}: {e}", step.name, path.display());
    if !path.is_file() {
        return Err(err("the file does not exist".into()));
    }
    Ok(match &step.kind {
        StepKind::CsvInput {
            encoding: enc,
            delimiter: del,
            header,
            ..
        } => {
            let options = CsvOptions {
                encoding: encoding(enc, step)?,
                delimiter: delimiter(del, step)?,
                header: match header {
                    None => HeaderMode::Auto,
                    Some(true) => HeaderMode::Yes,
                    Some(false) => HeaderMode::No,
                },
                ..CsvOptions::default()
            };
            Box::new(CsvSource::open(path, options).map_err(|e| err(e.message))?)
        }
        StepKind::ExcelInput {
            sheet, header_row, ..
        } => {
            let options = ExcelOptions {
                sheet: sheet.clone().map(SheetRef::Name),
                header: match header_row {
                    None => HeaderRow::Auto,
                    Some(0) => HeaderRow::None,
                    Some(n) => HeaderRow::Row(*n),
                },
                ..ExcelOptions::default()
            };
            Box::new(ExcelSource::open(path, options).map_err(|e| err(e.to_string()))?)
        }
        _ => unreachable!("checked"),
    })
}

fn transform(step: &StepDef) -> Result<Option<Box<dyn Transform>>, String> {
    Ok(match &step.kind {
        StepKind::Select { columns } => Some(Box::new(Select::new(columns.clone()))),
        StepKind::Remove { columns } => Some(Box::new(Remove::new(columns.clone()))),
        StepKind::Rename { columns } => Some(Box::new(Rename::new(columns.clone()))),
        StepKind::Cast { columns } => Some(Box::new(Cast::new(columns.clone()))),
        StepKind::Filter { condition } => {
            Some(Box::new(Where::new(condition).map_err(|e| {
                format!("step `{}`: condition: {e}", step.name)
            })?))
        }
        StepKind::Constant { columns } => {
            // Several constants: one AddConstant each.
            let mut chain: Vec<Box<dyn Transform>> = Vec::new();
            for (c, v) in columns {
                chain.push(Box::new(AddConstant::new(
                    c.clone(),
                    Value::Text(v.clone()),
                )));
            }
            Some(Box::new(Chain(chain)))
        }
        StepKind::Pass => None,
        _ => unreachable!("checked"),
    })
}

/// Several transforms as one step.
struct Chain(Vec<Box<dyn Transform>>);

impl Transform for Chain {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, hoppin_core::data::DataError> {
        let mut s = input.clone();
        for t in &mut self.0 {
            s = t.output_schema(&s)?;
        }
        Ok(s)
    }

    fn apply(
        &mut self,
        mut row: hoppin_core::data::Row,
    ) -> Result<crate::Outcome, hoppin_core::data::DataError> {
        for t in &mut self.0 {
            match t.apply(row)? {
                crate::Outcome::Keep(r) => row = r,
                other => return Ok(other),
            }
        }
        Ok(crate::Outcome::Keep(row))
    }
}

/// Opens a file that an output step wrote, for reading back (`hoppin hop
/// compare`): the same encoding and delimiter, a header row.
pub fn read_output(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
    let kind = match &step.kind {
        StepKind::CsvOutput {
            encoding,
            delimiter,
            ..
        } => StepKind::CsvInput {
            file: String::new(),
            encoding: encoding.clone(),
            delimiter: delimiter.clone().or_else(|| Some(",".into())),
            header: Some(true),
        },
        StepKind::ExcelOutput { .. } => StepKind::ExcelInput {
            file: String::new(),
            sheet: None,
            header_row: Some(1),
        },
        other => {
            return Err(format!(
                "step `{}`: reading back a {} step is not supported",
                step.name,
                other.type_name()
            ));
        }
    };
    let reader = StepDef {
        name: step.name.clone(),
        kind,
        note: None,
    };
    open_source(&reader, &Endpoint::File(path.to_path_buf()))
}

/// The same definition writing to `path` instead (the last step's file).
pub fn with_output_file(def: &PipelineDef, path: &Path) -> Result<PipelineDef, String> {
    let mut def = def.clone();
    let order: Vec<String> = def.chain()?.iter().map(|s| s.name.clone()).collect();
    let last = order.last().ok_or("the pipeline has no steps")?;
    let step = def
        .steps
        .iter_mut()
        .find(|s| s.name == *last)
        .expect("in the chain");
    match &mut step.kind {
        StepKind::CsvOutput { file, .. } | StepKind::ExcelOutput { file } => {
            *file = path.to_string_lossy().into_owned();
            Ok(def)
        }
        other => Err(format!(
            "the last step (`{}`) is {}; only file outputs can be redirected",
            step.name,
            other.type_name()
        )),
    }
}

/// Opens the input and checks every step's columns without writing
/// anything (`hoppin run --check`).
pub fn plan(def: &PipelineDef, opts: &RunOptions) -> Result<Plan, String> {
    plan_and_open(def, opts).map(|(plan, _)| plan)
}

/// The plan and the opened input (read once: a database query runs once).
fn plan_and_open(
    def: &PipelineDef,
    opts: &RunOptions,
) -> Result<(Plan, Box<dyn RecordSource>), String> {
    let (steps, input, output) = prepare(def, opts)?;
    let source = open_source(&steps[0], &input)?;
    let mut schema = source.schema().clone();
    let mut schemas = vec![schema.clone()];
    for s in &steps[1..steps.len() - 1] {
        if let Some(mut t) = transform(s)? {
            schema = t.output_schema(&schema).map_err(|e| {
                format!("step `{}` ({}): {}", s.name, s.kind.type_name(), e.message)
            })?;
        }
        schemas.push(schema.clone());
    }
    schemas.push(schema);
    Ok((
        Plan {
            steps,
            input,
            output,
            schemas,
        },
        source,
    ))
}

/// Runs the pipeline. The output is written under a temporary name and
/// moved into place at the end, so a failed run leaves no half-written
/// file (CSV output).
pub fn run(def: &PipelineDef, opts: &RunOptions) -> Result<RunResult, String> {
    let (plan, source) = plan_and_open(def, opts)?;
    let steps = &plan.steps;
    let mut pipeline = Pipeline::new(BoxedSource(source));
    for s in &steps[1..steps.len() - 1] {
        if let Some(t) = transform(s)? {
            pipeline = pipeline.boxed_transform(t);
        }
    }
    let out_step = &steps[steps.len() - 1];
    if let StepKind::DbOutput {
        url,
        table,
        truncate,
    } = &out_step.kind
    {
        let report = crate::db_step::run_into(pipeline, url, table, *truncate, &def.name)
            .map_err(|e| format!("step `{}`: {e}", out_step.name))?;
        return Ok(RunResult {
            input: plan.input,
            output: plan.output,
            report,
        });
    }
    let out_path = plan.output.path().expect("a file output").to_path_buf();
    if let Some(dir) = out_path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| {
            format!(
                "step `{}`: cannot create {}: {e}",
                out_step.name,
                dir.display()
            )
        })?;
    }
    let werr = |e: String| format!("step `{}`: {}: {e}", out_step.name, out_path.display());
    let report = match &out_step.kind {
        StepKind::CsvOutput {
            encoding: enc,
            delimiter: del,
            ..
        } => {
            let options = ConvertOptions {
                encoding: encoding(enc, out_step)?.unwrap_or(TextEncoding::Utf8),
                delimiter: delimiter(del, out_step)?.unwrap_or(b','),
                ..ConvertOptions::default()
            };
            let file = OutputFile::create(&out_path).map_err(|e| werr(e.to_string()))?;
            let mut sink = CsvSink::new(file, &options, out_path.to_string_lossy());
            let report = pipeline.run(&mut sink).map_err(|e| e.to_string())?;
            sink.into_inner()
                .commit()
                .map_err(|e| werr(e.to_string()))?;
            report
        }
        StepKind::ExcelOutput { .. } => {
            let mut sink = XlsxSink::create(&out_path).map_err(|e| werr(e.message))?;
            pipeline.run(&mut sink).map_err(|e| e.to_string())?
        }
        _ => unreachable!("checked"),
    };
    Ok(RunResult {
        input: plan.input,
        output: plan.output,
        report,
    })
}

struct BoxedSource(Box<dyn RecordSource>);

impl RecordSource for BoxedSource {
    fn schema(&self) -> &Schema {
        self.0.schema()
    }

    fn next_item(
        &mut self,
    ) -> Result<Option<hoppin_core::data::Item>, hoppin_core::data::DataError> {
        self.0.next_item()
    }

    fn name(&self) -> String {
        self.0.name()
    }
}
