//! Steps that wait between rows.

use super::*;

#[derive(Clone)]
pub(super) struct DelayControl {
    pub(super) stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

pub(super) fn wait_delay(millis: u64, control: &Option<DelayControl>) -> bool {
    use std::sync::atomic::Ordering;
    let stopped = || {
        control.as_ref().is_some_and(|c| {
            c.stop.load(Ordering::Relaxed)
                || c.cancel.as_ref().is_some_and(|v| v.load(Ordering::Relaxed))
        })
    };
    let mut remaining = std::time::Duration::from_millis(millis);
    while !remaining.is_zero() {
        if stopped() {
            return false;
        }
        let chunk = remaining.min(std::time::Duration::from_millis(50));
        std::thread::sleep(chunk);
        remaining = remaining.saturating_sub(chunk);
    }
    !stopped()
}

/// Delay each row before passing it downstream.
pub struct Delay {
    pub(super) millis: u64,
    pub(super) control: Option<DelayControl>,
}

impl Delay {
    pub fn new(millis: u64) -> Self {
        Self {
            millis,
            control: None,
        }
    }
}

impl Transform for Delay {
    fn set_control(
        &mut self,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.control = Some(DelayControl { stop, cancel });
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(if wait_delay(self.millis, &self.control) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Delay rows using timeout and scale values from optional input fields.
pub struct DynamicDelay {
    pub(super) amount: u64,
    pub(super) scale: u64,
    pub(super) timeout_field: Option<String>,
    pub(super) scale_field: Option<String>,
    pub(super) timeout_index: Option<usize>,
    pub(super) scale_index: Option<usize>,
    pub(super) control: Option<DelayControl>,
}

impl DynamicDelay {
    pub fn new(
        amount: u64,
        scale: u64,
        timeout_field: Option<String>,
        scale_field: Option<String>,
    ) -> Self {
        Self {
            amount,
            scale,
            timeout_field,
            scale_field,
            timeout_index: None,
            scale_index: None,
            control: None,
        }
    }
}

impl Transform for DynamicDelay {
    fn set_control(
        &mut self,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.control = Some(DelayControl { stop, cancel });
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let lookup = |name: &Option<String>| {
            name.as_ref()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .transpose()
        };
        self.timeout_index = lookup(&self.timeout_field)?;
        self.scale_index = lookup(&self.scale_field)?;
        if let Some(index) = self.timeout_index
            && !matches!(
                input.fields[index].ty,
                DataType::Integer | DataType::Decimal { .. } | DataType::Float | DataType::String
            )
        {
            return Err(DataError::new(
                Location::default(),
                "delay timeout field must be numeric or text",
            ));
        }
        if let Some(index) = self.scale_index
            && input.fields[index].ty != DataType::String
        {
            return Err(DataError::new(
                Location::default(),
                "delay scale field must be text",
            ));
        }
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let error = |message: &str| DataError::new(Location::default(), message);
        let amount = match self.timeout_index.map(|i| &row.values[i]) {
            None => self.amount,
            Some(Value::Null) => 0,
            Some(Value::Int(n)) if *n >= 0 => *n as u64,
            Some(Value::Text(s)) if s.is_empty() => 0,
            Some(value) => {
                let number = match value {
                    Value::Float(n) => Some(*n),
                    Value::Decimal(s) | Value::Text(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .ok_or_else(|| error("invalid delay timeout field"))?;
                if number.is_nan() {
                    // Java Math.round(NaN) returns zero in Hop.
                    0
                } else {
                    let rounded = (number + 0.5).floor();
                    if !rounded.is_finite() || rounded < 0.0 || rounded >= i64::MAX as f64 {
                        return Err(error("delay timeout field out of range"));
                    }
                    rounded as u64
                }
            }
        };
        let scale = match self.scale_index.map(|i| &row.values[i]) {
            None => self.scale,
            Some(Value::Null) => 1000,
            Some(Value::Text(s)) if s.is_empty() => 1000,
            Some(Value::Text(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "ms" | "msec" | "millisecond" | "milliseconds" => 1,
                "s" | "sec" | "secs" | "second" | "seconds" => 1000,
                "m" | "min" | "mins" | "minute" | "minutes" => 60000,
                "h" | "hr" | "hour" | "hours" => 3600000,
                _ => return Err(error("invalid delay scale field")),
            },
            _ => return Err(error("delay scale field must be text")),
        };
        let millis = amount
            .checked_mul(scale)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or_else(|| error("delay is too large"))?;
        Ok(if wait_delay(millis, &self.control) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}
