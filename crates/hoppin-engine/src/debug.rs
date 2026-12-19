//! A single conditional breakpoint on a transform's incoming rows.
use crate::expr::{self, Expr};
use hoppin_core::data::{Row, Schema};
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct BreakpointSnapshot {
    pub paused: bool,
    pub finished: bool,
    pub hits: u64,
    pub schema: Option<Schema>,
    pub row: Option<Row>,
}

#[derive(Debug)]
struct State {
    expression: Expr,
    schema: Option<Schema>,
    row: Option<Row>,
    paused: bool,
    finished: bool,
    armed: bool,
    claimed: bool,
    hits: u64,
}

/// A single-use breakpoint. A matching row is held before the selected
/// transform consumes it. Call `resume` to continue to the next match; a
/// cancellation flag passed to the run also wakes a paused breakpoint.
#[derive(Debug)]
pub struct Breakpoint {
    step: String,
    state: Mutex<State>,
    signal: Condvar,
}

impl Breakpoint {
    pub fn new(step: impl Into<String>, condition: &str) -> Result<Self, String> {
        let expression = expr::parse(condition)?;
        Ok(Self {
            step: step.into(),
            state: Mutex::new(State {
                expression,
                schema: None,
                row: None,
                paused: false,
                finished: false,
                armed: false,
                claimed: false,
                hits: 0,
            }),
            signal: Condvar::new(),
        })
    }
    pub fn step(&self) -> &str {
        &self.step
    }
    pub fn snapshot(&self) -> BreakpointSnapshot {
        let state = self.state.lock().expect("breakpoint");
        BreakpointSnapshot {
            paused: state.paused,
            finished: state.finished,
            hits: state.hits,
            schema: state.schema.clone(),
            row: state.row.clone(),
        }
    }
    /// Returns false if the run is not paused.
    pub fn resume(&self) -> bool {
        let mut state = self.state.lock().expect("breakpoint");
        if !state.paused {
            return false;
        }
        state.paused = false;
        state.row = None;
        self.signal.notify_all();
        true
    }
    pub(crate) fn claim(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "breakpoint lock poisoned")?;
        if state.claimed {
            return Err("a breakpoint can only be used for one run".into());
        }
        state.claimed = true;
        Ok(())
    }
    pub(crate) fn arm(&self, schema: &Schema) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "breakpoint lock poisoned")?;
        if state.armed || state.finished {
            return Err("a breakpoint can only be used for one run".into());
        }
        state.armed = true;
        state.expression.resolve(schema)?;
        if state.expression.data_type() != hoppin_core::data::DataType::Boolean {
            return Err("the breakpoint condition must be true or false".into());
        }
        state.schema = Some(schema.clone());
        Ok(())
    }
    pub(crate) fn observe(
        &self,
        row: &Row,
        cancel: Option<&AtomicBool>,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "breakpoint lock poisoned")?;
        if !state
            .expression
            .eval(&row.values)
            .map_err(|e| format!("breakpoint condition: {e}"))?
        {
            return Ok(());
        }
        state.hits += 1;
        state.row = Some(row.clone());
        state.paused = true;
        self.signal.notify_all();
        while state.paused {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(crate::runner::CANCELLED.into());
            }
            if stop.load(Ordering::Relaxed) {
                return Err("the run stopped while paused".into());
            }
            state = self
                .signal
                .wait_timeout(state, Duration::from_millis(50))
                .map_err(|_| "breakpoint lock poisoned")?
                .0;
        }
        Ok(())
    }
    pub(crate) fn finish(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.finished = true;
            state.paused = false;
            state.row = None;
            self.signal.notify_all();
        }
    }
}
