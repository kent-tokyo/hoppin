//! Typed, ordered batches for REST and trusted external programs. No automatic
//! retry: a service may already have committed side effects when a call fails.
use super::*;
use crate::transform::{Outcome, Rows, Transform, cast};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use serde_json::Value as J;
use std::io::Read;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
pub struct Udf {
    config: UdfOptions,
    columns: Vec<usize>,
    types: Vec<DataType>,
    batch: Vec<Row>,
    bytes: usize,
    stop: Option<Arc<AtomicBool>>,
    cancel: Option<Arc<AtomicBool>>,
    wasm: Option<super::wasm::Wasm>,
    native: Option<super::native::Native>,
    width: usize,
    failed: Option<String>,
}
impl Udf {
    pub fn new(config: UdfOptions) -> Self {
        Self {
            config,
            columns: vec![],
            types: vec![],
            batch: vec![],
            bytes: 0,
            stop: None,
            cancel: None,
            wasm: None,
            native: None,
            width: 0,
            failed: None,
        }
    }
    fn json(v: &Value) -> Result<J, DataError> {
        Ok(match v {
            Value::Null => J::Null,
            Value::Bool(b) => (*b).into(),
            Value::Int(i) => (*i).into(),
            Value::Decimal(d) => d
                .parse()
                .map_err(|_| err("UDF decimal cannot be represented as JSON"))?,
            Value::Float(f) => serde_json::Number::from_f64(*f)
                .map(Into::into)
                .ok_or_else(|| err("UDF cannot serialize non-finite floats"))?,
            _ => v.to_string().into(),
        })
    }
    fn flush(&mut self) -> Result<Vec<Row>, DataError> {
        if self.batch.is_empty() {
            return Ok(vec![]);
        }
        if self
            .stop
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
            || self
                .cancel
                .as_ref()
                .is_some_and(|s| s.load(Ordering::Relaxed))
        {
            return Err(err("UDF cancelled"));
        }
        let rows = self
            .batch
            .iter()
            .map(|r| {
                self.columns
                    .iter()
                    .map(|&i| Self::json(&r.values[i]))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let document = serde_json::json!({"protocol":"hoppin-udf-v1","columns":self.config.columns,"rows":rows});
        let mut writer = BoundedJson {
            bytes: Vec::new(),
            limit: self.config.max_bytes,
        };
        serde_json::to_writer(&mut writer, &document).map_err(|_| {
            err("UDF batch serialization exceeds max-bytes or failed; reduce batch-size")
        })?;
        let request = writer.bytes;
        let response = if self.config.transport == "wasm" {
            self.wasm
                .as_ref()
                .ok_or_else(|| err("WASM UDF has no validated module"))?
                .call(
                    &self.config,
                    &request,
                    self.stop.as_deref(),
                    self.cancel.as_deref(),
                )?
        } else if self.config.transport == "native" {
            self.native
                .as_mut()
                .ok_or_else(|| err("native UDF has no frozen module"))?
                .call(request, self.stop.as_deref(), self.cancel.as_deref())?
        } else if self.config.transport == "rest" {
            let agent: ureq::Agent = crate::redirect::manual(ureq::Agent::config_builder())
                .timeout_global(Some(Duration::from_millis(self.config.timeout_ms)))
                .http_status_as_error(false)
                .build()
                .into();
            let mut req = agent
                .post(self.config.url.as_ref().unwrap())
                .header("Content-Type", "application/json");
            for (k, v) in &self.config.headers {
                req = req.header(k, v);
            }
            let mut result = req
                .send(&request)
                .map_err(|_| err("UDF request failed (endpoint and credentials withheld)"))?;
            if !result.status().is_success() {
                return Err(err(format!(
                    "UDF returned HTTP {}; call was not retried",
                    result.status().as_u16()
                )));
            }
            let mut bytes = vec![];
            result
                .body_mut()
                .as_reader()
                .take(self.config.max_bytes as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| err("UDF response read failed"))?;
            bytes
        } else {
            let dir =
                tempfile::tempdir().map_err(|_| err("cannot create private UDF directory"))?;
            let input = dir.path().join("input.json");
            std::fs::write(&input, request).map_err(|_| err("cannot prepare UDF input"))?;
            let mut command = std::process::Command::new(self.config.program.as_ref().unwrap());
            command
                .env_clear()
                .envs(&self.config.environment)
                .current_dir(dir.path());
            for arg in &self.config.arguments {
                if arg == "{input}" {
                    command.arg(&input);
                } else {
                    command.arg(arg);
                }
            }
            let result = crate::workflow::shell::run_limited(
                command,
                Some(Duration::from_millis(self.config.timeout_ms)),
                self.cancel.as_deref(),
                self.stop.as_deref(),
                self.config.max_bytes,
            )
            .map_err(|_| err("external UDF failed or exceeded its output limit"))?;
            match result.end {
                crate::workflow::shell::End::Exited(s) if s.success() => result.stdout,
                _ => {
                    return Err(err(
                        "external UDF failed, timed out or was cancelled; output withheld",
                    ));
                }
            }
        };
        if response.len() > self.config.max_bytes {
            return Err(err("UDF response exceeds max-bytes"));
        }
        let document: J =
            serde_json::from_slice(&response).map_err(|_| err("UDF returned invalid JSON"))?;
        let rows = document
            .get("rows")
            .and_then(J::as_array)
            .ok_or_else(|| err("UDF response needs a rows array"))?;
        if rows.len() != self.batch.len() {
            return Err(err(
                "UDF output row count differs from input; return one result per row in input order",
            ));
        }
        let mut result = Vec::with_capacity(rows.len());
        for (original, output) in self.batch.iter().zip(rows) {
            let output = output
                .as_array()
                .ok_or_else(|| err("UDF result row must be an array"))?;
            if output.len() != self.types.len() {
                return Err(err("UDF output column count differs from declared outputs"));
            }
            let mut row = original.clone();
            for (v, ty) in output.iter().zip(&self.types) {
                let v = match v {
                    J::Null => Value::Null,
                    J::String(s) => Value::Text(s.clone()),
                    J::Bool(b) => Value::Bool(*b),
                    J::Number(n) => Value::Text(n.to_string()),
                    _ => return Err(err("UDF output values must be scalar or NULL")),
                };
                row.values.push(
                    cast(&v, *ty)
                        .map_err(|_| err("UDF output does not match its declared type"))?,
                );
            }
            result.push(row);
        }
        self.batch.clear();
        self.bytes = 0;
        Ok(result)
    }
}
impl Transform for Udf {
    fn set_control(&mut self, stop: Arc<AtomicBool>, cancel: Option<Arc<AtomicBool>>) {
        self.stop = Some(stop);
        self.cancel = cancel;
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.types.clear();
        self.width = input.len();
        if self.config.transport == "wasm" {
            self.wasm = Some(super::wasm::Wasm::open(&self.config)?);
        }
        if self.config.transport == "native" {
            self.native = Some(super::native::Native::open(&self.config)?);
        }
        self.columns = self
            .config
            .columns
            .iter()
            .map(|c| column(input, c))
            .collect::<Result<_, _>>()?;
        let mut s = input.clone();
        for (name, ty) in &self.config.outputs {
            let ty = crate::definition::parse_type(ty).map_err(err)?;
            self.types.push(ty);
            add(&mut s, name, ty)?;
        }
        Ok(s)
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if let Some(e) = &self.failed {
            return Err(err(e.clone()));
        }
        let result = (|| {
            if row.values.len() != self.width {
                return Err(err("UDF input row width differs from its schema"));
            }
            self.bytes = self.bytes.saturating_add(row_size(&row));
            if self.bytes > self.config.max_bytes {
                return Err(err(
                    "UDF buffered batch exceeds max-bytes; reduce batch-size",
                ));
            }
            self.batch.push(row);
            if self.batch.len() >= self.config.batch_size {
                Ok(Outcome::Many(self.flush()?))
            } else {
                Ok(Outcome::Hold)
            }
        })();
        if let Err(e) = &result {
            self.failed = Some(e.to_string());
        }
        result
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if let Some(e) = &self.failed {
            return Err(err(e.clone()));
        }
        match self.flush() {
            Ok(rows) => {
                if let Some(native) = &mut self.native
                    && let Err(e) = native.close(self.stop.as_deref(), self.cancel.as_deref())
                {
                    self.failed = Some(e.to_string());
                    return Err(e);
                }
                Ok(Box::new(rows.into_iter().map(Ok)))
            }
            Err(e) => {
                self.failed = Some(e.to_string());
                Err(e)
            }
        }
    }
}

/// Bound JSON escaping expansion while serializing, before allocating a full packet.
struct BoundedJson {
    bytes: Vec<u8>,
    limit: usize,
}
impl std::io::Write for BoundedJson {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(data.len()) > self.limit {
            return Err(std::io::Error::other("UDF JSON packet exceeds max-bytes"));
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
