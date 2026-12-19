//! `hoppin test`: runs pipeline tests (expected rows in CSV files).

use std::path::{Path, PathBuf};

use hoppin_engine::runner::read_env_file;
use hoppin_engine::unit_test;

pub const HELP: &str = "\
hoppin test: run pipeline tests

Usage:
  hoppin test [--param NAME=VALUE]... [--env-file FILE] [--json] <test.toml or folder>...

A test file names a pipeline and the rows some of its steps must produce:

  pipeline = \"sales.hoppin.toml\"
  [[expect]]
  step = \"by month\"
  file = \"expected/by-month.csv\"   # CSV with a header row
  order = [\"month\"]                 # sort both sides before comparing

The pipeline runs as usual (its outputs are written) and the rows of each
`expect` step are compared with the file: numbers by value (48 = 48.0),
Y / N = true / false, dates written either way. A folder runs every
*.test.toml file in it (and below). `hoppin hop import` turns Apache Hop
unit tests (metadata/unit-test/*.json) into test files.

The exit status is 0 when every test passes, 1 otherwise.

Options:
  --param NAME=VALUE  a value for the pipelines, over the tests' own
  --env-file FILE     NAME=VALUE lines (# comments), as for `hoppin run`
  --json              results as JSON
";

pub(crate) fn collect(p: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if p.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(p)
            .map_err(|e| format!("{}: {e}", p.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for e in entries {
            if e.is_dir() {
                collect(&e, out)?;
            } else if e.to_string_lossy().ends_with(".test.toml") {
                out.push(e);
            }
        }
        Ok(())
    } else if p.exists() {
        out.push(p.to_path_buf());
        Ok(())
    } else {
        Err(format!("{} does not exist", p.display()))
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut params = Vec::new();
    let mut env_file = Vec::new();
    let mut json = false;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--json" => json = true,
            "--param" | "-p" => {
                let v = it
                    .next()
                    .ok_or("--param needs NAME=VALUE, for example --param YM=202611")?;
                params.push(crate::run_cmd::split_param(v)?);
            }
            "--env-file" => {
                let f = it
                    .next()
                    .ok_or("--env-file needs a file of NAME=VALUE lines")?;
                env_file.extend(read_env_file(Path::new(f))?);
            }
            s if s.starts_with('-') => {
                return Err(format!("unknown option {s} (see `hoppin test --help`)"));
            }
            s => collect(Path::new(s), &mut files)?,
        }
    }
    if files.is_empty() {
        return Err(
            "give a test file or a folder of *.test.toml files, for example: hoppin test tests/"
                .into(),
        );
    }
    let mut failed = 0;
    let mut results = Vec::new();
    for f in &files {
        let r = unit_test::run_file(f, &params, &env_file);
        if !r.ok {
            failed += 1;
        }
        if json {
            results.push(serde_json::json!({
                "file": f.display().to_string(),
                "name": r.name,
                "ok": r.ok,
                "failures": r.failures,
                "seconds": r.elapsed.as_secs_f64(),
            }));
        } else {
            println!(
                "{} {} ({:.2} s)",
                if r.ok { "PASS" } else { "FAIL" },
                r.name,
                r.elapsed.as_secs_f64()
            );
            for m in &r.failures {
                println!("  {m}");
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({
                "passed": files.len() - failed,
                "failed": failed,
                "tests": results,
            })
        );
    } else {
        println!("{} passed, {} failed", files.len() - failed, failed);
    }
    Ok(u8::from(failed > 0))
}
