//! Opening inputs and working out every step's columns.

use super::*;

/// An input step's thread: opened (to learn its columns), waiting for the
/// rest of its segment.
pub(super) struct InputThread {
    pub(super) go: SyncSender<Segment>,
    pub(super) handle: JoinHandle<Done>,
}

/// A checked graph, inputs open.
pub(crate) struct Built {
    pub(super) plan: Plan,
    /// Columns each step receives (for an input: the columns it reads).
    pub(super) inputs: Vec<Schema>,
    pub(super) transforms: Vec<Option<Box<dyn Transform + Send>>>,
    pub(super) threads: Vec<Option<InputThread>>,
    pub(super) shared: Shared,
}

impl Built {
    pub(crate) fn input_schema(&self, name: &str) -> Option<&Schema> {
        self.plan
            .steps
            .iter()
            .position(|s| s.name == name)
            .map(|i| &self.inputs[i])
    }
    pub(crate) fn into_plan(mut self) -> Plan {
        self.stop_inputs();
        self.plan.clone()
    }

    pub(super) fn stop_inputs(&mut self) {
        for t in self.threads.iter_mut().filter_map(Option::take) {
            drop(t.go);
            let _ = t.handle.join();
        }
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        self.stop_inputs();
    }
}

fn holds_rows(kind: &StepKind) -> bool {
    matches!(
        kind,
        StepKind::Sort { memory: None, .. }
            | StepKind::GroupBy { memory: None, .. }
            | StepKind::GroupByAll { memory: None, .. }
            | StepKind::Join { memory: None, .. }
            | StepKind::Lookup { memory: None, .. }
            | StepKind::Append { memory: None, .. }
            | StepKind::Diff { memory: None, .. }
    )
}

pub(super) fn step_report(s: &StepDef) -> StepReport {
    StepReport {
        name: s.name.clone(),
        kind: s.kind.type_name(),
        ..StepReport::default()
    }
}

/// Opens the inputs and works out the columns of every step and route.
pub(crate) fn build_cached(
    mut plan: Plan,
    cached: &[(String, Arc<crate::runner::CachedRows>)],
) -> Result<Built, String> {
    let shared = Shared {
        profile_steps: false,
        stop: Arc::new(AtomicBool::new(false)),
        rejects: Arc::new(Mutex::new(Vec::new())),
        progress: None,
        cancel: None,
        reject_log: None,
        variables: Arc::new(Mutex::new(Vec::new())),
        result: Arc::new(Mutex::new(None)),
        capture: None,
        bounded_capture: None,
        breakpoint: None,
        quality_review: None,
        reference_trace: Arc::default(),
        pipeline: String::new(),
    };
    let n = plan.steps.len();
    let mut built = Built {
        plan: Plan {
            schemas: Vec::new(),
            how: Vec::new(),
            ..plan.clone()
        },
        inputs: vec![Schema::new(Vec::new()); n],
        transforms: (0..n).map(|_| None).collect(),
        threads: (0..n).map(|_| None).collect(),
        shared: shared.clone(),
    };
    // Open every input first (each on its own thread).
    for i in 0..n {
        let step = &plan.steps[i];
        if !step.kind.is_input() {
            continue;
        }
        let endpoint = plan
            .inputs
            .iter()
            .find(|(s, _)| *s == step.name)
            .map(|(_, e)| e.clone())
            .expect("listed");
        let point = plan
            .checkpoints
            .iter()
            .find(|p| p.step == step.name)
            .cloned();
        let data = cached
            .iter()
            .find(|(name, _)| *name == step.name)
            .map(|(_, data)| data.clone());
        let (t, schema) = spawn_input(step.clone(), endpoint, point, data);
        built.threads[i] = Some(t);
        built.inputs[i] = schema?;
    }
    plan.schemas = vec![Schema::new(Vec::new()); n];
    plan.how = vec![None; n];
    // The steps that hold rows share the memory asked for.
    let holders = plan.steps.iter().filter(|s| holds_rows(&s.kind)).count();
    for i in 0..n {
        let step = plan.steps[i].clone();
        if step.kind.is_input() {
            plan.schemas[i] = built.inputs[i].clone();
            continue;
        }
        let incoming: Vec<(String, Route)> = plan
            .links
            .iter()
            .filter(|h| h.to == step.name)
            .map(|h| (h.from.clone(), h.when))
            .collect();
        let second_name = step.kind.second_input().map(str::to_string);
        let mut second: Option<Schema> = None;
        let mut input: Option<(String, Schema)> = None;
        for (from, when) in &incoming {
            if Some(from) == second_name.as_ref() {
                let j = plan.index(from);
                second = Some(plan.route_schema(j, *when, &built.inputs));
                continue;
            }
            let j = plan.index(from);
            let s = plan.route_schema(j, *when, &built.inputs);
            match &input {
                None => input = Some((from.clone(), s)),
                Some((first, f)) => {
                    let names = |s: &Schema| -> Vec<String> {
                        s.fields.iter().map(|f| f.name.clone()).collect()
                    };
                    if names(f) != names(&s) {
                        return Err(format!(
                            "step `{}` gets rows from `{first}` and `{from}` with different columns:\n  {first}: {}\n  {from}: {}\nAdd select / rename steps so that both send the same columns in the same order",
                            step.name,
                            names(f).join(", "),
                            names(&s).join(", ")
                        ));
                    }
                }
            }
        }
        let (_, input) = input.expect("checked: every step but the inputs gets rows");
        built.inputs[i] = input.clone();
        let mut t = match &step.kind {
            StepKind::FileExists {
                column,
                result,
                file_type,
            } => Some(Box::new(crate::transform::FileExists::new(
                column.clone(),
                result.clone(),
                file_type.clone(),
                plan.base_dir.clone(),
            ))
                as Box<dyn crate::transform::Transform + Send>),
            StepKind::SetVariables { columns, defaults } => {
                Some(Box::new(crate::flow::SetVariables::new(
                    &step.name,
                    columns.clone(),
                    defaults.clone(),
                    shared.variables.clone(),
                ))
                    as Box<dyn crate::transform::Transform + Send>)
            }
            StepKind::ToResult => Some(Box::new(crate::flow::ToResult::new(
                &step.name,
                shared.result.clone(),
            ))
                as Box<dyn crate::transform::Transform + Send>),
            _ => hoppin_core::limits::with_step_share(holders, || transform(&step))?,
        };
        if let Some(t) = &mut t {
            let main: Vec<&str> = incoming
                .iter()
                .map(|(from, _)| from.as_str())
                .filter(|from| Some(*from) != second_name.as_deref())
                .collect();
            t.input_names(&main, second_name.as_deref());
        }
        if let (Some(t), Some(second)) = (&mut t, &second) {
            t.second_input(second)
                .map_err(|e| format!("step `{}`: {}", step.name, e.message))?;
        }
        plan.schemas[i] = match &mut t {
            Some(t) => t.output_schema(&input).map_err(|e| {
                let at = format!("step `{}` ({}): ", step.name, step.kind.type_name());
                // Steps that connect to a server name themselves already.
                match e.message.strip_prefix(&at) {
                    Some(_) => e.message,
                    None => at + &e.message,
                }
            })?,
            None => input,
        };
        plan.how[i] = t.as_ref().and_then(|t| t.explain());
        built.transforms[i] = t;
    }
    built.plan = plan;
    Ok(built)
}
