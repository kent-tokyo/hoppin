//! Follows a workflow's hops for every combination of outcomes, without
//! running anything.
//!
//! [`simulate`] keeps the rules of `workflow/run.rs` (`Ctx::visit` and
//! `Ctx::branches`): change both together. The tests run random workflows
//! through both and compare them.

use std::collections::{BTreeSet, HashMap, VecDeque};

use crate::workflow::{ActionKind, When, WorkflowDef};

/// How one action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Ok,
    Failed,
    /// Ended well, but found no file (`allow-missing`).
    Missing,
    /// Failed because of rejected rows.
    DataFailed,
}

impl Outcome {
    pub(super) fn ok(self) -> bool {
        matches!(self, Outcome::Ok | Outcome::Missing)
    }

    fn follows(self, when: When) -> bool {
        match when {
            When::Always => true,
            When::Success => self == Outcome::Ok,
            When::Failure => !self.ok(),
            When::Missing => self == Outcome::Missing,
            When::DataFailure => self == Outcome::DataFailed,
        }
    }
}

/// The actions and hops by position.
pub(super) struct Graph<'a> {
    pub def: &'a WorkflowDef,
    /// The hops from each action, in file order.
    pub next: Vec<Vec<(usize, When)>>,
    /// How many hops lead to each action.
    pub incoming: Vec<usize>,
    pub starts: Vec<usize>,
}

impl<'a> Graph<'a> {
    pub(super) fn new(def: &'a WorkflowDef) -> Graph<'a> {
        let at: HashMap<&str, usize> = def
            .actions
            .iter()
            .enumerate()
            .map(|(i, a)| (a.name.as_str(), i))
            .collect();
        let mut next = vec![Vec::new(); def.actions.len()];
        let mut incoming = vec![0; def.actions.len()];
        for h in &def.hops {
            if let (Some(&from), Some(&to)) = (at.get(h.from.as_str()), at.get(h.to.as_str())) {
                next[from].push((to, h.when));
                incoming[to] += 1;
            }
        }
        let starts = (0..next.len()).filter(|&i| incoming[i] == 0).collect();
        Graph {
            def,
            next,
            incoming,
            starts,
        }
    }

    pub(super) fn kind(&self, i: usize) -> &'a ActionKind {
        &self.def.actions[i].kind
    }

    /// The outcomes action `i` can have. `faults`: also the failures of
    /// actions that are expected to work.
    pub(super) fn outcomes(&self, i: usize, faults: bool) -> Vec<Outcome> {
        let kind = self.kind(i);
        let mut out = match kind {
            ActionKind::Fail { .. } => return vec![Outcome::Failed],
            _ => vec![Outcome::Ok],
        };
        match class(kind) {
            Class::Condition => out.push(Outcome::Failed),
            Class::Work if faults => {
                out.push(Outcome::Failed);
                if self.next[i].iter().any(|(_, w)| *w == When::DataFailure) {
                    out.push(Outcome::DataFailed);
                }
            }
            Class::Work | Class::Report | Class::Control => {}
        }
        if let ActionKind::FileExists {
            allow_missing: true,
            ..
        }
        | ActionKind::FileFresh {
            allow_missing: true,
            ..
        } = kind
        {
            out.push(Outcome::Missing);
        }
        out
    }

    /// Every action that can run after `from` (without `from` itself,
    /// unless the hops lead back to it).
    pub(super) fn after(&self, from: usize) -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![from];
        while let Some(i) = todo.pop() {
            for &(j, _) in &self.next[i] {
                if seen.insert(j) {
                    todo.push(j);
                }
            }
        }
        seen
    }
}

/// What an action is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    /// Loads, moves or changes something; a failure is a problem.
    Work,
    /// Asks a question; a failure is one of its answers.
    Condition,
    /// Tells someone or prepares something small.
    Report,
    /// Only steers the workflow.
    Control,
}

pub(super) fn class(k: &ActionKind) -> Class {
    match k {
        ActionKind::Pipeline { .. }
        | ActionKind::PipelineEachRow { .. }
        | ActionKind::Workflow { .. }
        | ActionKind::Repeat(_)
        | ActionKind::Sql { .. }
        | ActionKind::PublishS3 { .. }
        | ActionKind::SnowflakeReplaceStaged { .. }
        | ActionKind::SnowflakeWarehouse { .. }
        | ActionKind::SftpGet(_)
        | ActionKind::SftpPut(_)
        | ActionKind::CopyFiles { .. }
        | ActionKind::MoveFiles { .. }
        | ActionKind::DeleteFiles { .. }
        | ActionKind::DeleteFolder { .. }
        | ActionKind::Download(_)
        | ActionKind::Shell { .. } => Class::Work,
        ActionKind::FileExists { .. }
        | ActionKind::FileFresh { .. }
        | ActionKind::FolderEmpty { .. }
        | ActionKind::FileMetrics { .. }
        | ActionKind::CompareFiles { .. }
        | ActionKind::Check { .. }
        | ActionKind::RowCount { .. }
        | ActionKind::CheckDb { .. }
        | ActionKind::CheckSystem(_)
        | ActionKind::CheckTable(_)
        | ActionKind::CheckSite(_)
        | ActionKind::RunTests { .. } => Class::Condition,
        ActionKind::Notify { .. }
        | ActionKind::Mail(_)
        | ActionKind::Log { .. }
        | ActionKind::Wait { .. }
        | ActionKind::WriteFile { .. }
        | ActionKind::CreateFile { .. }
        | ActionKind::CreateFolder { .. }
        | ActionKind::SetVariables { .. } => Class::Report,
        ActionKind::Success
        | ActionKind::Fail { .. }
        | ActionKind::Join
        | ActionKind::EndRepeat => Class::Control,
    }
}

/// One action that ran.
#[derive(Debug, Clone)]
pub(super) struct Ran {
    pub action: usize,
    pub outcome: Outcome,
    /// Position in [`Run::ran`] of the action whose hop led here.
    pub from: Option<usize>,
    /// The parallel branches it is in: which fan-out, which branch of it.
    pub branch: Vec<(usize, usize)>,
}

impl Ran {
    /// Whether the two can be running at the same time.
    pub(super) fn beside(&self, other: &Ran) -> bool {
        self.branch
            .iter()
            .zip(&other.branch)
            .find(|(a, b)| a != b)
            .is_some_and(|(a, b)| a.0 == b.0)
    }
}

/// One way the workflow can go.
#[derive(Debug, Default)]
pub(super) struct Run {
    /// In the order of the report of a real run.
    pub ran: Vec<Ran>,
    /// The workflow's result.
    pub ok: bool,
    /// Joins some hop reached.
    pub arrived: BTreeSet<usize>,
    /// Left unfinished: the hops went round a loop.
    pub cut: bool,
}

impl Run {
    /// The actions reached through the hops of the action at `at`.
    pub(super) fn below(&self, at: usize) -> Vec<&Ran> {
        let mut inside = vec![false; self.ran.len()];
        inside[at] = true;
        // An action is always reported after the one that led to it.
        for i in at + 1..self.ran.len() {
            inside[i] = self.ran[i].from.is_some_and(|f| inside[f]);
        }
        (at + 1..self.ran.len())
            .filter(|&i| inside[i])
            .map(|i| &self.ran[i])
            .collect()
    }
}

/// An action that ran this often in one run is in a loop.
const MAX_VISITS: usize = 3;

struct Sim<'g, 'a> {
    g: &'g Graph<'a>,
    choose: &'g mut dyn FnMut(usize) -> Outcome,
    visits: Vec<usize>,
    fanouts: usize,
    run: Run,
}

/// What `workflow::run::Ctx` keeps for each parallel branch.
#[derive(Default)]
struct Branch {
    stop: Option<bool>,
    arrivals: HashMap<usize, usize>,
    in_branch: bool,
    resolving: Option<usize>,
    path: Vec<(usize, usize)>,
}

/// The loop limit was reached.
struct Cut;

/// Runs the workflow with the outcomes `choose` gives.
pub(super) fn simulate(g: &Graph, choose: &mut dyn FnMut(usize) -> Outcome) -> Run {
    let mut sim = Sim {
        g,
        choose,
        visits: vec![0; g.next.len()],
        fanouts: 0,
        run: Run::default(),
    };
    let mut top = Branch::default();
    let mut last = true;
    for &i in &g.starts {
        match sim.visit(&mut top, i, None) {
            Ok(ok) => last = ok,
            Err(Cut) => {
                sim.run.cut = true;
                return sim.run;
            }
        }
        if top.stop.is_some() {
            break;
        }
    }
    let mut run = sim.run;
    let kept = |r: &Ran| {
        g.def.keep_failures
            || matches!(
                g.kind(r.action),
                ActionKind::SnowflakeReplaceStaged {
                    retain_failure: true,
                    ..
                }
            )
    };
    run.ok = top.stop.unwrap_or(last) && !run.ran.iter().any(|r| !r.outcome.ok() && kept(r));
    run
}

impl Sim<'_, '_> {
    fn visit(&mut self, b: &mut Branch, i: usize, from: Option<usize>) -> Result<bool, Cut> {
        let join = matches!(self.g.kind(i), ActionKind::Join);
        if join && b.resolving != Some(i) {
            self.run.arrived.insert(i);
            let n = b.arrivals.entry(i).or_default();
            *n += 1;
            if b.in_branch || *n < self.g.incoming[i] {
                return Ok(true);
            }
        }
        self.visits[i] += 1;
        if self.visits[i] > MAX_VISITS {
            return Err(Cut);
        }
        let outcome = if join {
            b.resolving = None;
            let all = b.arrivals.get(&i).copied().unwrap_or(0) >= self.g.incoming[i];
            if all { Outcome::Ok } else { Outcome::Failed }
        } else {
            (self.choose)(i)
        };
        let at = self.run.ran.len();
        self.run.ran.push(Ran {
            action: i,
            outcome,
            from,
            branch: b.path.clone(),
        });
        match self.g.kind(i) {
            ActionKind::Success => {
                b.stop = Some(true);
                return Ok(true);
            }
            ActionKind::Fail { .. } => {
                b.stop = Some(false);
                return Ok(false);
            }
            _ => {}
        }
        let next: Vec<usize> = self.g.next[i]
            .iter()
            .filter(|(_, when)| outcome.follows(*when))
            .map(|(j, _)| *j)
            .collect();
        if self.g.def.actions[i].parallel && next.len() > 1 {
            return self.branches(b, &next, at);
        }
        let mut last = outcome.ok();
        for j in next {
            last = self.visit(b, j, Some(at))?;
            if b.stop.is_some() {
                break;
            }
        }
        Ok(last)
    }

    fn branches(&mut self, b: &mut Branch, next: &[usize], from: usize) -> Result<bool, Cut> {
        self.fanouts += 1;
        let fanout = self.fanouts;
        let mut all = true;
        let mut joins = BTreeSet::new();
        for (n, &j) in next.iter().enumerate() {
            let mut path = b.path.clone();
            path.push((fanout, n));
            let mut c = Branch {
                in_branch: true,
                path,
                ..Branch::default()
            };
            all &= self.visit(&mut c, j, Some(from))?;
            for (j, n) in c.arrivals {
                *b.arrivals.entry(j).or_default() += n;
                joins.insert(j);
            }
            match (b.stop, c.stop) {
                (_, Some(false)) => b.stop = Some(false),
                (None, Some(true)) => b.stop = Some(true),
                _ => {}
            }
        }
        if b.stop == Some(true) && !all {
            b.stop = Some(false);
        }
        for j in joins {
            if b.stop.is_some() {
                break;
            }
            b.resolving = Some(j);
            all = self.visit(b, j, Some(from))?;
        }
        Ok(all)
    }
}

/// Calls `see` for every run in which at most `faults` working actions
/// fail, those with the fewest unusual outcomes first. Returns false when
/// there were more than `limit` runs and the rest was left out.
pub(super) fn explore(g: &Graph, faults: usize, limit: usize, mut see: impl FnMut(&Run)) -> bool {
    // The outcomes to take first; after them, each action's usual one.
    let mut todo: VecDeque<Vec<Outcome>> = VecDeque::from([Vec::new()]);
    let mut seen = 0;
    while let Some(prefix) = todo.pop_front() {
        if seen == limit {
            return false;
        }
        seen += 1;
        let mut taken: Vec<Outcome> = Vec::new();
        let mut others: Vec<(usize, Vec<Outcome>)> = Vec::new();
        let mut failed = 0;
        let run = simulate(g, &mut |i| {
            let n = taken.len();
            let outcome = match prefix.get(n) {
                Some(&o) => o,
                None => {
                    let mut all = g.outcomes(i, failed < faults);
                    let first = all.remove(0);
                    if !all.is_empty() {
                        others.push((n, all));
                    }
                    first
                }
            };
            if !outcome.ok() && class(g.kind(i)) == Class::Work {
                failed += 1;
            }
            taken.push(outcome);
            outcome
        });
        see(&run);
        for (n, all) in others {
            for o in all {
                // More than the limit would never be looked at.
                if todo.len() <= limit {
                    let mut p = taken[..n].to_vec();
                    p.push(o);
                    todo.push_back(p);
                }
            }
        }
    }
    true
}
