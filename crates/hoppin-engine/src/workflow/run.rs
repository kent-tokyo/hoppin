//! Running a workflow: following hops, parameters and child runs.

use super::parse::*;
use super::*;

/// Build SQL from validated operations, with identifier and literal quoting.
pub(super) fn snowflake_warehouse_sql(
    warehouse: &str,
    operation: &str,
    size: Option<&str>,
) -> Result<(String, bool), String> {
    use hoppin_snowflake::replace::{quote_ident, quote_str};
    if warehouse.is_empty() || warehouse.chars().any(char::is_control) {
        return Err("warehouse name must not be empty or contain control characters".into());
    }
    let name = quote_ident(warehouse);
    match operation {
        "status" if size.is_none() => Ok((
            format!(
                "SHOW WAREHOUSES LIKE {} ->> SELECT COALESCE(\"type\", 'UNKNOWN') || ' / ' || COALESCE(\"state\", 'UNKNOWN') || ' / ' || COALESCE(\"size\", 'not reported') FROM $1 WHERE \"name\" = {}",
                quote_str(warehouse),
                quote_str(warehouse)
            ),
            true,
        )),
        "resume" if size.is_none() => {
            Ok((format!("ALTER WAREHOUSE {name} RESUME IF SUSPENDED"), false))
        }
        "suspend" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} SUSPEND"), false)),
        "enable" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} ENABLE"), false)),
        "disable" if size.is_none() => Ok((format!("ALTER WAREHOUSE {name} DISABLE"), false)),
        "resize" => {
            let size = size
                .ok_or("resize requires size")?
                .to_ascii_uppercase()
                .replace('-', "");
            if !matches!(
                size.as_str(),
                "XSMALL"
                    | "SMALL"
                    | "MEDIUM"
                    | "LARGE"
                    | "XLARGE"
                    | "XXLARGE"
                    | "XXXLARGE"
                    | "X4LARGE"
                    | "X5LARGE"
                    | "X6LARGE"
            ) {
                return Err("invalid Snowflake warehouse size".into());
            }
            Ok((
                format!("ALTER WAREHOUSE {name} SET WAREHOUSE_SIZE = {size}"),
                false,
            ))
        }
        _ => Err("invalid Snowflake warehouse operation or size".into()),
    }
}

/// Runs a workflow. Parameters: `opts.params`, then the environment (with
/// `use_env`), then the defaults under `[parameters]`.
pub fn run(def: &WorkflowDef, opts: &RunOptions) -> Result<WorkflowResult, String> {
    let opts = RunOptions {
        reference_trace: Some(std::sync::Arc::new(
            opts.reference_trace.clone().unwrap_or_default().fork(),
        )),
        ..opts.clone()
    };
    let run_id = crate::db_step::load_id();
    run_at(def, &opts, 0, &run_id)
}

pub(super) fn run_at(
    def: &WorkflowDef,
    opts: &RunOptions,
    depth: usize,
    run_id: &str,
) -> Result<WorkflowResult, String> {
    let started = Instant::now();
    for (k, _) in &opts.params {
        if !def.parameters.iter().any(|(p, _)| p == k) {
            let hint = closest(k, def.parameters.iter().map(|(p, _)| p.as_str()))
                .map(|c| format!(" (did you mean {c}?)"))
                .unwrap_or_default();
            return Err(format!(
                "unknown parameter {k}{hint}; the workflow's parameters: {}",
                if def.parameters.is_empty() {
                    "none".to_string()
                } else {
                    def.parameters
                        .iter()
                        .map(|(p, _)| p.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ));
        }
    }
    let values = resolve(def, opts, run_id)?;
    let mut ctx = Ctx {
        def,
        base: &opts.base_dir,
        opts,
        values,
        reports: Vec::new(),
        runs: 0,
        depth,
        run_id,
        stop: None,
        rows: opts.result_rows.clone(),
        arrivals: Default::default(),
        in_branch: false,
        resolving: None,
        end_repeat: false,
        child: None,
        counts: None,
        missing: false,
        data_failure: false,
    };
    let entry = match &opts.resume_from {
        None => starts(def),
        Some(name) => match def.actions.iter().position(|a| a.name == *name) {
            Some(i) => vec![i],
            None => {
                let hint = closest(name, def.actions.iter().map(|a| a.name.as_str()))
                    .map(|c| format!(" (did you mean {c}?)"))
                    .unwrap_or_default();
                return Err(format!("no action `{name}` to resume from{hint}"));
            }
        },
    };
    let mut last = true;
    for i in entry {
        last = ctx.visit(i)?;
        if ctx.stop.is_some() {
            break;
        }
    }
    let retained_failure = ctx.reports.iter().any(|report| {
        report.depth == depth
            && !report.ok
            && def.actions.iter().any(|action| {
                action.name == report.name
                    && matches!(
                        action.kind,
                        ActionKind::SnowflakeReplaceStaged {
                            retain_failure: true,
                            ..
                        }
                    )
            })
    });
    let ok = ctx.stop.unwrap_or(last)
        && (!def.keep_failures || ctx.reports.iter().all(|report| report.ok))
        && !retained_failure;
    Ok(WorkflowResult {
        ok,
        run_id: run_id.into(),
        actions: ctx.reports,
        elapsed: started.elapsed(),
        values: ctx.values,
        end_repeat: ctx.end_repeat,
        rows: ctx.rows,
        references: opts
            .reference_trace
            .as_ref()
            .map(|t| t.snapshot())
            .unwrap_or_default(),
    })
}

// Timed children get their own cancellation flag. The parent waits for the
// child to stop before following a failure branch, as Hop does.
pub(super) fn child_task<T: Send + 'static>(
    wait: Option<Option<Duration>>,
    child_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    parent_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let Some(timeout) = wait else {
        return task().map(Some);
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("hoppin-child".into())
        .spawn(move || {
            let _ = sender.send(task());
        })
        .map_err(|e| format!("cannot start child: {e}"))?;
    let Some(timeout) = timeout else {
        return Ok(None);
    };
    let child_cancel = child_cancel.ok_or("timed child has no cancellation flag")?;
    let started = Instant::now();
    loop {
        let parent_stopped = parent_cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
        let remaining = timeout.saturating_sub(started.elapsed());
        if parent_stopped || remaining.is_zero() {
            child_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            // Do not let a timed-out child write after the failure branch starts.
            let _ = receiver.recv();
            return Err(if parent_stopped {
                "parent workflow was cancelled".into()
            } else {
                format!("child did not finish within {} ms", timeout.as_millis())
            });
        }
        match receiver.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(result) => return result.map(Some),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("child execution terminated unexpectedly".into());
            }
        }
    }
}

/// Parameter values, defaults resolved (they may use other values).
pub(super) fn resolve(
    def: &WorkflowDef,
    opts: &RunOptions,
    run_id: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (k, default) in &def.parameters {
        let v = match opts.given(k) {
            Some((v, _)) => v,
            None => default.clone(),
        };
        out.push((k.clone(), v));
    }
    // Defaults may refer to other parameters.
    for _ in 0..8 {
        let snapshot = out.clone();
        let lookup = |n: &str| lookup(&snapshot, opts, run_id, n);
        for (_, v) in &mut out {
            if v.contains("${") {
                *v = substitute(v, &lookup).unwrap_or_else(|_| v.clone());
            }
        }
    }
    Ok(out)
}

pub(super) fn lookup(
    values: &[(String, String)],
    opts: &RunOptions,
    run_id: &str,
    name: &str,
) -> Option<String> {
    if name == "HOPPIN_WORKFLOW_RUN_ID" {
        return Some(run_id.into());
    }
    values
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .or_else(|| opts.given(name).map(|(v, _)| v))
}

pub(super) fn validate_fallback_pipeline(
    def: &definition::PipelineDef,
    role: &str,
) -> Result<(), String> {
    use definition::StepKind;
    match role {
        "candidate" => {
            let outputs: Vec<_> = def
                .steps
                .iter()
                .filter(|step| step.kind.is_output())
                .collect();
            if def.steps.iter().any(|step| {
                matches!(
                    step.kind,
                    StepKind::CsvInput {
                        min_file_rows: 0,
                        ..
                    }
                )
            }) {
                return Err(
                    "fallback candidate requires min-file-rows >= 1 on every CSV input".into(),
                );
            }
            if !def.fail_on_rejected
                || outputs.len() != 1
                || !matches!(&outputs[0].kind, StepKind::CsvOutput { file, min_rows, header, footer, ending_line, line_ending, enclosure, delimiter, hop_compat, validate_csv, .. }
                    if file == "${HOPPIN_FALLBACK_OUTPUT}" && *min_rows >= 1 && *header && !footer && ending_line.is_none() && line_ending.as_deref() != Some("none") && enclosure.as_deref().is_none_or(|value| !value.is_empty() && !value.contains("${")) && delimiter.as_deref().is_none_or(|value| !value.is_empty() && !value.contains("${")) && (!hop_compat || *validate_csv))
                || def.steps.iter().any(|step| {
                    step.kind.writes()
                        || matches!(step.kind, StepKind::Http(_) | StepKind::DbQuery(_))
                })
            {
                return Err("fallback candidate does not have the required staged, nonempty and strict CSV output".into());
            }
        }
        "copy" => {
            let queries: Vec<_> = def
                .steps
                .iter()
                .filter_map(|step| match &step.kind {
                    StepKind::DbQuery(query) => Some(query),
                    _ => None,
                })
                .collect();
            if queries.len() != 1
                || def.steps.iter().any(|step| {
                    step.kind.is_output()
                        || matches!(step.kind, StepKind::Http(_))
                        || (step.kind.writes() && !matches!(step.kind, StepKind::DbQuery(_)))
                })
            {
                return Err(
                    "fallback COPY pipeline has unexpected output or external actions".into(),
                );
            }
            let query = queries[0];
            let placeholder = "${HOPPIN_FALLBACK_URI}";
            let example = "s3://hoppin-fallback-check/run/data.csv";
            let sql = query.query.replace(placeholder, example);
            if !query.execute
                || query.literal_sql
                || query.query_column.is_some()
                || !query.params.is_empty()
                || query.copy_expected_rows.as_deref() != Some("${HOPPIN_FALLBACK_EXPECTED_ROWS}")
                || query.query.matches(placeholder).count() != 1
                || crate::db_query::checked_copy_source(&sql).ok() != Some(example)
            {
                return Err(
                    "fallback COPY pipeline does not have the required URI and row-count checks"
                        .into(),
                );
            }
        }
        _ => return Err("unknown fallback check".into()),
    }
    Ok(())
}

/// Apply strict HTTP failure handling to a single reviewed notification call.
/// Validation is repeated at execution so edits to the child cannot introduce
/// other effects or a second request.
pub fn protect_notification_pipeline(def: &mut definition::PipelineDef) -> Result<(), String> {
    use definition::{Route, StepKind};
    if def.steps.len() != 2 || def.fail_on_rejected {
        return Err("notification must contain one generated row and one HTTP request".into());
    }
    let grid = def
        .steps
        .iter()
        .position(|step| matches!(step.kind, StepKind::DataGrid { .. }))
        .ok_or("notification requires a generated row")?;
    let http = def
        .steps
        .iter()
        .position(|step| matches!(step.kind, StepKind::Http(_)))
        .ok_or("notification requires an HTTP request")?;
    if (def.hops.is_empty() && grid > http)
        || (!def.hops.is_empty()
            && (def.hops.len() != 1
                || def.hops[0].from != def.steps[grid].name
                || def.hops[0].to != def.steps[http].name
                || def.hops[0].when != Route::Rows))
    {
        return Err("notification must have one generated-row-to-HTTP hop".into());
    }
    let (columns, rows, repeat) = match &def.steps[grid].kind {
        StepKind::DataGrid {
            columns,
            rows,
            repeat,
        } => (columns.clone(), rows.clone(), *repeat),
        _ => unreachable!(),
    };
    let StepKind::Http(options) = &mut def.steps[http].kind else {
        unreachable!()
    };
    let body = options.body_column.as_ref().and_then(|name| {
        let mut matches = columns
            .iter()
            .enumerate()
            .filter(|(_, column)| *column == name);
        let first = matches.next()?.0;
        matches.next().is_none().then_some(first)
    });
    if repeat != 1
        || rows.len() != 1
        || rows[0].len() != columns.len()
        || body.is_none_or(|index| rows[0][index].is_empty())
        || options.method.as_deref() != Some("POST")
        || !options.no_retry
        || !options.hide_endpoint
    {
        return Err(
            "notification needs one nonempty body row, a redacted POST and no retries".into(),
        );
    }
    options.fail_on_error = true;
    options.require_body = true;
    Ok(())
}

impl Ctx<'_> {
    pub(super) fn sub(&self, s: &str) -> Result<String, String> {
        substitute(s, &|n| lookup(&self.values, self.opts, self.run_id, n)).map_err(|missing| {
            format!(
                "no value for {}; add it under [parameters] or set the environment variable",
                missing.join(", ")
            )
        })
    }

    pub(super) fn path(&self, s: &str) -> Result<PathBuf, String> {
        Ok(definition::resolve_path(&self.sub(s)?, self.base))
    }

    /// Runs action `i`, then follows its hops; returns the result of the
    /// last action run.
    pub(super) fn visit(&mut self, i: usize) -> Result<bool, String> {
        if self
            .opts
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(format!(
                "the run was cancelled before action `{}`",
                self.def.actions[i].name
            ));
        }
        self.runs += 1;
        if self.runs > MAX_RUNS {
            return Err(format!(
                "more than {MAX_RUNS} actions ran; the hops make a loop (last: `{}`)",
                self.def.actions[i].name
            ));
        }
        let def = self.def;
        let a = &def.actions[i];
        let join = matches!(a.kind, ActionKind::Join);
        let incoming = def.hops.iter().filter(|h| h.to == a.name).count();
        if join && self.resolving != Some(i) {
            *self.arrivals.entry(i).or_default() += 1;
            // Later: when the branches are done, or the last hop arrives.
            if self.in_branch || self.arrivals[&i] < incoming {
                self.runs -= 1;
                return Ok(true);
            }
        }
        if join {
            self.resolving = None;
        }
        let started = Instant::now();
        let at = self.reports.len();
        self.counts = None;
        self.missing = false;
        self.data_failure = false;
        let mut tries = 0;
        let arrived = self.arrivals.get(&i).copied().unwrap_or(0);
        let (ok, mut message) = if join {
            if arrived >= incoming {
                (true, String::new())
            } else {
                (
                    false,
                    format!(
                        "only {arrived} of the {incoming} actions before it went on to it (the others failed or did not run)"
                    ),
                )
            }
        } else {
            loop {
                self.counts = None;
                self.missing = false;
                self.data_failure = false;
                tries += 1;
                match self.act(&a.kind) {
                    Ok(m) => break (true, m),
                    Err(e) if tries > a.retries => break (false, e),
                    Err(_) => std::thread::sleep(Duration::from_secs(a.retry_wait)),
                }
            }
        };
        if tries > 1 {
            let note = if ok {
                format!("succeeded on try {tries}")
            } else {
                format!("failed {tries} times")
            };
            message = if message.is_empty() {
                note
            } else {
                format!("{message} ({note})")
            };
        }
        let missing = self.missing;
        self.reports.insert(
            at,
            ActionReport {
                name: a.name.clone(),
                kind: a.kind.type_name(),
                ok,
                message,
                elapsed: started.elapsed(),
                depth: self.depth,
                missing,
                data_failure: self.data_failure,
                counts: self.counts.take(),
            },
        );
        match a.kind {
            ActionKind::Success => {
                self.stop = Some(true);
                return Ok(true);
            }
            ActionKind::Fail { .. } => {
                self.stop = Some(false);
                return Ok(false);
            }
            _ => {}
        }
        let mut last = ok;
        let next: Vec<usize> = def
            .hops
            .iter()
            .filter(|h| h.from == a.name)
            .filter(|h| match h.when {
                When::Always => true,
                When::Success => ok && !missing,
                When::Failure => !ok,
                When::Missing => missing,
                When::DataFailure => !ok && self.data_failure,
            })
            .filter_map(|h| def.actions.iter().position(|x| x.name == h.to))
            .collect();
        if a.parallel && next.len() > 1 {
            return self.branches(&next);
        }
        for j in next {
            last = self.visit(j)?;
            if self.stop.is_some() {
                break;
            }
        }
        Ok(last)
    }

    /// Follows several hops at the same time and waits for all of them:
    /// succeeds when every branch does. The branches' actions are reported
    /// branch by branch.
    pub(super) fn branches(&mut self, next: &[usize]) -> Result<bool, String> {
        let results: Vec<Result<(bool, Ctx), String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = next
                .iter()
                .map(|&j| {
                    let mut c = Ctx {
                        def: self.def,
                        base: self.base,
                        opts: self.opts,
                        values: self.values.clone(),
                        reports: Vec::new(),
                        runs: self.runs,
                        depth: self.depth,
                        run_id: self.run_id,
                        stop: None,
                        rows: self.rows.clone(),
                        arrivals: Default::default(),
                        in_branch: true,
                        resolving: None,
                        end_repeat: false,
                        child: None,
                        counts: None,
                        missing: false,
                        data_failure: false,
                    };
                    scope.spawn(move || c.visit(j).map(|ok| (ok, c)))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("a parallel branch crashed".to_string()))
                })
                .collect()
        });
        let mut all = true;
        let mut joins: Vec<usize> = Vec::new();
        for r in results {
            let (ok, c) = r?;
            self.runs = self.runs.max(c.runs);
            self.reports.extend(c.reports);
            self.end_repeat |= c.end_repeat;
            all &= ok;
            for (j, n) in c.arrivals {
                *self.arrivals.entry(j).or_default() += n;
                if !joins.contains(&j) {
                    joins.push(j);
                }
            }
            match (self.stop, c.stop) {
                (_, Some(false)) => self.stop = Some(false),
                (None, Some(true)) => self.stop = Some(true),
                _ => {}
            }
        }
        if self.stop == Some(true) && !all {
            self.stop = Some(false);
        }
        // Each join the branches reached goes on once, now that they are
        // all done.
        joins.sort_unstable();
        for j in joins {
            if self.stop.is_some() {
                break;
            }
            self.resolving = Some(j);
            all = self.visit(j)?;
        }
        Ok(all)
    }

    pub(super) fn child_wait(&self, wait: &ChildWait) -> Result<Option<Option<Duration>>, String> {
        match wait {
            ChildWait::UntilFinished => Ok(None),
            ChildWait::Detached => Ok(Some(None)),
            ChildWait::Timeout(raw) => {
                let value = self.sub(raw)?;
                let millis = value
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("invalid child timeout `{value}`"))?;
                if millis == 0 {
                    Ok(None)
                } else {
                    Ok(Some(Some(Duration::from_millis(millis))))
                }
            }
        }
    }

    /// Options for a child: `params` (values may use this workflow's
    /// parameters), then this workflow's values the child declares.
    pub(super) fn child_opts(
        &self,
        path: &Path,
        params: &[(String, String)],
        declared: &[(String, String)],
    ) -> Result<RunOptions, String> {
        let mut out = Vec::new();
        for (k, v) in &self.values {
            if declared.iter().any(|(d, _)| d == k) {
                out.push((k.clone(), v.clone()));
            }
        }
        for (k, v) in params {
            out.push((k.clone(), self.sub(v)?));
        }
        Ok(RunOptions {
            quality_review: None,
            reference_trace: self
                .opts
                .reference_trace
                .as_ref()
                .map(|t| std::sync::Arc::new(t.child(&path.display().to_string()))),
            base_dir: path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
            params: out,
            use_env: true,
            env_file: self.opts.env_file.clone(),
            state_file: Some(crate::checkpoint::state_file(path)),
            full: self.opts.full,
            progress: None,
            cancel: self.opts.cancel.clone(),
            reject_file: None,
            resume_from: None,
            result_rows: self.rows.clone(),
            capture: None,
            fail_on_rejected: self.opts.fail_on_rejected,
        })
    }
}
