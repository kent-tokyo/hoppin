//! Process-local Prometheus metrics for server-started runs.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::header;
use axum::response::IntoResponse;

use crate::run::{RunAnswer, RunState};

#[derive(Default)]
struct Metrics {
    started: AtomicU64,
    active: AtomicU64,
    ok: AtomicU64,
    failed: AtomicU64,
    partial: AtomicU64,
    cancelled: AtomicU64,
    interrupted: AtomicU64,
}

static RUNS: Metrics = Metrics {
    started: AtomicU64::new(0),
    active: AtomicU64::new(0),
    ok: AtomicU64::new(0),
    failed: AtomicU64::new(0),
    partial: AtomicU64::new(0),
    cancelled: AtomicU64::new(0),
    interrupted: AtomicU64::new(0),
};

/// Keeps the active count correct even when a run thread unwinds.
pub(crate) struct RunGuard<'a> {
    metrics: &'a Metrics,
    finished: bool,
}

impl Metrics {
    fn start(&self) -> RunGuard<'_> {
        self.started.fetch_add(1, Ordering::Relaxed);
        self.active.fetch_add(1, Ordering::Relaxed);
        RunGuard {
            metrics: self,
            finished: false,
        }
    }

    fn render(&self) -> String {
        let get = |v: &AtomicU64| v.load(Ordering::Relaxed);
        format!(
            "# HELP hoppin_runs_started_total Server-started pipeline and workflow runs.\n\
             # TYPE hoppin_runs_started_total counter\n\
             hoppin_runs_started_total {}\n\
             # HELP hoppin_runs_active Currently active server-started runs.\n\
             # TYPE hoppin_runs_active gauge\n\
             hoppin_runs_active {}\n\
             # HELP hoppin_runs_finished_total Finished server-started runs by outcome.\n\
             # TYPE hoppin_runs_finished_total counter\n\
             hoppin_runs_finished_total{{outcome=\"ok\"}} {}\n\
             hoppin_runs_finished_total{{outcome=\"failed\"}} {}\n\
             hoppin_runs_finished_total{{outcome=\"partial\"}} {}\n\
             hoppin_runs_finished_total{{outcome=\"cancelled\"}} {}\n\
             hoppin_runs_finished_total{{outcome=\"interrupted\"}} {}\n",
            get(&self.started),
            get(&self.active),
            get(&self.ok),
            get(&self.failed),
            get(&self.partial),
            get(&self.cancelled),
            get(&self.interrupted),
        )
    }
}

impl RunGuard<'_> {
    pub(crate) fn finish(mut self, answer: &RunAnswer) {
        let counter = if answer.cancelled || answer.state == Some(RunState::Cancelled) {
            &self.metrics.cancelled
        } else if answer.state == Some(RunState::Partial) {
            &self.metrics.partial
        } else if answer.problem.is_some() || answer.state == Some(RunState::RolledBack) {
            &self.metrics.failed
        } else {
            &self.metrics.ok
        };
        counter.fetch_add(1, Ordering::Relaxed);
        self.finished = true;
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.metrics.interrupted.fetch_add(1, Ordering::Relaxed);
        }
        self.metrics.active.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) fn start_run() -> RunGuard<'static> {
    RUNS.start()
}

#[cfg(test)]
pub(crate) fn completed_ok() -> u64 {
    RUNS.ok.load(Ordering::Relaxed)
}

pub(crate) async fn scrape() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        RUNS.render(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_outcomes_and_unwinding() {
        let metrics = Metrics::default();
        let active = metrics.start();
        assert!(metrics.render().contains("hoppin_runs_active 1\n"));
        active.finish(&RunAnswer::default());
        metrics.start().finish(&RunAnswer {
            state: Some(RunState::RolledBack),
            ..Default::default()
        });
        metrics.start().finish(&RunAnswer {
            state: Some(RunState::Partial),
            ..Default::default()
        });
        metrics.start().finish(&RunAnswer {
            cancelled: true,
            ..Default::default()
        });
        drop(metrics.start());
        let text = metrics.render();
        assert!(text.contains("hoppin_runs_started_total 5\n"));
        assert!(text.contains("hoppin_runs_active 0\n"));
        for outcome in ["ok", "failed", "partial", "cancelled", "interrupted"] {
            assert!(text.contains(&format!(
                "hoppin_runs_finished_total{{outcome=\"{outcome}\"}} 1\n"
            )));
        }
    }
}
