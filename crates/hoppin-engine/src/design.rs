//! Looks for likely mistakes in how a pipeline or workflow is put together
//! (`hoppin run --check`, the web editor), without running it: failures
//! nobody notices, joins that never go on, parallel branches that write the
//! same place, rows added twice.
//!
//! Workflows are followed through every combination of outcomes with at
//! most one failing action (see [`explore`]), so a finding is about a run
//! that can happen. A finding is advice: the definition is valid.

use std::collections::{BTreeMap, BTreeSet};

use crate::definition::PipelineDef;
use crate::runner::RunOptions;
use crate::workflow::{ActionKind, ChildWait, When, WorkflowDef};

mod approval;
mod effects;
mod explore;
mod sql;

pub use effects::{Act, Call, Effect, Target};
use effects::{Append, Effects, Env};
use explore::{Class, Graph, Outcome, Ran, Run, class};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    /// Some run gives a wrong result.
    Warning,
    /// Fine if it is meant that way.
    Note,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Warning => "warning",
            Level::Note => "note",
        }
    }
}

/// One thing to look at.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Finding {
    pub level: Level,
    /// What kind of problem, for translations: the names in `params` are
    /// the same for every finding of a code.
    pub code: &'static str,
    /// The action or step it is about.
    pub at: String,
    pub params: BTreeMap<&'static str, String>,
    /// In English.
    pub message: String,
    /// Listed in the file's `accept-findings`: meant that way.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub accepted: bool,
    /// The `accept-findings` entry that approves it as it is now.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entry: String,
    /// It was approved, but the content has changed since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// Accepted by an entry without a mark, which also covers later changes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unmarked: bool,
}

impl Finding {
    pub fn new(
        level: Level,
        code: &'static str,
        at: &str,
        params: &[(&'static str, &str)],
        message: String,
    ) -> Finding {
        Finding {
            level,
            code,
            at: at.to_string(),
            params: params.iter().map(|(k, v)| (*k, v.to_string())).collect(),
            message,
            accepted: false,
            entry: String::new(),
            changed: false,
            unmarked: false,
        }
    }

    /// How `accept-findings` names it: `code@action-or-step`.
    pub fn key(&self) -> String {
        format!("{}@{}", self.code, self.at)
    }
}

/// Most ways through a workflow that are looked at.
const MAX_RUNS: usize = 4_000;

/// Checks a pipeline. `opts` gives the parameters and the folder of
/// relative paths, as for a run.
pub fn check_pipeline(def: &PipelineDef, opts: &RunOptions) -> Vec<Finding> {
    let e = effects::of_pipeline(def, &Env::top(opts, &def.parameters));
    let mut out = Vec::new();
    let writes: Vec<_> = e
        .all
        .iter()
        .filter(|x| {
            matches!(
                x.act,
                Act::Write | Act::Wipe | Act::Append | Act::Change | Act::Delete
            )
        })
        .collect();
    for (i, a) in writes.iter().enumerate() {
        for b in &writes[i + 1..] {
            let (Some(x), Some(y)) = (&a.step, &b.step) else {
                continue;
            };
            let clash = a.act == Act::Write || a.act == Act::Wipe || b.act == Act::Wipe;
            if x != y && clash && a.target.meets(&b.target) {
                out.push(Finding::new(
                    Level::Warning,
                    "same-output",
                    x,
                    &[("a", x), ("b", y), ("target", &a.shown)],
                    format!(
                        "steps `{x}` and `{y}` both write `{}`: only the rows of the one that \
                         finishes last may be left. Lead both to one output step",
                        a.shown
                    ),
                ));
            }
        }
    }
    for a in &e.appends {
        let at = a.step.as_deref().unwrap_or_default();
        out.push(Finding::new(
            Level::Note,
            "adds-again",
            at,
            &[("step", at), ("table", &a.shown)],
            format!(
                "every run adds rows to `{}`, so running it again with the same input adds the \
                 same rows twice. To prevent that, use mode = \"upsert\" with `keys`, \
                 truncate = true, or an `incremental` input",
                a.shown
            ),
        ));
    }
    // `db-query` statements are committed one by one unless it says otherwise.
    for s in &def.steps {
        let crate::definition::StepKind::DbQuery(q) = &s.kind else {
            continue;
        };
        if !q.execute || q.transaction {
            continue;
        }
        let written = writes
            .iter()
            .find(|w| w.step.as_deref() == Some(s.name.as_str()));
        if let Some(w) = written {
            out.push(Finding::new(
                Level::Note,
                "rows-stay",
                &s.name,
                &[("step", &s.name), ("table", &w.shown)],
                format!(
                    "`{}` commits each row's statement at once: if the run fails later, the \
                     rows already written to `{}` stay",
                    s.name, w.shown
                ),
            ));
        }
    }
    for (step, table) in &e.resumed {
        out.push(Finding::new(
            Level::Note,
            "incremental-adds-again",
            step,
            &[("step", step), ("table", table)],
            format!(
                "if the run stops after adding rows to `{table}` and before the position is \
                 saved, the next run adds them again. To prevent that, use mode = \"upsert\" \
                 with `keys`, or run with --atomic-incremental"
            ),
        ));
    }
    let env = Env::top(opts, &def.parameters);
    let mut mark = None;
    done(out, &def.accept_findings, |_| {
        mark.get_or_insert_with(|| approval::of_pipeline(def, &env))
            .clone()
    })
}

/// Checks a workflow. The pipelines, workflows and SQL files it runs are
/// read to see what they write; what cannot be read is left out.
pub fn check_workflow(def: &WorkflowDef, opts: &RunOptions) -> Vec<Finding> {
    let mut env = Env::top(opts, &def.parameters);
    effects::note_changing(def, &mut env);
    let each: Vec<Effects> = def
        .actions
        .iter()
        .map(|a| effects::of_action(&a.kind, &env))
        .collect();
    let g = Graph::new(def);
    let mut c = Check {
        g: &g,
        each: &each,
        out: Vec::new(),
        changes: env.changes(),
        silent: Vec::new(),
        told: false,
    };
    c.shape();
    c.not_waited();
    c.retries();
    let mut ran: BTreeSet<usize> = BTreeSet::new();
    let mut arrived: BTreeSet<usize> = BTreeSet::new();
    explore::explore(&g, 1, MAX_RUNS, |run| {
        ran.extend(run.ran.iter().filter(|r| r.outcome.ok()).map(|r| r.action));
        arrived.extend(&run.arrived);
        c.run(run);
    });
    c.joins(arrived.difference(&ran).copied().collect());
    c.not_told();
    let found = c.out;
    done(found, &def.accept_findings, |names| {
        approval::of_actions(def, &env, names)
    })
}

/// One finding per code, place and parameters, warnings first. `mark` gives
/// the mark of what the actions a finding names do.
fn done(
    found: Vec<Finding>,
    accept: &[String],
    mut mark: impl FnMut(&[&str]) -> String,
) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    for f in found {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    // One mark for all findings of a key: one entry approves them.
    let mut names: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for f in &out {
        let all = names.entry(f.key()).or_default();
        all.insert(&f.at);
        all.extend(
            f.params
                .iter()
                .filter(|(k, _)| {
                    matches!(**k, "a" | "b" | "action" | "after" | "writer" | "reader")
                })
                .map(|(_, v)| v.as_str()),
        );
    }
    let entries: BTreeMap<String, String> = names
        .into_iter()
        .map(|(key, names)| {
            let names: Vec<&str> = names.into_iter().collect();
            let entry = format!("{key}#{}", mark(&names));
            (key, entry)
        })
        .collect();
    for f in &mut out {
        let key = f.key();
        f.entry.clone_from(&entries[&key]);
        let now = approval::entry(&f.entry).1;
        let (mut bare, mut marked, mut same) = (false, false, false);
        for (k, m) in accept.iter().map(|a| approval::entry(a)) {
            if k != key {
                continue;
            }
            match m {
                Some(m) => {
                    marked = true;
                    same |= Some(m.to_ascii_lowercase().as_str()) == now;
                }
                None => bare = true,
            }
        }
        // A mark that no longer matches counts over an entry without one.
        f.accepted = same || (bare && !marked);
        f.changed = marked && !same;
        f.unmarked = f.accepted && !same;
    }
    out.sort_by_key(|f| f.level);
    out
}

/// The table of an append that can be in place when the workflow fails.
fn half_done(def: &WorkflowDef, each: &[Effects]) -> Option<(String, bool)> {
    let g = Graph::new(def);
    let mut found: Option<(String, bool)> = None;
    explore::explore(&g, 1, MAX_RUNS, |run| {
        if found.as_ref().is_none_or(|(_, single)| *single)
            && !run.ok
            && !run.cut
            && let Some((_, a)) = left_behind(run, each)
        {
            found = Some((a.shown.clone(), a.single));
        }
    });
    let within = each
        .iter()
        .filter_map(|e| e.half_done.clone())
        .min_by_key(|(_, single)| *single);
    match (found, within) {
        (Some(a), Some(b)) if a.1 && !b.1 => Some(b),
        (a, b) => a.or(b),
    }
}

/// The first append of the run that running everything again adds twice.
fn left_behind<'e>(run: &Run, each: &'e [Effects]) -> Option<(usize, &'e Append)> {
    // Deleting the rows first, or moving the input away afterwards, both
    // make the next run safe (also when just that failed: rare, and said
    // for nearly every load otherwise).
    let cleared = |i: usize, a: &Append| {
        run.ran
            .iter()
            .enumerate()
            .any(|(j, other)| j != i && each[other.action].clears(a))
    };
    // A single row written after a failure records that failure.
    let failed_before = |i: usize| run.ran[..i].iter().any(|r| !r.outcome.ok());
    let find = |single: bool| {
        run.ran
            .iter()
            .enumerate()
            .filter(|(i, r)| r.outcome.ok() && !(single && failed_before(*i)))
            .find_map(|(i, r)| {
                let appends = &each[r.action].appends;
                appends
                    .iter()
                    .find(|a| a.single == single && !cleared(i, a))
                    .map(|a| (r.action, a))
            })
    };
    find(false).or_else(|| find(true))
}

struct Check<'g, 'a> {
    g: &'g Graph<'a>,
    each: &'g [Effects],
    out: Vec<Finding>,
    /// Some value changes on the way, so a repeated action may do
    /// something else each time.
    changes: bool,
    /// Actions whose failure ends the workflow without a notification.
    silent: Vec<usize>,
    /// Some run sends a notification.
    told: bool,
}

impl Check<'_, '_> {
    fn name(&self, i: usize) -> &str {
        &self.g.def.actions[i].name
    }

    fn add(
        &mut self,
        level: Level,
        code: &'static str,
        at: usize,
        params: &[(&'static str, &str)],
        message: String,
    ) {
        let at = self.name(at).to_string();
        self.out
            .push(Finding::new(level, code, &at, params, message));
    }

    /// Whether the hops lead from `i` back to it.
    fn in_loop(&self, i: usize) -> bool {
        self.g.after(i).contains(&i)
    }

    /// What the hops alone tell: actions never reached, loops without end.
    fn shape(&mut self) {
        let g = self.g;
        let n = g.next.len();
        // The actions followed for each outcome.
        let ways = |i: usize, faults: bool| -> Vec<Vec<usize>> {
            if matches!(g.kind(i), ActionKind::Success | ActionKind::Fail { .. }) {
                return vec![Vec::new()];
            }
            let mut all = g.outcomes(i, faults);
            // Anything but a pause can fail, and so can a join.
            if faults && !matches!(g.kind(i), ActionKind::Wait { .. } | ActionKind::EndRepeat) {
                all.push(Outcome::Failed);
            }
            all.iter()
                .map(|o| {
                    g.next[i]
                        .iter()
                        .filter(|(_, w)| match w {
                            When::Always => true,
                            When::Success => *o == Outcome::Ok,
                            When::Missing => *o == Outcome::Missing,
                            When::Failure => !o.ok(),
                            When::DataFailure => *o == Outcome::DataFailed,
                        })
                        .map(|(j, _)| *j)
                        .collect()
                })
                .collect()
        };
        let any: Vec<Vec<Vec<usize>>> = (0..n).map(|i| ways(i, true)).collect();
        let mut reached = vec![false; n];
        let mut todo = g.starts.clone();
        while let Some(i) = todo.pop() {
            if !std::mem::replace(&mut reached[i], true) {
                todo.extend(any[i].iter().flatten());
            }
        }
        // Of several in a row, only the first.
        let mut first: Vec<usize> = Vec::new();
        for i in (0..n).filter(|&i| !reached[i]) {
            let led = (0..n).any(|p| {
                !reached[p]
                    && p != i
                    && g.next[p].iter().any(|(j, _)| *j == i)
                    && (!g.after(i).contains(&p) || first.iter().any(|f| g.after(*f).contains(&i)))
            });
            if !led {
                first.push(i);
            }
        }
        for i in first {
            let a = self.name(i).to_string();
            self.add(
                Level::Warning,
                "never-runs",
                i,
                &[("action", &a)],
                format!(
                    "`{a}` never runs: no hop that can be followed leads to it. Lead a hop from \
                     an earlier action to it, or delete it"
                ),
            );
        }
        // Actions from which the workflow can end without a failure.
        let usual: Vec<Vec<Vec<usize>>> = (0..n).map(|i| ways(i, false)).collect();
        let mut ends = vec![false; n];
        loop {
            let before = ends.iter().filter(|e| **e).count();
            for i in 0..n {
                ends[i] = ends[i] || usual[i].iter().any(|w| w.iter().all(|&j| ends[j]));
            }
            if ends.iter().filter(|e| **e).count() == before {
                break;
            }
        }
        if let Some(i) = (0..n).find(|&i| reached[i] && !ends[i] && self.in_loop(i)) {
            let a = self.name(i).to_string();
            self.add(
                Level::Warning,
                "endless-loop",
                i,
                &[("action", &a)],
                format!(
                    "the hops from `{a}` lead back to it as long as nothing fails, so the \
                     workflow only stops with an error, after 10,000 actions at the latest. Add \
                     an action in the loop that can leave it, such as `check`"
                ),
            );
        }
    }

    fn not_waited(&mut self) {
        for (i, a) in self.g.def.actions.iter().enumerate() {
            if let ActionKind::Pipeline {
                wait: ChildWait::Detached,
                ..
            }
            | ActionKind::Workflow {
                wait: ChildWait::Detached,
                ..
            } = &a.kind
            {
                self.add(
                    Level::Note,
                    "not-waited",
                    i,
                    &[("action", &a.name)],
                    format!(
                        "`{}` is started without waiting (wait = false): its failure is not \
                         noticed, and `hoppin run` stops it when the workflow ends",
                        a.name
                    ),
                );
            }
        }
    }

    /// Actions tried again although a part of them may be done.
    fn retries(&mut self) {
        for (i, a) in self.g.def.actions.iter().enumerate() {
            if a.retries > 0
                && let Some((table, single)) = self.each[i].half_done.clone()
            {
                self.twice(i, &table, single);
            }
        }
    }

    /// `single`: a row written in the statement, often a log: only a note.
    fn twice(&mut self, i: usize, table: &str, single: bool) {
        let a = self.name(i).to_string();
        let level = if single { Level::Note } else { Level::Warning };
        self.add(
            level,
            "retry-adds-again",
            i,
            &[("action", &a), ("table", table)],
            format!(
                "`{a}` can run again after its rows are already in `{table}`, which adds them \
                 twice. Use mode = \"upsert\" with `keys`, or delete the rows first in the same \
                 action"
            ),
        );
    }

    /// One way through the workflow.
    fn run(&mut self, run: &Run) {
        self.repeated(run);
        self.beside(run);
        if run.cut {
            return;
        }
        self.told |= run.ran.iter().any(|r| {
            matches!(
                self.g.kind(r.action),
                ActionKind::Notify { .. } | ActionKind::Mail(_)
            )
        });
        let failed = run
            .ran
            .iter()
            .position(|r| !r.outcome.ok() && class(self.g.kind(r.action)) == Class::Work);
        if let Some(at) = failed {
            if run.ok {
                self.hidden(run, at);
            } else if !run.ran.iter().any(|r| {
                matches!(
                    self.g.kind(r.action),
                    ActionKind::Notify { .. } | ActionKind::Mail(_)
                )
            }) && !self.silent.contains(&run.ran[at].action)
            {
                self.silent.push(run.ran[at].action);
            }
        }
        if !run.ok
            && let Some((i, append)) = left_behind(run, self.each)
        {
            let a = self.name(i).to_string();
            let table = append.shown.clone();
            self.add(
                Level::Note,
                "rerun-adds-again",
                i,
                &[("action", &a), ("table", &table)],
                format!(
                    "`{a}` adds rows to `{table}`. When a later action fails and the whole \
                     workflow runs again, the same rows are added twice. Go on with \
                     --resume-from instead, or use mode = \"upsert\" with `keys`"
                ),
            );
        }
    }

    /// A failure of the action at `at` that the workflow's result hides.
    fn hidden(&mut self, run: &Run, at: usize) {
        let i = run.ran[at].action;
        let a = self.name(i).to_string();
        // What the failure led to, also through a join it made fail.
        let mut after: Vec<&Ran> = run.below(at);
        for (j, r) in run.ran.iter().enumerate().skip(at + 1) {
            if matches!(self.g.kind(r.action), ActionKind::Join) && !r.outcome.ok() {
                after.extend(run.below(j));
            }
        }
        if after
            .iter()
            .any(|r| matches!(self.g.kind(r.action), ActionKind::Success))
        {
            return;
        }
        let tidy = |r: &&Ran| {
            let k = self.g.kind(r.action);
            matches!(class(k), Class::Report | Class::Control)
                || matches!(
                    k,
                    ActionKind::MoveFiles { .. }
                        | ActionKind::DeleteFiles { .. }
                        | ActionKind::DeleteFolder { .. }
                        | ActionKind::SnowflakeWarehouse { .. }
                )
        };
        let Some(next) = after.iter().find(|r| !tidy(r)).or(after.last()) else {
            self.add(
                Level::Warning,
                "failure-hidden",
                i,
                &[("action", &a)],
                format!(
                    "when `{a}` fails, the workflow can still end as a success, because a later \
                     action decides the result. Add a hop with when = \"failure\" from `{a}` to a \
                     `fail` action, or set keep-failures = true for the workflow"
                ),
            );
            return;
        };
        let b = self.name(next.action).to_string();
        if after.iter().all(tidy) {
            self.add(
                Level::Warning,
                "failure-ends-ok",
                i,
                &[("action", &a), ("after", &b)],
                format!(
                    "when `{a}` fails, `{b}` runs and the workflow ends as a success. Add a \
                     `fail` action after `{b}` so that the run counts as failed"
                ),
            );
        } else if !self.g.next[i]
            .iter()
            .any(|(_, w)| matches!(w, When::Failure | When::DataFailure))
            // Cleaning up first is often allowed to fail.
            && !matches!(
                self.g.kind(i),
                ActionKind::DeleteFiles { .. } | ActionKind::DeleteFolder { .. }
            )
        {
            self.add(
                Level::Note,
                "failure-ignored",
                i,
                &[("action", &a), ("after", &b)],
                format!(
                    "the workflow goes on to `{b}` also when `{a}` fails, and can then end as a \
                     success. If a failure of `{a}` matters, set keep-failures = true for the \
                     workflow"
                ),
            );
        }
    }

    /// Actions that ran more than once.
    fn repeated(&mut self, run: &Run) {
        let mut times: BTreeMap<usize, usize> = BTreeMap::new();
        for r in run.ran.iter().filter(|r| r.outcome.ok()) {
            *times.entry(r.action).or_default() += 1;
        }
        for (i, _) in times.into_iter().filter(|(_, n)| *n > 1) {
            if class(self.g.kind(i)) != Class::Work {
                continue;
            }
            if self.in_loop(i) {
                // A loop for the next month, say, is meant.
                let appends = &self.each[i].appends;
                let table = appends
                    .iter()
                    .find(|a| !a.single)
                    .or(appends.first())
                    .map(|a| (a.shown.clone(), a.single));
                if let (false, Some((table, single))) = (self.changes, table) {
                    self.twice(i, &table, single);
                }
            } else if !self.above_loops(i) {
                let a = self.name(i).to_string();
                self.add(
                    Level::Warning,
                    "runs-twice",
                    i,
                    &[("action", &a)],
                    format!(
                        "`{a}` can run more than once in one run: once for each hop that reaches \
                         it. To run it once, after all of them, put a `join` action in front"
                    ),
                );
            }
        }
    }

    /// Whether a loop leads to action `i`, which repeats it.
    fn above_loops(&self, i: usize) -> bool {
        (0..self.g.next.len()).any(|j| self.in_loop(j) && self.g.after(j).contains(&i))
    }

    /// Parallel actions that get in each other's way.
    fn beside(&mut self, run: &Run) {
        for (n, x) in run.ran.iter().enumerate() {
            for y in &run.ran[n + 1..] {
                if x.beside(y) {
                    self.pair(x.action, y.action);
                }
            }
        }
    }

    fn pair(&mut self, i: usize, j: usize) {
        let (a, b) = (self.name(i).to_string(), self.name(j).to_string());
        for x in &self.each[i].all {
            for y in &self.each[j].all {
                if !x.target.meets(&y.target) {
                    continue;
                }
                let shown = &x.shown;
                let params = [("a", a.as_str()), ("b", b.as_str()), ("target", shown)];
                if clash(x.act, y.act) {
                    self.out.push(Finding::new(
                        Level::Warning,
                        "parallel-write",
                        &a,
                        &params,
                        format!(
                            "`{a}` and `{b}` can run at the same time and both use `{shown}`, \
                             which one of them replaces or deletes: the result depends on which \
                             is faster. Run them one after the other"
                        ),
                    ));
                    return;
                }
                let reads = |e: &Effects, t: &Target| {
                    e.all
                        .iter()
                        .all(|z| z.act == Act::Read || !z.target.meets(t))
                };
                let adds = |act| matches!(act, Act::Append | Act::Change | Act::Delete);
                let (writer, reader) = if adds(x.act) && reads(&self.each[j], &x.target) {
                    (&a, &b)
                } else if adds(y.act) && reads(&self.each[i], &y.target) {
                    (&b, &a)
                } else {
                    continue;
                };
                self.out.push(Finding::new(
                    Level::Note,
                    "parallel-read",
                    &a,
                    &[
                        ("writer", writer.as_str()),
                        ("reader", reader.as_str()),
                        ("target", shown),
                    ],
                    format!(
                        "`{reader}` reads `{shown}` while `{writer}` may still be changing it. If \
                         it needs the new rows, run it after `{writer}`"
                    ),
                ));
                return;
            }
        }
    }

    /// Joins that got a hop but never went on: looked at again with any
    /// number of failures.
    fn joins(&mut self, mut open: BTreeSet<usize>) {
        open.retain(|&i| matches!(self.g.kind(i), ActionKind::Join));
        if open.is_empty() {
            return;
        }
        let complete = explore::explore(self.g, usize::MAX, MAX_RUNS, |run| {
            for r in run.ran.iter().filter(|r| r.outcome.ok()) {
                open.remove(&r.action);
            }
        });
        for i in open.into_iter().filter(|_| complete) {
            let a = self.name(i).to_string();
            self.add(
                Level::Warning,
                "join-never-runs",
                i,
                &[("action", &a)],
                format!(
                    "`{a}` waits for every action with a hop to it, but no run gets there from \
                     all of them, so what comes after it never runs. Lead each way to the next \
                     action directly, without the join"
                ),
            );
        }
    }

    /// A workflow that sends notifications, but not for every failure.
    fn not_told(&mut self) {
        if !self.told || self.silent.is_empty() {
            return;
        }
        let names: Vec<String> = self
            .silent
            .iter()
            .map(|&i| format!("`{}`", self.name(i)))
            .collect();
        let list = names.join(", ");
        self.add(
            Level::Note,
            "failure-not-told",
            self.silent[0],
            &[("actions", &list)],
            format!(
                "the workflow sends notifications, but none when this fails: {list}. Add a hop \
                 with when = \"failure\" to a `notify` action"
            ),
        );
    }
}

/// Whether doing both at the same time can break the result.
fn clash(a: Act, b: Act) -> bool {
    let file = |x| matches!(x, Act::Write | Act::Remove);
    a == Act::Wipe || b == Act::Wipe || file(a) || file(b)
}

/// What a definition writes, reads and deletes, to compare with another one
/// that may run at the same time (two schedules).
pub struct Footprint(Effects);

impl Footprint {
    /// The table or file on which the two can break each other's result.
    pub fn clash(&self, other: &Footprint) -> Option<&str> {
        self.0.all.iter().find_map(|x| {
            other
                .0
                .all
                .iter()
                .any(|y| x.target.meets(&y.target) && clash(x.act, y.act))
                .then_some(x.shown.as_str())
        })
    }
}

/// See [`Definition::usage`].
pub struct Usage {
    pub effects: Vec<Effect>,
    pub calls: Vec<Call>,
    /// The child definition (`None`: this one) and a name only known while
    /// running.
    pub unknown: Vec<(Option<std::path::PathBuf>, String)>,
    /// The tables that running it all again would add the same rows to,
    /// with the step when it is one of this definition's.
    pub repeats: Vec<(String, Option<String>)>,
}

/// A pipeline or a workflow.
pub enum Definition {
    Pipeline(PipelineDef),
    Workflow(WorkflowDef),
}

impl Definition {
    pub fn parse(src: &str) -> Result<Definition, String> {
        if crate::workflow::is_workflow(src) {
            crate::workflow::parse(src).map(Definition::Workflow)
        } else {
            crate::definition::parse(src).map(Definition::Pipeline)
        }
    }

    pub fn check(&self, opts: &RunOptions) -> Vec<Finding> {
        match self {
            Definition::Pipeline(d) => check_pipeline(d, opts),
            Definition::Workflow(d) => check_workflow(d, opts),
        }
    }

    /// What it reads, writes and runs, its child definitions included,
    /// found without running anything.
    pub fn usage(&self, opts: &RunOptions) -> Usage {
        let Footprint(e) = self.footprint(opts);
        let mut repeats: Vec<(String, Option<String>)> = e
            .appends
            .iter()
            .filter(|a| !e.clears(a))
            .map(|a| (a.shown.clone(), a.step.clone()))
            .collect();
        repeats.sort();
        repeats.dedup();
        Usage {
            repeats,
            effects: e.all,
            calls: e.calls,
            unknown: e.unknown,
        }
    }

    pub fn footprint(&self, opts: &RunOptions) -> Footprint {
        Footprint(match self {
            Definition::Pipeline(d) => effects::of_pipeline(d, &Env::top(opts, &d.parameters)),
            Definition::Workflow(d) => {
                let mut env = Env::top(opts, &d.parameters);
                effects::note_changing(d, &mut env);
                let mut all = Effects::default();
                for a in &d.actions {
                    all.take(effects::of_action(&a.kind, &env));
                }
                all
            }
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/design_tests.rs"]
mod tests;
