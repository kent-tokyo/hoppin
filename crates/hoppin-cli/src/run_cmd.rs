//! `hoppin run`: runs a pipeline definition file.

use std::path::PathBuf;

use hoppin_engine::definition;
use hoppin_engine::runner::{self, RunOptions};

pub const HELP: &str = "\
hoppin run: run a pipeline definition (.toml)

Usage:
  hoppin run [--param NAME=VALUE]... [--check] <pipeline.toml>

A definition lists steps: inputs (csv-input, excel-input, db-input),
transforms (select, remove, rename, constant, cast, filter, pass) and
outputs (csv-output, excel-output, db-output), and [[hops]] between them
for branches, merges, a filter's `false` rows and `error` rows. `hoppin hop
import` writes one from an Apache Hop pipeline; see docs/pipelines.md.
Every step runs on its own thread.

Options:
  --param NAME=VALUE  value for ${NAME}; overrides the environment variable
                      and the default under [parameters]
  --check             open the inputs and check every step's columns, then
                      print the columns after each step; nothing is written

Relative paths in the file are relative to the file's folder. Outputs are
all-or-nothing: files are written under temporary names and database rows
held in an open transaction until every step has finished.

Exit status: 0 success, 2 finished but some rows were rejected, 1 error.
";

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut params = Vec::new();
    let mut check = false;
    let mut file: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--check" => check = true,
            "--param" | "-p" => {
                let v = it
                    .next()
                    .ok_or("--param needs NAME=VALUE, for example --param YM=202611")?;
                params.push(split_param(v)?);
            }
            s if s.starts_with("--param=") => params.push(split_param(&s["--param=".len()..])?),
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin run --help`)"));
            }
            s => {
                if file.is_some() {
                    return Err(format!("give one definition file (got a second one: {s})"));
                }
                file = Some(PathBuf::from(s));
            }
        }
    }
    let file = file.ok_or("give a pipeline definition file, for example: hoppin run sales.toml")?;
    let def = definition::read(&file)?;
    let opts = RunOptions {
        base_dir: file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        params,
        use_env: true,
    };
    let label = if def.name.is_empty() {
        file.display().to_string()
    } else {
        def.name.clone()
    };
    if check {
        let plan = runner::plan(&def, &opts)?;
        println!("{label}: {} -> {}", ends(&plan.inputs), ends(&plan.outputs));
        for (s, schema) in plan.steps.iter().zip(&plan.schemas) {
            let cols: Vec<String> = schema
                .fields
                .iter()
                .map(|f| format!("{} {}", f.name, f.ty))
                .collect();
            println!("  {} ({}): {}", s.name, s.kind.type_name(), cols.join(", "));
        }
        println!("ok: every step's columns check out; nothing was written");
        return Ok(0);
    }
    let r = runner::run(&def, &opts)?;
    let rep = &r.report;
    let n = hoppin_csv::inspect::thousands;
    println!(
        "{label}: {} -> {}: {} rows read, {} written, {} left out by filters, {} rejected ({:.2} s)",
        ends(&r.inputs),
        ends(&r.outputs),
        n(rep.read),
        n(rep.written),
        n(rep.skipped),
        n(rep.rejected),
        rep.elapsed.as_secs_f64()
    );
    let graph = r.inputs.len() > 1
        || r.outputs.len() > 1
        || r.steps.iter().any(|s| s.to_false > 0 || s.to_error > 0);
    if graph {
        for s in &r.steps {
            let mut extra = String::new();
            for (k, v) in [
                ("left out", s.skipped),
                ("to false route", s.to_false),
                ("to error route", s.to_error),
                ("rejected", s.rejected),
            ] {
                if v > 0 {
                    extra.push_str(&format!(", {} {k}", n(v)));
                }
            }
            println!(
                "  {} ({}): {} in, {} out{extra}",
                s.name,
                s.kind,
                n(s.rows_in),
                n(s.rows_out)
            );
        }
    }
    for rej in rep.rejects.iter().take(10) {
        eprintln!("  rejected: {}: {}", rej.location, rej.reason);
    }
    if rep.rejected > 10 {
        eprintln!("  ... and {} more", n(rep.rejected - 10));
    }
    Ok(if rep.rejected > 0 { 2 } else { 0 })
}

fn split_param(s: &str) -> Result<(String, String), String> {
    let (k, v) = s
        .split_once('=')
        .ok_or_else(|| format!("--param {s}: write NAME=VALUE, for example --param YM=202611"))?;
    let k = k.trim();
    if k.is_empty() {
        return Err(format!("--param {s}: the name is empty"));
    }
    Ok((k.to_string(), v.to_string()))
}

fn ends(list: &[(String, runner::Endpoint)]) -> String {
    list.iter()
        .map(|(_, e)| e.display())
        .collect::<Vec<_>>()
        .join(" + ")
}
