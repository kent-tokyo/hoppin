//! `hoppin run`: runs a pipeline or workflow definition file.

mod approvals;

use hoppin_core::limits;
use std::path::PathBuf;

use hoppin_engine::runner::{self, RunOptions};
use hoppin_engine::{definition, design, workflow};

pub const HELP: &str = "\
hoppin run: run a pipeline or workflow definition (.toml)

Usage:
  hoppin run [--param NAME=VALUE]... [--env-file FILE] [--check] [--json]
             [--full] [--threads N] [--memory SIZE] [--step-memory SIZE] <pipeline.toml | workflow.toml>

A definition lists steps: inputs (csv-input, excel-input, json-input,
parquet-input, fixed-width-input, dbf-input, avro-input, access-input,
arrow-input, regex-input, sas-input, spss-input, stata-input, shapefile-input, geojson-input,
geopackage-input, ltsv-input, ltsv-output, dbf-output, ods-output,
elasticsearch-input, trino-input, rest-input, db-input, clickhouse-input,
firebird-input,
cassandra-input,
dynamodb-input), transforms (select, remove, rename, constant, cast, filter,
pass) and outputs (csv-output, excel-output, json-output, parquet-output,
fixed-width-output, avro-output, arrow-output, db-output, elasticsearch-output,
clickhouse-output, firebird-output,
cassandra-output,
dynamodb-output), and [[hops]] between them
for branches, merges, a filter's `false` rows and `error` rows. `hoppin hop
import` writes one from an Apache Hop pipeline; see docs/pipelines.md.
Every step runs on its own thread.

A workflow lists [[actions]] (pipeline, workflow, sql, file-exists,
file-fresh, copy-files, move-files, delete-files, create-folder, log, wait, success,
fail) and [[hops]] followed on success, failure or always; see
docs/workflows.md.

Options:
  --param NAME=VALUE  value for ${NAME}; overrides the environment variable
                      and the default under [parameters]
  --env-file FILE     NAME=VALUE lines (# comments): values after --param
                      and environment variables, before the defaults.
                      `hoppin vars` shows every value and where it came from
  --json              print the result as JSON (also when it fails)
  --check             open the inputs and check every step's columns, then
                      print the columns after each step; nothing is written.
                      Also warns about likely mistakes in the design (hidden
                      failures, rows added twice, ...); see
                      docs/design-check.md. The exit status stays 0
  --strict[=notes]    exit 3 on a warning (or a note) of that check, or when
                      a definition lost brackets in an older Hop import.
                      Without --check: run only when the check passes
  --update-approvals  with --check: give the accept-findings entries without
                      a content mark one, in the file
  --full              db-input steps with `incremental` read every row, not
                      only the rows after the saved checkpoint (the new
                      checkpoint is still saved, in NAME.state.json next to
                      the definition)
  --threads N         threads to work with (default one for each CPU). 1 uses
                      the least memory. Also HOPPIN_THREADS
  --memory SIZE       memory the sort, join, group and other holding steps of
                      a pipeline share equally (not a limit on the whole
                      program). Also HOPPIN_MEMORY
  --step-memory SIZE  what a sort, join or other holding step keeps in memory
                      before it writes temporary files (default 256m; e.g. 1g),
                      unless the step has `memory`. Also HOPPIN_STEP_MEMORY
  --atomic-incremental NAME
                      commit each DB batch with its destination checkpoint
  --batch-size N      rows per atomic incremental batch (default 10000)
  --reconcile --missing-keys FILE
                      reconcile an atomic lookback job and write absent keys
  --reconcile-from TIMESTAMP --reconcile-until TIMESTAMP
                      optional half-open timestamp bounds
  --recoverable DIR   save local CSV/Excel pipeline outputs in a new directory
                      before appending to SQLite, PostgreSQL or MySQL
  --resume-from NAME  start a workflow at the named action and follow its hops
  --resume DIR        apply a previously saved run; give each output connection
                      as --connection STEP=URL

Relative paths in the file are relative to the file's folder. In ordinary
runs, files are written under temporary names and database rows held in
an open transaction until every step has finished. Atomic incremental
runs make each completed batch visible immediately.

${NAME:-text} uses text when NAME has no value; any other ${NAME} without
a value is an error.

Exit status: 0 success, 2 finished but some rows were rejected, 1 error
(a workflow: 0 success, 1 failed), 3 stopped or failed by --strict.
";

pub fn run(args: &[String]) -> Result<u8, String> {
    let json = args.iter().any(|a| a == "--json");
    match execute(args, json) {
        Err(e) if json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "ok": false, "error": e }))
                    .expect("JSON")
            );
            Ok(1)
        }
        r => r,
    }
}

/// The options of `hoppin run`.
struct RunArgs<'a> {
    params: Vec<(String, String)>,
    env_file: Vec<(String, String)>,
    check: bool,
    /// With `--check`: the least level that makes the exit status 3.
    strict: Option<design::Level>,
    update_approvals: bool,
    full: bool,
    recoverable: Option<PathBuf>,
    atomic_incremental: Option<&'a String>,
    batch_size: Option<usize>,
    reconcile: bool,
    reconcile_from: Option<String>,
    reconcile_until: Option<String>,
    missing_keys: Option<PathBuf>,
    resume: Option<PathBuf>,
    resume_from: Option<String>,
    connections: std::collections::HashMap<String, String>,
    file: Option<PathBuf>,
}

/// `None` after printing the help.
fn parse_run_args<'a>(args: &'a [String]) -> Result<Option<RunArgs<'a>>, String> {
    let mut params = Vec::new();
    let mut env_file = Vec::new();
    let mut check = false;
    let mut strict = None;
    let mut update_approvals = false;
    let mut full = false;
    let mut recoverable = None;
    let mut atomic_incremental = None;
    let mut batch_size = None;
    let mut reconcile = false;
    let mut reconcile_from = None;
    let mut reconcile_until = None;
    let mut missing_keys = None;
    let mut resume = None;
    let mut resume_from = None;
    let mut connections = std::collections::HashMap::new();
    let mut file: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "--check" => check = true,
            "--strict" => strict = Some(design::Level::Warning),
            "--strict=notes" => strict = Some(design::Level::Note),
            "--update-approvals" => update_approvals = true,
            "--full" => full = true,
            "--threads" => {
                let n = it.next().ok_or("--threads needs a number")?;
                limits::set_threads(
                    limits::parse_threads(n).map_err(|e| format!("--threads: {e}"))?,
                );
            }
            "--memory" => {
                let n = it.next().ok_or("--memory needs a size such as 1g")?;
                limits::set_memory(limits::parse_bytes(n).map_err(|e| format!("--memory: {e}"))?);
            }
            "--step-memory" => {
                let n = it.next().ok_or("--step-memory needs a size such as 1g")?;
                limits::set_step_memory(
                    limits::parse_bytes(n).map_err(|e| format!("--step-memory: {e}"))?,
                );
            }
            "--atomic-incremental" => {
                atomic_incremental =
                    Some(it.next().ok_or("--atomic-incremental needs a job name")?);
            }
            "--reconcile" => reconcile = true,
            "--reconcile-from" => {
                reconcile_from = Some(
                    it.next()
                        .ok_or("--reconcile-from needs a timestamp")?
                        .to_string(),
                )
            }
            "--reconcile-until" => {
                reconcile_until = Some(
                    it.next()
                        .ok_or("--reconcile-until needs a timestamp")?
                        .to_string(),
                )
            }
            "--missing-keys" => {
                missing_keys = Some(PathBuf::from(
                    it.next().ok_or("--missing-keys needs a new file")?,
                ))
            }
            "--batch-size" => {
                batch_size = Some(
                    it.next()
                        .ok_or("--batch-size needs a row count")?
                        .parse::<usize>()
                        .map_err(|_| "invalid --batch-size")?,
                );
            }
            "--recoverable" => {
                recoverable = Some(PathBuf::from(
                    it.next().ok_or("--recoverable needs a new directory")?,
                ))
            }
            "--resume-from" => {
                resume_from = Some(
                    it.next()
                        .ok_or("--resume-from needs an action name")?
                        .clone(),
                );
            }
            "--resume" => {
                resume = Some(PathBuf::from(
                    it.next().ok_or("--resume needs a run directory")?,
                ))
            }
            "--connection" => {
                let (name, value) = split_param(it.next().ok_or("--connection needs STEP=URL")?)?;
                if connections.insert(name, value).is_some() {
                    return Err("duplicate --connection step".into());
                }
            }
            "--json" => {}
            "--env-file" => env_file.extend(env_file_arg(it.next())?),
            "--param" | "-p" => params.push(param_arg(it.next())?),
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
    if (batch_size.is_some() && atomic_incremental.is_none())
        || (atomic_incremental.is_some()
            && (check || full || recoverable.is_some() || resume.is_some()))
    {
        return Err("--batch-size requires --atomic-incremental; atomic runs cannot use --check, --full, --recoverable or --resume".into());
    }
    if update_approvals && !check {
        return Err("--update-approvals requires --check".into());
    }
    if reconcile && (atomic_incremental.is_none() || missing_keys.is_none() || batch_size.is_some())
    {
        return Err(
            "--reconcile requires --atomic-incremental and --missing-keys, without --batch-size"
                .into(),
        );
    }
    if !reconcile
        && (reconcile_from.is_some() || reconcile_until.is_some() || missing_keys.is_some())
    {
        return Err("reconciliation bounds and --missing-keys require --reconcile".into());
    }
    Ok(Some(RunArgs {
        params,
        env_file,
        check,
        strict,
        update_approvals,
        full,
        recoverable,
        atomic_incremental,
        batch_size,
        reconcile,
        reconcile_from,
        reconcile_until,
        missing_keys,
        resume,
        resume_from,
        connections,
        file,
    }))
}

fn execute(args: &[String], json: bool) -> Result<u8, String> {
    limits::check_env()?;
    let Some(RunArgs {
        params,
        env_file,
        check,
        strict,
        update_approvals,
        full,
        recoverable,
        atomic_incremental,
        batch_size,
        reconcile,
        reconcile_from,
        reconcile_until,
        missing_keys,
        resume,
        resume_from,
        connections,
        file,
    }) = parse_run_args(args)?
    else {
        return Ok(0);
    };
    if let Some(dir) = resume {
        if file.is_some()
            || recoverable.is_some()
            || check
            || strict.is_some()
            || full
            || resume_from.is_some()
            || !params.is_empty()
            || !env_file.is_empty()
        {
            return Err("--resume accepts only --connection and --json".into());
        }
        let counts = hoppin_engine::recovery::apply_captured_run(&dir, &connections)?;
        let remaining = hoppin_engine::recovery::remaining_rejections(&dir, &connections)?;
        let prepared: hoppin_engine::recovery::PreparedRun = serde_json::from_slice(
            &std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if json {
            println!(
                "{}",
                serde_json::json!({"ok": true, "outputs": counts, "rejected": prepared.rejected, "unresolved": remaining})
            );
        } else {
            println!(
                "resumed {} outputs; {} rows rejected, {} unresolved",
                counts.len(),
                prepared.rejected,
                remaining
            );
        }
        return Ok(if remaining > 0 { 2 } else { 0 });
    }
    if !connections.is_empty() {
        return Err("--connection requires --resume".into());
    }
    if recoverable.is_some() && (check || full) {
        return Err("--recoverable cannot be used with --check or --full".into());
    }
    let file = file.ok_or("give a pipeline definition file, for example: hoppin run sales.toml")?;
    let src = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let base_dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    // Definitions converted by an older Hoppin: warned about, and a reason
    // to stop with `--strict`.
    let old = crate::hop_diff::old_conversions(&file, &base_dir);
    for message in &old {
        eprintln!("warning: {message}");
    }
    if workflow::is_workflow(&src) {
        if recoverable.is_some() || atomic_incremental.is_some() {
            return Err("recoverable and atomic incremental runs require a pipeline".into());
        }
        let def = workflow::parse(&src).map_err(|e| format!("{}: {e}", file.display()))?;
        let opts = RunOptions {
            quality_review: None,
            reference_trace: None,
            base_dir,
            params,
            use_env: true,
            env_file,
            state_file: None,
            full,
            progress: None,
            cancel: None,
            reject_file: None,
            resume_from,
            result_rows: None,
            capture: None,
            fail_on_rejected: false,
        };
        if let Some(level) = strict
            && !check
            && let Some(status) = refused(design::check_workflow(&def, &opts), &old, level, json)
        {
            return Ok(status);
        }
        let checking = check.then_some(Checking {
            strict,
            update_approvals,
            old,
        });
        return run_workflow(&file, &def, &opts, checking, json);
    }
    if resume_from.is_some() {
        return Err("--resume-from requires a workflow".into());
    }
    let def = definition::read(&file)?;
    let opts = RunOptions {
        base_dir: file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        params,
        use_env: true,
        env_file,
        state_file: Some(hoppin_engine::checkpoint::state_file(&file)),
        full,
        progress: None,
        cancel: None,
        reject_file: None,
        resume_from: None,
        result_rows: None,
        capture: None,
        fail_on_rejected: false,
        quality_review: None,
        reference_trace: None,
    };
    if let Some(level) = strict
        && !check
        && let Some(status) = refused(design::check_pipeline(&def, &opts), &old, level, json)
    {
        return Ok(status);
    }
    if let Some(name) = atomic_incremental {
        let report = if reconcile {
            hoppin_engine::incremental::reconcile(
                &def,
                &opts,
                name,
                &hoppin_engine::incremental::ReconcileRequest {
                    from: reconcile_from,
                    until: reconcile_until,
                    missing_keys: missing_keys.expect("validated report path"),
                },
            )?
        } else {
            hoppin_engine::incremental::run(&def, &opts, name, batch_size.unwrap_or(10_000))?
        };
        if json {
            let value = if reconcile {
                serde_json::json!({"ok": true, "rows": report.rows, "batches": report.batches, "missing": report.missing})
            } else {
                serde_json::json!({"ok": true, "rows": report.rows, "batches": report.batches})
            };
            println!("{value}");
        } else {
            if reconcile {
                println!(
                    "reconciled {} rows; {} destination-only keys reported",
                    report.rows, report.missing
                );
            } else {
                println!(
                    "committed {} rows in {} incremental batches",
                    report.rows, report.batches
                );
            }
        }
        return Ok(0);
    }
    if let Some(dir) = recoverable {
        let plan = runner::plan(&def, &opts)?;
        let connections: std::collections::HashMap<String, String> = plan
            .outputs
            .iter()
            .filter_map(|(name, endpoint)| match endpoint {
                runner::Endpoint::Db { url, .. } => Some((name.clone(), url.clone())),
                _ => None,
            })
            .collect();
        let prepared = hoppin_engine::recovery::prepare_captured_run(&def, &opts, &dir)?;
        let counts = hoppin_engine::recovery::apply_captured_run(&dir, &connections)?;
        if json {
            println!(
                "{}",
                serde_json::json!({"ok": true, "outputs": counts, "rejected": prepared.rejected, "run_dir": dir})
            );
        } else {
            println!(
                "completed {} outputs; {} rows rejected; run saved in {}",
                counts.len(),
                prepared.rejected,
                dir.display()
            );
        }
        return Ok(if prepared.rejected > 0 { 2 } else { 0 });
    }
    let label = if def.name.is_empty() {
        file.display().to_string()
    } else {
        def.name.clone()
    };
    if check {
        let checking = Checking {
            strict,
            update_approvals,
            old,
        };
        let plan = runner::plan(&def, &opts)?;
        let mut found = design::check_pipeline(&def, &opts);
        checking.update(&file, &mut found)?;
        if json {
            let steps: Vec<serde_json::Value> = plan
                .steps
                .iter()
                .zip(&plan.schemas)
                .zip(&plan.how)
                .map(|((s, schema), how)| {
                    let columns: Vec<serde_json::Value> = schema
                        .fields
                        .iter()
                        .map(|f| serde_json::json!({ "name": f.name, "type": f.ty.to_string() }))
                        .collect();
                    let mut step = serde_json::json!({ "name": s.name, "type": s.kind.type_name(), "columns": columns });
                    if let Some(how) = how {
                        step["how"] = serde_json::json!(how);
                    }
                    step
                })
                .collect();
            return Ok(print_check(
                serde_json::json!({
                    "ok": true, "kind": "pipeline", "name": label, "steps": steps,
                }),
                found,
                &checking,
            ));
        }
        println!("{label}: {} -> {}", ends(&plan.inputs), ends(&plan.outputs));
        for ((s, schema), how) in plan.steps.iter().zip(&plan.schemas).zip(&plan.how) {
            let cols: Vec<String> = schema
                .fields
                .iter()
                .map(|f| format!("{} {}", f.name, f.ty))
                .collect();
            println!("  {} ({}): {}", s.name, s.kind.type_name(), cols.join(", "));
            if let Some(how) = how {
                println!("    runs {how}");
            }
        }
        println!("ok: every step's columns check out; nothing was written");
        return Ok(print_findings(&found, &checking));
    }
    let r = runner::run(&def, &opts)?;
    let rep = &r.report;
    if json {
        let ends = |l: &[(String, runner::Endpoint)]| -> Vec<serde_json::Value> {
            l.iter()
                .map(|(name, e)| serde_json::json!({ "step": name, "target": e.display() }))
                .collect()
        };
        let steps: Vec<serde_json::Value> = r
            .steps
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name,
                    "type": s.kind,
                    "rows_in": s.rows_in,
                    "rows_out": s.rows_out,
                    "left_out": s.skipped,
                    "to_false_route": s.to_false,
                    "to_error_route": s.to_error,
                    "rejected": s.rejected,
                    "reasons": s.reasons.iter().map(|r| serde_json::json!({
                        "column": r.column, "reason": r.reason, "rows": r.rows,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let rejects: Vec<serde_json::Value> = rep
            .rejects
            .iter()
            .map(|x| serde_json::json!({ "location": x.location, "reason": x.reason }))
            .collect();
        let out = serde_json::json!({
            "ok": true,
            "kind": "pipeline",
            "name": label,
            "status": if rep.rejected > 0 { "rejected_rows" } else { "success" },
            "rows_read": rep.read,
            "rows_written": rep.written,
            "rows_left_out": rep.skipped,
            "rows_rejected": rep.rejected,
            "seconds": rep.elapsed.as_secs_f64(),
            "inputs": ends(&r.inputs),
            "outputs": ends(&r.outputs),
            "steps": steps,
            "rejects": rejects,
            "references": r.references,
            "checkpoints": r.checkpoints.iter().map(|(step, m)| {
                let mut j = m.to_json();
                j["step"] = serde_json::json!(step);
                j
            }).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).expect("JSON"));
        return Ok(if rep.rejected > 0 { 2 } else { 0 });
    }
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
    for (step, m) in &r.checkpoints {
        println!("  checkpoint {step}: {m}");
    }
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
            for r in &s.reasons {
                let column = r
                    .column
                    .as_ref()
                    .map_or(String::new(), |c| format!("{c}: "));
                println!("    rejected {}: {column}{}", n(r.rows), r.reason);
            }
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

/// The parameter given by the argument after `--param`.
pub(crate) fn param_arg(value: Option<&String>) -> Result<(String, String), String> {
    split_param(value.ok_or("--param needs NAME=VALUE, for example --param YM=202611")?)
}

/// The values in the file named by the argument after `--env-file`.
pub(crate) fn env_file_arg(value: Option<&String>) -> Result<Vec<(String, String)>, String> {
    let f = value.ok_or("--env-file needs a file of NAME=VALUE lines")?;
    runner::read_env_file(std::path::Path::new(f))
}

pub(crate) fn split_param(s: &str) -> Result<(String, String), String> {
    let (k, v) = s
        .split_once('=')
        .ok_or_else(|| format!("--param {s}: write NAME=VALUE, for example --param YM=202611"))?;
    let k = k.trim();
    if k.is_empty() {
        return Err(format!("--param {s}: the name is empty"));
    }
    Ok((k.to_string(), v.to_string()))
}

/// 3 when `--strict` is given and a finding of that level or worse is left.
fn strict_status(found: &[design::Finding], strict: Option<design::Level>) -> u8 {
    match strict {
        Some(least) if found.iter().any(|f| !f.accepted && f.level <= least) => 3,
        _ => 0,
    }
}

/// What `--check` was asked to do besides checking.
struct Checking {
    strict: Option<design::Level>,
    update_approvals: bool,
    /// Problems of definitions converted by an older Hoppin.
    old: Vec<String>,
}

impl Checking {
    /// 3 when `--strict` is given and something is left to look at.
    fn status(&self, found: &[design::Finding]) -> u8 {
        match self.strict {
            Some(_) if !self.old.is_empty() => 3,
            strict => strict_status(found, strict),
        }
    }

    /// With `--update-approvals`, gives the entries of `file` that have no
    /// mark the one of the content as it is now.
    fn update(&self, file: &std::path::Path, found: &mut [design::Finding]) -> Result<(), String> {
        if !self.update_approvals {
            return Ok(());
        }
        let n = approvals::update(file, found)?;
        eprintln!("{n} accept-findings entries updated in {}", file.display());
        Ok(())
    }
}

/// `--strict` without `--check`: the exit status when the definition must
/// not run.
fn refused(
    found: Vec<design::Finding>,
    old: &[String],
    level: design::Level,
    json: bool,
) -> Option<u8> {
    if old.is_empty() && strict_status(&found, Some(level)) == 0 {
        return None;
    }
    let left: Vec<_> = found.into_iter().filter(|f| !f.accepted).collect();
    if json {
        let answer = serde_json::json!({
            "ok": false, "strict_failed": true, "findings": left, "old_conversions": old,
        });
        println!("{}", serde_json::to_string_pretty(&answer).expect("JSON"));
    } else {
        for f in &left {
            println!("{}: `{}`: {} [{}]", f.level.name(), f.at, f.message, f.code);
        }
        eprintln!("--strict: nothing was run. See `--check` for how to accept a finding.");
    }
    Some(3)
}

/// The result of `--check --json`; returns the exit status.
fn print_check(
    mut answer: serde_json::Value,
    found: Vec<design::Finding>,
    checking: &Checking,
) -> u8 {
    let status = checking.status(&found);
    let (accepted, left): (Vec<_>, Vec<_>) = found.into_iter().partition(|f| f.accepted);
    answer["findings"] = serde_json::json!(left);
    if !accepted.is_empty() {
        answer["accepted"] = serde_json::json!(accepted);
    }
    if !checking.old.is_empty() {
        answer["old_conversions"] = serde_json::json!(checking.old);
    }
    if checking.strict.is_some() {
        answer["strict_failed"] = serde_json::json!(status != 0);
    }
    println!("{}", serde_json::to_string_pretty(&answer).expect("JSON"));
    status
}

/// The design check's findings, after the result of `--check`; returns the
/// exit status.
fn print_findings(found: &[design::Finding], checking: &Checking) -> u8 {
    for f in found.iter().filter(|f| !f.accepted) {
        println!("{}: `{}`: {} [{}]", f.level.name(), f.at, f.message, f.code);
        if f.changed {
            println!("  accepted before, but what it does has changed since: check it again");
        }
        println!("  to accept: accept-findings = [{:?}]", f.entry);
    }
    let accepted = found.iter().filter(|f| f.accepted).count();
    if accepted > 0 {
        println!("{accepted} findings accepted by `accept-findings` are not shown");
    }
    let unmarked: std::collections::BTreeMap<String, &str> = found
        .iter()
        .filter(|f| f.unmarked)
        .map(|f| (f.key(), f.entry.as_str()))
        .collect();
    if !unmarked.is_empty() {
        println!(
            "accepted without a content mark, so they stay accepted when the table or the \
             processing changes. Check them, then replace each one (or run again with \
             --update-approvals):"
        );
        for (key, entry) in unmarked {
            println!("  {key:?} -> {entry:?}");
        }
    }
    let status = checking.status(found);
    if status != 0 {
        eprintln!("--strict: the check has findings");
    }
    status
}

fn ends(list: &[(String, runner::Endpoint)]) -> String {
    if list.is_empty() {
        return "(no output)".into();
    }
    list.iter()
        .map(|(_, e)| e.display())
        .collect::<Vec<_>>()
        .join(" + ")
}

fn run_workflow(
    file: &std::path::Path,
    def: &workflow::WorkflowDef,
    opts: &RunOptions,
    checking: Option<Checking>,
    json: bool,
) -> Result<u8, String> {
    let label = if def.name.is_empty() {
        file.display().to_string()
    } else {
        def.name.clone()
    };
    if let Some(checking) = checking {
        // Every pipeline and workflow the actions name must read and plan.
        for a in &def.actions {
            let f = match &a.kind {
                workflow::ActionKind::Pipeline { file: f, .. }
                | workflow::ActionKind::PipelineEachRow { file: f, .. }
                | workflow::ActionKind::Workflow { file: f, .. } => Some(f),
                workflow::ActionKind::Repeat(r) => Some(&r.file),
                _ => None,
            };
            if let Some(f) = f
                && !f.contains("${")
            {
                let path = definition::resolve_path(f, &opts.base_dir);
                let is_pipeline = match &a.kind {
                    workflow::ActionKind::Pipeline { .. }
                    | workflow::ActionKind::PipelineEachRow { .. } => true,
                    workflow::ActionKind::Repeat(_) => {
                        std::fs::read_to_string(&path).is_ok_and(|src| !workflow::is_workflow(&src))
                    }
                    _ => false,
                };
                if is_pipeline {
                    definition::read(&path).map_err(|e| format!("action `{}`: {e}", a.name))?;
                } else {
                    workflow::read(&path).map_err(|e| format!("action `{}`: {e}", a.name))?;
                }
            }
        }
        let mut found = design::check_workflow(def, opts);
        checking.update(file, &mut found)?;
        if json {
            return Ok(print_check(
                serde_json::json!({
                    "ok": true, "kind": "workflow", "name": label, "actions": def.actions.len(),
                    "hops": def.hops.len(),
                }),
                found,
                &checking,
            ));
        }
        println!(
            "{label}: {} actions, {} hops; ok: the files they run read correctly; nothing was run",
            def.actions.len(),
            def.hops.len()
        );
        return Ok(print_findings(&found, &checking));
    }
    let r = workflow::run(def, opts)?;
    if json {
        let actions: Vec<serde_json::Value> = r
            .actions
            .iter()
            .map(|a| {
                serde_json::json!({
                    "name": a.name,
                    "type": a.kind,
                    "ok": a.ok,
                    "message": a.message,
                    "seconds": a.elapsed.as_secs_f64(),
                    "depth": a.depth,
                    "missing": a.missing,
                    "data_failure": a.data_failure,
                    "counts": a.counts,
                })
            })
            .collect();
        let out = serde_json::json!({
            "ok": r.ok,
            "kind": "workflow",
            "name": label,
            "status": if r.ok { "success" } else { "failed" },
            "seconds": r.elapsed.as_secs_f64(),
            "actions": actions,
            "run_id": r.run_id,
            "references": r.references,
            "failed_actions": r.actions.iter().filter(|a| !a.ok)
                .map(|a| serde_json::json!({"name": a.name, "depth": a.depth, "message": a.message}))
                .collect::<Vec<_>>(),
            "resume_candidates": r.actions.iter().filter(|a| !a.ok && a.depth == 0)
                .map(|a| &a.name).collect::<std::collections::BTreeSet<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out).expect("JSON"));
        return Ok(if r.ok { 0 } else { 1 });
    }
    for a in &r.actions {
        let indent = "  ".repeat(a.depth + 1);
        let mark = if a.ok { "ok" } else { "FAILED" };
        let msg = if a.message.is_empty() {
            String::new()
        } else {
            format!(": {}", a.message)
        };
        let line = format!(
            "{indent}{} ({}) {mark} ({:.2} s){msg}",
            a.name,
            a.kind,
            a.elapsed.as_secs_f64()
        );
        if a.ok {
            println!("{line}");
        } else {
            eprintln!("{line}");
        }
    }
    println!(
        "{label}: {} ({} actions, {:.2} s)",
        if r.ok { "success" } else { "failed" },
        r.actions.len(),
        r.elapsed.as_secs_f64()
    );
    Ok(if r.ok { 0 } else { 1 })
}
