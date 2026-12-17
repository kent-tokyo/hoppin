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

/// What a run did.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub input: PathBuf,
    pub output: PathBuf,
    pub report: RunReport,
}

/// A checked plan: the steps in order with every `${...}` replaced, and the
/// schema after each step.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<StepDef>,
    pub input: PathBuf,
    pub output: PathBuf,
    /// Schema after each step (same order as `steps`).
    pub schemas: Vec<Schema>,
}

/// Replaces parameters, orders the steps and checks the shape: one input
/// first, one output last, transforms between.
fn prepare(
    def: &PipelineDef,
    opts: &RunOptions,
) -> Result<(Vec<StepDef>, PathBuf, PathBuf), String> {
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
    let lookup = |name: &str| -> Option<String> {
        if let Some((_, v)) = opts.params.iter().rev().find(|(k, _)| k == name) {
            return Some(v.clone());
        }
        if opts.use_env
            && let Ok(v) = std::env::var(name)
        {
            return Some(v);
        }
        def.parameters
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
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
            "the first step (`{}`) must read data (csv-input or excel-input), not {}",
            first.name,
            first.kind.type_name()
        ));
    }
    if steps.len() < 2 || !last.kind.is_output() {
        return Err(format!(
            "the last step (`{}`) must write data (csv-output or excel-output), not {}",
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
    let file_of = |k: &StepKind| match k {
        StepKind::CsvInput { file, .. }
        | StepKind::ExcelInput { file, .. }
        | StepKind::CsvOutput { file, .. }
        | StepKind::ExcelOutput { file } => resolve_path(file, &opts.base_dir),
        _ => unreachable!("checked"),
    };
    let input = file_of(&first.kind);
    let output = file_of(&last.kind);
    if same_file(&input, &output) {
        return Err(format!(
            "the output {} is the input file; write to another file",
            output.display()
        ));
    }
    Ok((steps, input, output))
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

fn open_source(step: &StepDef, path: &Path) -> Result<Box<dyn RecordSource>, String> {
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

/// Opens the input and checks every step's columns without writing
/// anything (`hoppin run --check`).
pub fn plan(def: &PipelineDef, opts: &RunOptions) -> Result<Plan, String> {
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
    Ok(Plan {
        steps,
        input,
        output,
        schemas,
    })
}

/// Runs the pipeline. The output is written under a temporary name and
/// moved into place at the end, so a failed run leaves no half-written
/// file (CSV output).
pub fn run(def: &PipelineDef, opts: &RunOptions) -> Result<RunResult, String> {
    let plan = plan(def, opts)?;
    let steps = &plan.steps;
    let source = open_source(&steps[0], &plan.input)?;
    let mut pipeline = Pipeline::new(BoxedSource(source));
    for s in &steps[1..steps.len() - 1] {
        if let Some(t) = transform(s)? {
            pipeline = pipeline.boxed_transform(t);
        }
    }
    let out_step = &steps[steps.len() - 1];
    if let Some(dir) = plan.output.parent()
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
    let werr = |e: String| format!("step `{}`: {}: {e}", out_step.name, plan.output.display());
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
            let file = OutputFile::create(&plan.output).map_err(|e| werr(e.to_string()))?;
            let mut sink = CsvSink::new(file, &options, plan.output.to_string_lossy());
            let report = pipeline.run(&mut sink).map_err(|e| e.to_string())?;
            sink.into_inner()
                .commit()
                .map_err(|e| werr(e.to_string()))?;
            report
        }
        StepKind::ExcelOutput { .. } => {
            let mut sink = XlsxSink::create(&plan.output).map_err(|e| werr(e.message))?;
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
