//! An input's first row-by-row steps (type conversion, calculations,
//! filters) run on several threads.
//!
//! The input thread deals batches of rows out to the workers in turn, and a
//! collector takes them back in the same order and runs the rest of the
//! segment, so rows, counts, rejects and the first error are those of one
//! thread.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, ScopedJoinHandle};

use super::segment::{Sink, push_through};
use super::*;
use crate::runner::transform;

/// Batches in front of and behind each worker.
const WAITING: usize = 2;
/// More threads than this wait for the input or the output.
const MOST_WORKERS: usize = 4;

/// What the input thread hands on, in the order of the input.
pub(super) enum Feed {
    Rows(Vec<Item>),
    /// Rows the worker builds first.
    Unbuilt(Box<dyn FnOnce() -> Result<Vec<Item>, DataError> + Send>),
    /// The input failed after the rows before.
    Failed(String),
    End,
}

/// What became of one item of the input.
enum Stepped {
    /// Through every parallel step.
    Keep(Row),
    /// Left out by the filter at this position.
    Skip(usize),
    Reject {
        at: usize,
        row: Row,
        reason: String,
        column: Option<String>,
    },
    /// Rejected by the input itself.
    Input(Rejected),
}

enum Stepping {
    Rows {
        rows: Vec<Stepped>,
        /// A step failed on the row after these.
        failed: Option<String>,
    },
    Failed(String),
    End,
}

type Steps = Vec<Box<dyn Transform + Send>>;

/// How many of the segment's first steps can run on several threads, or 0
/// when that is not worth it or would change what the run reports.
pub(super) fn eligible(seg: &Segment) -> usize {
    let s = &seg.shared;
    let observed = s.profile_steps
        || s.breakpoint.is_some()
        || s.capture.is_some()
        || s.bounded_capture.is_some()
        || s.reject_log.is_some();
    // Rows on a `false` or `error` route are taken as each step sees them.
    let routed = matches!(&seg.tail, Tail::Outs(o) if !o.falses.is_empty() || !o.errors.is_empty());
    if observed || routed || workers() < 2 {
        return 0;
    }
    let row_by_row = |u: &Unit| {
        matches!(
            u.step.kind,
            StepKind::Cast { .. }
                | StepKind::Calc { .. }
                | StepKind::Filter { .. }
                | StepKind::Select { .. }
                | StepKind::Remove { .. }
                | StepKind::Rename { .. }
                | StepKind::IfNull { .. }
                | StepKind::Map { .. }
        ) && u.t.is_some()
    };
    let n = seg.units.iter().take_while(|u| row_by_row(u)).count();
    let costly = seg.units[..n].iter().any(|u| {
        matches!(
            u.step.kind,
            StepKind::Cast { .. } | StepKind::Calc { .. } | StepKind::Filter { .. }
        )
    });
    if costly { n } else { 0 }
}

/// The threads left beside the input's: at most [`MOST_WORKERS`] unless more
/// are asked for. A single worker only adds a hand-over, so it takes two.
fn workers() -> usize {
    let beside = hoppin_core::limits::threads().saturating_sub(1);
    match hoppin_core::limits::asked_threads() {
        Some(_) => beside,
        None => beside.min(MOST_WORKERS),
    }
}

/// A copy of the first `n` steps for each worker.
pub(super) fn copies(seg: &Segment, n: usize) -> Result<Vec<Steps>, String> {
    (0..workers())
        .map(|_| {
            seg.units[..n]
                .iter()
                .map(|u| {
                    let mut t = transform(&u.step)?.expect("a transform step");
                    t.output_schema(&u.input_schema)
                        .map_err(|e| e.to_string())?;
                    Ok(t)
                })
                .collect()
        })
        .collect()
}

fn step(steps: &mut Steps, rows: Vec<Item>) -> Stepping {
    let mut out = Vec::with_capacity(rows.len());
    'rows: for item in rows {
        let mut row = match item {
            Item::Row(r) => r,
            Item::Rejected(r) => {
                out.push(Stepped::Input(r));
                continue;
            }
        };
        for (at, t) in steps.iter_mut().enumerate() {
            match t.apply(row) {
                Ok(Outcome::Keep(r)) => row = r,
                Ok(Outcome::Skip) => {
                    out.push(Stepped::Skip(at));
                    continue 'rows;
                }
                Ok(Outcome::Reject {
                    row,
                    reason,
                    column,
                }) => {
                    out.push(Stepped::Reject {
                        at,
                        row,
                        reason,
                        column,
                    });
                    continue 'rows;
                }
                Ok(_) => unreachable!("one row in, at most one out"),
                Err(e) => {
                    return Stepping::Rows {
                        rows: out,
                        failed: Some(e.to_string()),
                    };
                }
            }
        }
        out.push(Stepped::Keep(row));
    }
    Stepping::Rows {
        rows: out,
        failed: None,
    }
}

fn work(mut steps: Steps, rows: Receiver<Feed>, out: SyncSender<Stepping>) {
    for feed in rows {
        let done = match feed {
            Feed::Rows(rows) => step(&mut steps, rows),
            Feed::Unbuilt(build) => match build() {
                Ok(rows) => step(&mut steps, rows),
                Err(e) => Stepping::Failed(e.to_string()),
            },
            Feed::Failed(e) => Stepping::Failed(e),
            Feed::End => Stepping::End,
        };
        if out.send(done).is_err() {
            return;
        }
    }
}

/// Counts one stepped item as the steps would have, and sends a kept row on
/// through the steps after them.
fn collect(
    seg: &mut Segment,
    n: usize,
    input: &str,
    item: Stepped,
    sink: &mut Sink,
) -> Result<(), Fail> {
    let passed = match &item {
        Stepped::Keep(_) => n,
        Stepped::Skip(at) | Stepped::Reject { at, .. } => *at,
        Stepped::Input(_) => 0,
    };
    for u in &mut seg.units[..passed] {
        u.rep.rows_in += 1;
        u.rep.rows_out += 1;
    }
    match item {
        Stepped::Keep(row) => push_through(&mut seg.units[n..], &seg.shared, row, sink)?,
        Stepped::Skip(at) => {
            let u = &mut seg.units[at];
            u.rep.rows_in += 1;
            u.rep.skipped += 1;
        }
        Stepped::Reject {
            at,
            row,
            reason,
            column,
        } => {
            let u = &mut seg.units[at];
            u.rep.rows_in += 1;
            u.rep.reject(column.as_deref(), &reason);
            let mut location = Location::file(&u.step.name).with_row(row.row);
            location.column = column;
            seg.shared.reject(
                &u.step.name,
                Rejected {
                    location,
                    reason,
                    raw: row.values.iter().map(ToString::to_string).collect(),
                },
            );
        }
        Stepped::Input(r) => seg.shared.reject(input, r),
    }
    Ok(())
}

/// What the input thread fills: each batch goes to the next worker.
pub(super) struct Deal {
    to: Vec<SyncSender<Feed>>,
    turn: usize,
}

impl Deal {
    /// `false` when the steps stopped taking rows.
    pub(super) fn send(&mut self, feed: Feed) -> bool {
        let i = self.turn;
        self.turn = (i + 1) % self.to.len();
        self.to[i].send(feed).is_ok()
    }
}

/// Runs the segment whose first `n` steps have the `copies` while `read`
/// deals the input out, on this thread.
pub(super) fn run(
    seg: Segment,
    n: usize,
    copies: Vec<Steps>,
    input: &str,
    read: impl FnOnce(&mut Deal),
) -> (Vec<StepReport>, Result<Pendings, Fail>) {
    thread::scope(|scope| {
        let mut to = Vec::new();
        let mut from = Vec::new();
        for steps in copies {
            let (rows_in, rows) = sync_channel(WAITING);
            let (out, done) = sync_channel(WAITING);
            scope.spawn(move || work(steps, rows, out));
            to.push(rows_in);
            from.push(done);
        }
        let input = input.to_string();
        let collector: ScopedJoinHandle<_> = scope.spawn(move || {
            let mut turn = 0;
            // Taken by the closure so that the workers stop when it returns.
            run_segment(seg, move |seg, sink| {
                let next = from[turn].recv().map_err(|_| Fail::Gone)?;
                turn = (turn + 1) % from.len();
                match next {
                    Stepping::Rows { rows, failed } => {
                        for item in rows {
                            collect(seg, n, &input, item, sink)?;
                        }
                        match failed {
                            Some(e) => Err(Fail::Real(e)),
                            None => Ok(true),
                        }
                    }
                    Stepping::Failed(e) => Err(Fail::Real(e)),
                    Stepping::End => Ok(false),
                }
            })
        });
        let mut deal = Deal { to, turn: 0 };
        read(&mut deal);
        drop(deal);
        collector
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}
