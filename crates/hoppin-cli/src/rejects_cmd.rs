//! Inspect and correct rows rejected by a recoverable run.

use hoppin_engine::recovery::{self, PreparedRun};
use std::path::PathBuf;

pub fn run(args: &[String]) -> Result<u8, String> {
    if args
        .first()
        .is_none_or(|arg| arg == "--help" || arg == "-h")
    {
        println!(
            "hoppin rejects show --run DIR --id N\nhoppin rejects replay --run DIR --id N --pipeline FILE --set COLUMN=VALUE [--execute]"
        );
        return Ok(0);
    }
    let action = &args[0];
    let mut run = None;
    let mut id = None;
    let mut pipeline = None;
    let mut sets = Vec::new();
    let mut params = Vec::new();
    let mut execute = false;
    let mut it = args[1..].iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--run" => run = Some(PathBuf::from(it.next().ok_or("--run needs a directory")?)),
            "--id" => {
                id = Some(
                    it.next()
                        .ok_or("--id needs a number")?
                        .parse::<u64>()
                        .map_err(|_| "invalid reject ID")?,
                )
            }
            "--pipeline" => {
                pipeline = Some(PathBuf::from(it.next().ok_or("--pipeline needs a file")?))
            }
            "--set" => sets.push(super::run_cmd::split_param(
                it.next().ok_or("--set needs COLUMN=VALUE")?,
            )?),
            "--param" => params.push(super::run_cmd::split_param(
                it.next().ok_or("--param needs NAME=VALUE")?,
            )?),
            "--execute" => execute = true,
            _ => return Err(format!("unknown rejects option {arg}")),
        }
    }
    let dir = run.ok_or("--run is required")?;
    let entry = recovery::read_rejected_entry(&dir, id.ok_or("--id is required")?)?;
    if action == "show" {
        if pipeline.is_some() || !sets.is_empty() || !params.is_empty() || execute {
            return Err("show accepts --run and --id".into());
        }
        println!("{}: {}: {}", entry.id, entry.step, entry.rejected.reason);
        if let (Some(schema), Some(row)) = (&entry.schema, &entry.row) {
            for (field, value) in schema.fields.iter().zip(&row.values) {
                println!("{} = {}", field.name, value);
            }
        } else {
            println!("No typed row is available.");
        }
        return Ok(0);
    }
    if action != "replay" {
        return Err(format!("unknown rejects command {action}"));
    }
    let pipeline = pipeline.ok_or("--pipeline is required")?;
    if sets.is_empty() {
        return Err("give at least one --set COLUMN=VALUE".into());
    }
    let schema = entry.schema.as_ref().ok_or("rejected row has no schema")?;
    let mut row = entry
        .row
        .clone()
        .ok_or("rejected row has no typed values")?;
    let mut seen = std::collections::HashSet::new();
    for (column, value) in sets {
        if !seen.insert(column.clone()) {
            return Err(format!("duplicate correction for {column}"));
        }
        let index = schema
            .index_of(&column)
            .ok_or_else(|| format!("column `{column}` not found"))?;
        row.values[index] = hoppin_core::data::Value::Text(value);
    }
    let def = hoppin_engine::definition::read(&pipeline)?;
    let opts = hoppin_engine::runner::RunOptions {
        base_dir: pipeline
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf(),
        params,
        use_env: true,
        ..Default::default()
    };
    let steps = hoppin_engine::runner::resolve_replay_steps(&def, &opts)?;
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let output = manifest.outputs.first().ok_or("no output")?;
    let mut name = entry.step.clone();
    let rejecting = steps
        .iter()
        .find(|step| step.name == name)
        .ok_or("rejecting step missing")?;
    let mut downstream = Vec::new();
    while name != output.step {
        let next: Vec<_> = manifest
            .links
            .iter()
            .filter(|link| link.0 == name)
            .collect();
        if next.len() != 1 {
            return Err("reject replay requires a single path".into());
        }
        name = next[0].1.clone();
        if name != output.step {
            downstream.push(
                steps
                    .iter()
                    .find(|step| step.name == name)
                    .ok_or("downstream step missing")?
                    .clone(),
            );
        }
        if downstream.len() > steps.len() {
            return Err("cyclic replay path".into());
        }
    }
    let (_, validated) = recovery::transform_corrected_row(
        &dir,
        &entry,
        rejecting,
        row.clone(),
        &downstream,
        &output.step,
    )?;
    let url = steps
        .iter()
        .find_map(|step| match &step.kind {
            hoppin_engine::definition::StepKind::DbOutput { url, .. }
                if step.name == output.step =>
            {
                Some(url)
            }
            _ => None,
        })
        .ok_or("output connection missing")?;
    if execute {
        recovery::replay_corrected_row(
            &dir,
            entry.id,
            rejecting,
            row,
            &downstream,
            &output.step,
            url,
        )?;
        println!("replayed reject {}", entry.id);
    } else {
        println!(
            "reject {} passes validation; {} output fields",
            entry.id,
            validated.values.len()
        );
    }
    Ok(0)
}
