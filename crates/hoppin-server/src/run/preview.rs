//! Cutting a pipeline down to one step and running only that.

use super::*;

/// Rows returned for each way out of the previewed step.
pub const PREVIEW_ROWS: usize = 100;

/// Body of `POST /api/pipeline/preview`.
#[derive(Debug, Deserialize)]
pub struct PreviewRequest {
    pub pipeline: Pipeline,
    pub step: String,
    /// Values typed in the editor and never saved (passwords), given like
    /// `--param`.
    #[serde(default)]
    pub secrets: Vec<(String, String)>,
}

/// Answer of `POST /api/pipeline/preview`.
#[derive(Debug, Default, Serialize)]
pub struct PreviewAnswer {
    pub step: String,
    /// What stopped the preview.
    pub problem: Option<Problem>,
    /// `writes`: this step or one before it changes data outside the
    /// pipeline as it runs (a database, a topic, a web service, child runs;
    /// see `StepKind::writes`), so it is not run; `problem` names the step.
    pub blocked: Option<String>,
    /// One entry for each way out of the step (an output step: the rows it
    /// would write).
    pub routes: Vec<RouteRows>,
    /// Counts for the steps that ran.
    pub counts: Vec<Count>,
    /// Folder that relative paths are read from.
    pub base_dir: String,
    pub millis: u64,
}

#[derive(Debug, Serialize)]
pub struct RouteRows {
    /// The next step, or `None` where the step has no next step.
    pub to: Option<String>,
    /// `rows`, `true`, `false` or `error`.
    pub when: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<String>>,
    /// Rows sent on this way out in all.
    pub total: u64,
}

#[derive(Debug, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
}

/// The links of the model: every hop, or the steps in order when it has
/// none.
pub(super) fn links(p: &Pipeline) -> Vec<Hop> {
    if !p.hops.is_empty() || p.steps.len() < 2 {
        return p.hops.clone();
    }
    p.steps
        .windows(2)
        .map(|w| Hop {
            from: w[0].name.clone(),
            to: w[1].name.clone(),
            when: "rows".into(),
        })
        .collect()
}

/// A step that writes as it runs, which a preview must not run.
pub(super) fn writes_while_running(ty: &str) -> bool {
    ty == "dimension"
}

/// The pipeline cut down to `target` and the steps before it.
pub(super) struct Cut {
    pub(super) pipeline: Pipeline,
    /// For each way out of `target`: the sink's name, the next step in the
    /// full pipeline and the route.
    pub(super) taps: Vec<(String, Option<String>, String)>,
    /// Position of each hop of the cut in the full pipeline.
    pub(super) hop_index: Vec<Option<usize>>,
    /// The steps of the full pipeline that run.
    pub(super) keep: BTreeSet<String>,
}

pub(super) fn cut(p: &Pipeline, target: &str, dir: &Path) -> Result<Cut, String> {
    let hops = links(p);
    let by_name = |n: &str| p.steps.iter().find(|s| s.name == n);
    let Some(target_step) = by_name(target) else {
        return Err(format!("there is no step `{target}`"));
    };
    // The steps before `target` (the second input of a join, lookup, …
    // comes over a hop too).
    let mut keep: BTreeSet<String> = BTreeSet::new();
    let mut todo = vec![target.to_string()];
    while let Some(n) = todo.pop() {
        if keep.insert(n.clone()) {
            todo.extend(hops.iter().filter(|h| h.to == n).map(|h| h.from.clone()));
        }
    }
    let mut out = Pipeline {
        name: p.name.clone(),
        description: None,
        parameters: p.parameters.clone(),
        functions: p.functions.clone(),
        function_files: p.function_files.clone(),
        ..Pipeline::default()
    };
    let mut sinks = 0usize;
    let mut sink = |name: String, out: &mut Pipeline| {
        sinks += 1;
        let file = dir.join(format!("{sinks}.csv"));
        out.steps.push(Step {
            name,
            ty: "csv-output".into(),
            fields: vec![Field {
                key: "file".into(),
                value: toml::Value::String(file.display().to_string()).to_string(),
            }],
        });
        file
    };
    let mut taps = Vec::new();
    let mut hop_index = Vec::new();
    for s in &p.steps {
        if !keep.contains(&s.name) {
            continue;
        }
        if s.ty.ends_with("-output") && s.name == target {
            // The rows it would write.
            sink(s.name.clone(), &mut out);
            taps.push((s.name.clone(), None, "rows".to_string()));
        } else {
            out.steps.push(s.clone());
        }
    }
    // Steps after the kept ones become CSV outputs; one for each hop when
    // several kept steps send to the same step (their columns can differ).
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (i, h) in hops.iter().enumerate() {
        if !keep.contains(&h.from) {
            continue;
        }
        if keep.contains(&h.to) {
            out.hops.push(h.clone());
            hop_index.push(Some(i));
            continue;
        }
        let shared = hops
            .iter()
            .filter(|o| o.to == h.to && keep.contains(&o.from))
            .count()
            > 1;
        let name = if shared {
            format!("{} \u{2192} {}", h.from, h.to)
        } else {
            h.to.clone()
        };
        if seen.insert(name.clone()) {
            sink(name.clone(), &mut out);
        }
        if h.from == target {
            taps.push((name.clone(), Some(h.to.clone()), h.when.clone()));
        }
        out.hops.push(Hop {
            from: h.from.clone(),
            to: name,
            when: h.when.clone(),
        });
        hop_index.push(Some(i));
    }
    // A step with no next step for its rows: show them anyway (a switch
    // sends only where its cases say).
    let has_rows = taps.iter().any(|(_, _, w)| w == "rows" || w == "true");
    if !has_rows && !target_step.ty.ends_with("-output") && target_step.ty != "switch" {
        let name = format!("{target} \u{2192}");
        sink(name.clone(), &mut out);
        taps.insert(0, (name.clone(), None, "rows".to_string()));
        out.hops.push(Hop {
            from: target.to_string(),
            to: name,
            when: "rows".into(),
        });
        hop_index.push(None);
    }
    Ok(Cut {
        pipeline: out,
        taps,
        hop_index,
        keep,
    })
}

/// Runs the steps `step` needs and returns what it sends on.
pub fn preview(
    p: &Pipeline,
    step: &str,
    secrets: &[(String, String)],
    base_dir: &Path,
) -> PreviewAnswer {
    preview_with(p, step, secrets, base_dir, None)
}

/// Preview a definition from an AI client using local inputs and temporary
/// output sinks. Only explicit parameters and definition defaults are used.
pub fn preview_local(
    p: &Pipeline,
    step: &str,
    params: &[(String, String)],
    base_dir: &Path,
    roots: &[PathBuf],
) -> PreviewAnswer {
    preview_with(p, step, params, base_dir, Some(roots))
}

pub(super) fn preview_with(
    p: &Pipeline,
    step: &str,
    secrets: &[(String, String)],
    base_dir: &Path,
    roots: Option<&[PathBuf]>,
) -> PreviewAnswer {
    let p = &declared(p, secrets);
    let started = Instant::now();
    let mut answer = PreviewAnswer {
        step: step.to_string(),
        base_dir: base_dir.display().to_string(),
        ..PreviewAnswer::default()
    };
    let fail = |message: String| Problem {
        message,
        step: None,
        key: None,
        hop: None,
    };
    if p.is_workflow() {
        answer.blocked = Some("workflow".into());
        return answer;
    }
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            answer.problem = Some(fail(e.to_string()));
            return answer;
        }
    };
    let cut = match cut(p, step, dir.path()) {
        Ok(c) => c,
        Err(e) => {
            answer.problem = Some(fail(e));
            return answer;
        }
    };
    if cut
        .pipeline
        .steps
        .iter()
        .any(|s| writes_while_running(&s.ty))
    {
        answer.blocked = Some("writes".into());
        return answer;
    }
    // Messages name the steps as in the full pipeline; hops by their
    // position there.
    let fix = |mut problem: Problem| {
        if let Some(h) = problem.hop {
            problem.hop = cut.hop_index.get(h).copied().flatten();
        }
        if problem.step.is_none() {
            problem.step = Some(step.to_string());
        }
        problem
    };
    let def = match definition_of(&cut.pipeline) {
        Ok(d) => d,
        Err(problem) => {
            answer.problem = Some(fix(problem));
            return answer;
        }
    };
    // Nothing the preview runs may change a database, a topic or a web
    // service: such steps are only checked, not run.
    if let Some(s) = def.steps.iter().find(|s| s.kind.writes()) {
        answer.blocked = Some("writes".into());
        answer.problem = Some(Problem {
            message: format!(
                "`{}` ({}) changes data outside the pipeline when it runs, so the preview does not run it; preview a step before it, or run the pipeline",
                s.name,
                s.kind.type_name()
            ),
            step: Some(s.name.clone()),
            key: None,
            hop: None,
        });
        return answer;
    }
    let mut opts = options(base_dir, secrets);
    opts.use_env = roots.is_none();
    let local = roots.map(|roots| runner::LocalPreview {
        roots,
        scratch: dir.path(),
    });
    let plan = match &local {
        Some(local) => local.plan(&def, &opts),
        None => runner::plan(&def, &opts),
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(e) => {
            answer.problem = Some(fix(Problem::from_engine(e, Some(&cut.pipeline))));
            return answer;
        }
    };
    let result = match &local {
        Some(local) => local.run(&def, &opts),
        None => runner::run(&def, &opts),
    };
    let result = match result {
        Ok(r) => r,
        Err(e) => {
            answer.problem = Some(fix(Problem::from_engine(e, Some(&cut.pipeline))));
            return answer;
        }
    };
    answer.counts = result
        .steps
        .iter()
        .filter(|r| cut.keep.contains(&r.name))
        .map(Count::from)
        .collect();
    answer.routes = route_rows(&cut.taps, &plan, &result, &cut.pipeline);
    answer.millis = started.elapsed().as_millis() as u64;
    answer
}

/// The first rows that went out on each tapped way, read back from the files
/// that `sinks` wrote them to.
pub(super) fn route_rows(
    taps: &[(String, Option<String>, String)],
    plan: &runner::Plan,
    result: &runner::RunResult,
    sinks: &Pipeline,
) -> Vec<RouteRows> {
    let mut routes = Vec::new();
    for (name, to, when) in taps {
        let columns = plan
            .steps
            .iter()
            .position(|s| &s.name == name)
            .map(|i| {
                plan.schemas[i]
                    .fields
                    .iter()
                    .map(|f| Column {
                        name: f.name.clone(),
                        ty: f.ty.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total = result
            .steps
            .iter()
            .find(|r| &r.name == name)
            .map_or(0, |r| r.rows_in);
        let rows = sink_file(sinks, name)
            .map(|f| first_rows(&f))
            .unwrap_or_default();
        routes.push(RouteRows {
            to: to.clone(),
            when: when.clone(),
            columns,
            rows,
            total,
        });
    }
    routes
}

pub(super) fn sink_file(p: &Pipeline, name: &str) -> Option<PathBuf> {
    let s = p.steps.iter().find(|s| s.name == name)?;
    let f = s.fields.iter().find(|f| f.key == "file")?;
    let t = format!("x = {}", f.value).parse::<toml::Table>().ok()?;
    Some(PathBuf::from(t.get("x")?.as_str()?))
}

pub(super) fn first_rows(path: &Path) -> Vec<Vec<String>> {
    let opts = CsvOptions {
        encoding: Some(TextEncoding::Utf8),
        delimiter: Some(b','),
        header: HeaderMode::Yes,
        ..CsvOptions::default()
    };
    let Ok(reader) = CsvReader::open(path, opts) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for row in reader {
        match row {
            Ok(Row::Good(rec)) => rows.push(rec.fields),
            Ok(_) => {}
            Err(_) => break,
        }
        if rows.len() >= PREVIEW_ROWS {
            break;
        }
    }
    rows
}
