//! Running a definition once, in the calling thread.

use super::*;

/// Fills in `state` and `output_states` once the run has ended.
pub(super) fn settle(a: &mut RunAnswer, p: &Pipeline, progress: &Progress) {
    use runner::OutputState;
    let mut outs: Vec<OutputStatus> = progress
        .outputs()
        .into_iter()
        .map(|(name, st)| OutputStatus {
            name,
            state: match st {
                OutputState::Written => "written",
                OutputState::RolledBack => "rolled-back",
                OutputState::NotUploaded => "not-uploaded",
            }
            .into(),
        })
        .collect();
    if !p.is_workflow() {
        // Outputs that never got to write.
        for s in &p.steps {
            let writes = s.ty.ends_with("-output") || s.ty == "db-sync" || s.ty == "dimension";
            let listed = outs
                .iter()
                .any(|o| o.name == s.name || o.name.starts_with(&format!("{} (", s.name)));
            if writes && !listed {
                outs.push(OutputStatus {
                    name: s.name.clone(),
                    state: if a.problem.is_some() {
                        "rolled-back"
                    } else {
                        "written"
                    }
                    .into(),
                });
            }
        }
        // Plan order is not known here: keep the steps' order.
        let pos = |n: &str| {
            p.steps
                .iter()
                .position(|s| n == s.name || n.starts_with(&format!("{} (", s.name)))
                .unwrap_or(usize::MAX)
        };
        outs.sort_by_key(|o| pos(&o.name));
    }
    a.checkpoint_unsaved = progress.checkpoint_unsaved();
    let anything_written = if p.is_workflow() {
        a.actions.iter().any(|x| x.ok && x.depth == 0)
    } else {
        outs.iter().any(|o| o.state != "rolled-back")
    };
    if a.cancelled {
        a.quality_review = None;
    }
    a.state = Some(if a.problem.is_none() {
        RunState::Ok
    } else if a.cancelled {
        RunState::Cancelled
    } else if a.quality_review.is_some() {
        RunState::AwaitingReview
    } else if anything_written {
        RunState::Partial
    } else {
        RunState::RolledBack
    });
    a.output_states = outs;
}

pub(super) fn options(base_dir: &Path, secrets: &[(String, String)]) -> RunOptions {
    RunOptions {
        base_dir: base_dir.to_path_buf(),
        params: secrets.to_vec(),
        use_env: true,
        ..RunOptions::default()
    }
}

/// Composes the model and checks it.
pub(super) fn definition_of(p: &Pipeline) -> Result<PipelineDef, Problem> {
    let a = compose(p);
    if let Some(problem) = a.problem {
        return Err(problem);
    }
    definition::parse(&a.toml).map_err(|e| Problem::from_engine(e, Some(p)))
}

/// Runs the whole pipeline.
pub fn run(p: &Pipeline, secrets: &[(String, String)], base_dir: &Path) -> RunAnswer {
    run_with(p, secrets, base_dir, Watch::default())
}

/// How a run from the editor is watched and steered.
#[derive(Default)]
pub(super) struct Watch {
    pub(super) progress: Option<Arc<Progress>>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) reject_file: Option<PathBuf>,
    /// Workflows: the action to start at.
    pub(super) resume_from: Option<String>,
    pub(super) quality_review: Option<Arc<hoppin_engine::reliability::QualityReview>>,
}

/// `p` with every secret declared as a parameter: passwords such as
/// `SALES_PASSWORD` are only named inside `${...}` in the URL, and the
/// engine refuses values for parameters it does not know.
pub(super) fn declared(p: &Pipeline, secrets: &[(String, String)]) -> Pipeline {
    let mut p = p.clone();
    for (k, _) in secrets {
        if !p.parameters.iter().any(|(n, _)| n == k) {
            p.parameters.push((k.clone(), String::new()));
        }
    }
    p
}

pub(super) fn run_with(
    p: &Pipeline,
    secrets: &[(String, String)],
    base_dir: &Path,
    watch: Watch,
) -> RunAnswer {
    let p = &declared(p, secrets);
    let started = Instant::now();
    let mut answer = RunAnswer {
        base_dir: base_dir.display().to_string(),
        ..RunAnswer::default()
    };
    if p.is_workflow() {
        run_workflow(p, secrets, base_dir, watch, &mut answer);
        answer.millis = started.elapsed().as_millis() as u64;
        return answer;
    }
    let def = match definition_of(p) {
        Ok(d) => d,
        Err(problem) => {
            answer.problem = Some(problem);
            return answer;
        }
    };
    let has_hold=def.steps.iter().any(|s|matches!(&s.kind,definition::StepKind::Reliability(c) if matches!(&**c,hoppin_engine::reliability::Definition::QualityGate(c) if c.rules.iter().any(|r|r.action==hoppin_engine::reliability::Action::Hold))));
    if has_hold && history::without_passwords(p) != *p {
        answer.problem=Some(Problem::from_engine("quality holds require secrets through parameters/environment; literal credentials cannot be persisted for a restart".into(),Some(p)));
        return answer;
    }
    let review = if has_hold {
        Some(
            watch
                .quality_review
                .clone()
                .unwrap_or_else(|| Arc::new(hoppin_engine::reliability::QualityReview::fresh())),
        )
    } else {
        None
    };
    let reject_file = watch.reject_file.clone();
    let progress = watch.progress.clone();
    let trace = Arc::new(hoppin_engine::reference::ReferenceTrace::default());
    let opts = RunOptions {
        reference_trace: Some(trace.clone()),
        quality_review: review.clone(),
        progress: watch.progress,
        cancel: watch.cancel,
        reject_file: watch.reject_file,
        ..options(base_dir, secrets)
    };
    match runner::run(&def, &opts) {
        Ok(r) => {
            answer.counts = r.steps.iter().map(Count::from).collect();
            answer.outputs = r
                .outputs
                .iter()
                .map(|(n, e)| (n.clone(), e.display()))
                .collect();
            answer.read = r.report.read;
            answer.written = r.report.written;
            answer.rejected = r.report.rejected;
            answer.rejected_rows = reject_file.is_some_and(|f| f.exists());
        }
        Err(e) => {
            answer.problem = Some(Problem::from_engine(e, Some(p)));
            if let Some(progress) = progress {
                answer.counts = progress.snapshot().iter().map(Count::from).collect();
            }
        }
    }
    answer.references = trace.snapshot();
    if answer.problem.as_ref().is_some_and(|p| {
        p.message
            .contains("quality-gate: approval required; output withheld")
    }) && let Some(review) = review
    {
        let requests = review.pending();
        if !requests.is_empty() {
            answer.quality_review = Some(crate::quality::Waiting {
                nonce: review.nonce().into(),
                approved: review.approvals(),
                requests,
            });
        }
    }
    answer.millis = started.elapsed().as_millis() as u64;
    answer
}

pub(super) fn run_workflow(
    p: &Pipeline,
    secrets: &[(String, String)],
    base_dir: &Path,
    watch: Watch,
    answer: &mut RunAnswer,
) {
    let a = compose(p);
    if let Some(problem) = a.problem {
        answer.problem = Some(problem);
        return;
    }
    let def = match workflow::parse(&a.toml) {
        Ok(d) => d,
        Err(e) => {
            answer.problem = Some(Problem::from_engine(e, Some(p)));
            return;
        }
    };
    let trace = Arc::new(hoppin_engine::reference::ReferenceTrace::default());
    let opts = RunOptions {
        reference_trace: Some(trace.clone()),
        cancel: watch.cancel,
        resume_from: watch.resume_from,
        result_rows: None,
        ..options(base_dir, secrets)
    };
    match workflow::run(&def, &opts) {
        Ok(r) => {
            answer.actions = r
                .actions
                .iter()
                .map(|a| ActionResult {
                    name: a.name.clone(),
                    ok: a.ok,
                    message: a.message.clone(),
                    millis: a.elapsed.as_millis() as u64,
                    depth: a.depth,
                })
                .collect();
            if !r.ok {
                // The last action that failed at the top level says why.
                let failed = r.actions.iter().rev().find(|a| !a.ok && a.depth == 0);
                answer.problem = Some(Problem {
                    message: failed.map_or_else(
                        || "the workflow failed".to_string(),
                        |a| format!("action `{}`: {}", a.name, a.message),
                    ),
                    step: failed.map(|a| a.name.clone()),
                    key: None,
                    hop: None,
                });
            }
        }
        Err(e) => answer.problem = Some(Problem::from_engine(e, Some(p))),
    }
    answer.references = trace.snapshot();
}
