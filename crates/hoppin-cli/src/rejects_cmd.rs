//! Inspect and correct rows rejected by a recoverable run.

use hoppin_engine::recovery::{self, PreparedRun};
use std::path::PathBuf;

pub fn run(args: &[String]) -> Result<u8, String> {
    run_one(args, None)
}

fn run_one(args: &[String], batch: Option<&recovery::RejectedBatch>) -> Result<u8, String> {
    if args
        .first()
        .is_none_or(|arg| arg == "--help" || arg == "-h")
    {
        println!(
            "hoppin rejects list --run DIR [--step NAME] [--column NAME] [--reason TEXT] [--status resolved|unresolved --connection STEP=URL]\nhoppin rejects show --run DIR --id N\nhoppin rejects replay --run DIR --id N --pipeline FILE --set COLUMN=VALUE [--execute]\nhoppin rejects replay-batch --run DIR --pipeline FILE --corrections FILE [--execute]"
        );
        return Ok(0);
    }
    let action = &args[0];
    if action == "list" {
        return list(&args[1..]);
    }
    if action == "replay-batch" {
        return replay_batch(&args[1..]);
    }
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
    let id = id.ok_or("--id is required")?;
    let entry = if let Some(batch) = batch {
        batch
            .entry(id)
            .cloned()
            .ok_or_else(|| format!("rejected row {id} not found"))?
    } else {
        recovery::read_rejected_entry(&dir, id)?
    };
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
        if let Some(batch) = batch {
            batch.replay(entry.id, rejecting, row, &downstream, &output.step, url)?;
        } else {
            recovery::replay_corrected_row(
                &dir,
                entry.id,
                rejecting,
                row,
                &downstream,
                &output.step,
                url,
            )?;
        }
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

fn list(args: &[String]) -> Result<u8, String> {
    let mut dir = None;
    let mut step = None;
    let mut column = None;
    let mut reason = None;
    let mut status = None;
    let mut connection = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let value = iter.next().ok_or_else(|| format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--run" => dir = Some(PathBuf::from(value)),
            "--step" => step = Some(value.as_str()),
            "--column" => column = Some(value.as_str()),
            "--reason" => reason = Some(value.as_str()),
            "--status" => status = Some(value.as_str()),
            "--connection" => connection = Some(value.as_str()),
            _ => return Err(format!("unknown list option {arg}")),
        }
    }
    let dir = dir.ok_or("--run is required")?;
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if status.is_some_and(|s| s != "resolved" && s != "unresolved") {
        return Err("--status must be resolved or unresolved".into());
    }
    if status.is_some() && connection.is_none() {
        return Err("--status requires --connection STEP=URL".into());
    }
    let resolved = if let Some(c) = connection {
        let (name, url) = super::run_cmd::split_param(c)?;
        let output = manifest.outputs.first().ok_or("no output")?;
        if manifest.outputs.len() != 1 || name != output.step {
            return Err("status requires the run's single output connection".into());
        }
        // Use the existing validation, including the connection identity.
        let connections = std::collections::HashMap::from([(name, url.clone())]);
        Some(recovery::resolved_rejections(&dir, &connections)?)
    } else {
        None
    };
    for entry in recovery::read_rejected_entries(&dir)? {
        let id = entry.id;
        if step.is_some_and(|v| v != entry.step)
            || column.is_some_and(|v| entry.rejected.location.column.as_deref() != Some(v))
            || reason.is_some_and(|v| !entry.rejected.reason.contains(v))
        {
            continue;
        }
        let state = if let Some(resolved) = &resolved {
            if resolved.contains(&id) {
                "resolved"
            } else {
                "unresolved"
            }
        } else {
            "unknown"
        };
        if status.is_some_and(|v| v != state) {
            continue;
        }
        println!(
            "{}",
            serde_json::json!({"id":id,"step":entry.step,"column":entry.rejected.location.column,"reason":entry.rejected.reason,"status":state,"typed":entry.row.is_some()})
        );
    }
    Ok(0)
}

/// Apply a JSON array of {"id": number, "set": {"column": "value"}}.
fn replay_batch(args: &[String]) -> Result<u8, String> {
    let mut dir = None;
    let mut pipeline = None;
    let mut corrections = None;
    let mut params = Vec::new();
    let mut execute = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--run" => dir = Some(iter.next().ok_or("--run needs a directory")?.clone()),
            "--pipeline" => pipeline = Some(iter.next().ok_or("--pipeline needs a file")?.clone()),
            "--corrections" => {
                corrections = Some(
                    iter.next()
                        .ok_or("--corrections needs a JSON file")?
                        .clone(),
                )
            }
            "--param" => params.push(iter.next().ok_or("--param needs NAME=VALUE")?.clone()),
            "--execute" => execute = true,
            _ => return Err(format!("unknown replay-batch option {arg}")),
        }
    }
    let dir = dir.ok_or("--run is required")?;
    let pipeline = pipeline.ok_or("--pipeline is required")?;
    let file = corrections.ok_or("--corrections is required")?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Correction {
        id: u64,
        set: std::collections::BTreeMap<String, String>,
    }
    let items: Vec<Correction> =
        serde_json::from_slice(&std::fs::read(file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut ids = std::collections::HashSet::new();
    if items.is_empty()
        || items
            .iter()
            .any(|item| item.id == 0 || item.set.is_empty() || !ids.insert(item.id))
    {
        return Err(
            "corrections must contain distinct positive IDs and nonempty set objects".into(),
        );
    }
    let batch = recovery::RejectedBatch::open(std::path::Path::new(&dir))?;
    let mut failed = false;
    for item in items {
        let mut row_args = vec![
            "replay".into(),
            "--run".into(),
            dir.clone(),
            "--pipeline".into(),
            pipeline.clone(),
            "--id".into(),
            item.id.to_string(),
        ];
        for param in &params {
            row_args.extend(["--param".into(), param.clone()]);
        }
        for (column, value) in item.set {
            row_args.extend(["--set".into(), format!("{column}={value}")]);
        }
        if execute {
            row_args.push("--execute".into());
        }
        match run_one(&row_args, Some(&batch)) {
            Ok(0) => {}
            Ok(code) => {
                failed = true;
                eprintln!("reject {} returned {code}", item.id);
            }
            Err(error) => {
                failed = true;
                eprintln!("reject {}: {error}", item.id);
            }
        }
    }
    Ok(if failed { 2 } else { 0 })
}
