use super::*;
use crate::expr::{self, Expr};
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::Arc;
struct RuleState {
    columns: Vec<usize>,
    condition: Option<Expr>,
    min: Option<Decimal>,
    max: Option<Decimal>,
    value: Decimal,
    seen: HashSet<String>,
}
pub struct Gate {
    config: GateOptions,
    rules: Vec<RuleState>,
    rows: u64,
    buffer: Buffer,
    bytes: usize,
    schema: Schema,
    input_digest: Sha256,
    step: String,
    review: Option<Arc<QualityReview>>,
}
impl Gate {
    pub fn new(config: GateOptions) -> Self {
        let buffer = Buffer::new(config.memory.as_deref());
        Self {
            config,
            rules: vec![],
            rows: 0,
            buffer,
            bytes: 0,
            schema: Schema::default(),
            input_digest: Sha256::new(),
            step: String::new(),
            review: None,
        }
    }
}
impl Transform for Gate {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.rules.clear();
        self.schema = input.clone();
        for r in &self.config.rules {
            let mut condition = r
                .condition
                .as_deref()
                .map(expr::parse)
                .transpose()
                .map_err(err)?;
            if let Some(e) = condition.as_mut() {
                e.resolve(input).map_err(err)?;
            }
            let min = r
                .min
                .as_ref()
                .map(|v| numeric(&Value::Text(v.clone())))
                .transpose()?;
            let max = r
                .max
                .as_ref()
                .map(|v| numeric(&Value::Text(v.clone())))
                .transpose()?;
            if min.zip(max).is_some_and(|(a, b)| a > b) {
                return Err(err("quality gate minimum exceeds maximum"));
            }
            self.rules.push(RuleState {
                columns: r
                    .columns
                    .iter()
                    .map(|c| column(input, c))
                    .collect::<Result<_, _>>()?,
                condition,
                min,
                max,
                value: Decimal::ZERO,
                seen: HashSet::new(),
            });
        }
        let mut s = input.clone();
        add(&mut s, &self.config.report_column, DataType::String)?;
        Ok(s)
    }
    fn set_quality_review(&mut self, step: &str, review: Arc<QualityReview>) {
        self.step = step.into();
        self.review = Some(review);
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.rows += 1;
        if self.review.is_some() {
            let mut encoded = Vec::new();
            crate::spill::encode(&row, &mut encoded);
            self.input_digest
                .update((encoded.len() as u64).to_le_bytes());
            self.input_digest.update(encoded);
        }
        for (def, state) in self.config.rules.iter().zip(&mut self.rules) {
            let increment = match def.metric.as_str() {
                "row-count" => Decimal::ONE,
                "null-rate" => Decimal::from(u8::from(
                    state.columns.iter().any(|&i| row.values[i].is_null()),
                )),
                "duplicate-count" => {
                    let key = dataset_key(
                        &state
                            .columns
                            .iter()
                            .map(|&i| &row.values[i])
                            .collect::<Vec<_>>(),
                    );
                    let size = key.len() + 64;
                    let duplicate = !state.seen.insert(key);
                    if !duplicate {
                        self.bytes += size;
                        if self.bytes > self.buffer.budget {
                            return Err(err("quality-gate distinct-key state exceeds memory"));
                        }
                    }
                    Decimal::from(u8::from(duplicate))
                }
                "failure-rate" => Decimal::from(u8::from(
                    !state
                        .condition
                        .as_ref()
                        .unwrap()
                        .eval(&row.values)
                        .map_err(err)?,
                )),
                "sum" => {
                    let v = &row.values[state.columns[0]];
                    if v.is_null() {
                        Decimal::ZERO
                    } else {
                        numeric(v)?
                    }
                }
                _ => unreachable!(),
            };
            state.value = crate::expr::exact_add(state.value, increment)
                .ok_or_else(|| err("quality-gate decimal sum overflow"))?;
        }
        self.buffer.push(row)?;
        Ok(Outcome::Hold)
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let mut reports = Vec::new();
        let mut holds = Vec::new();
        let mut failure = None;
        for (def, state) in self.config.rules.iter().zip(&self.rules) {
            let value = if def.metric.ends_with("rate") && self.rows > 0 {
                state.value / Decimal::from(self.rows)
            } else {
                state.value
            };
            let failed =
                state.min.is_some_and(|x| value < x) || state.max.is_some_and(|x| value > x);
            if failed && def.action == Action::Error && failure.is_none() {
                failure = Some(format!(
                    "quality-gate {}: {} = {value}; quality threshold exceeded; output withheld",
                    def.name, def.metric
                ));
            }
            if failed && def.action == Action::Hold {
                holds.push(ReviewRule {
                    name: def.name.clone(),
                    metric: def.metric.clone(),
                    value: value.to_string(),
                    min: def.min.clone(),
                    max: def.max.clone(),
                });
            }
            let mut report = serde_json::json!({"name":def.name,"metric":def.metric,"value":value.to_string(),"status":if failed {if def.action==Action::Hold {"held"}else{"warning"}}else{"pass"}});
            if let Some(version) = &self.config.rules_version {
                report["rules_version"] = version.clone().into();
            }
            if let Some(digest) = &self.config.rules_sha256 {
                report["rules_sha256"] = digest.clone().into();
            }
            reports.push(report);
        }
        if let Some(failure) = failure {
            return Err(err(failure));
        }
        if !holds.is_empty() {
            let approved = match &self.review {
                Some(review) => review
                    .request(
                        &self.step,
                        self.rows,
                        &self.schema,
                        &self.config,
                        &self.input_digest.clone().finalize(),
                        holds,
                    )
                    .map_err(err)?,
                None => false,
            };
            if !approved {
                return Err(err("quality-gate: approval required; output withheld"));
            }
            for report in &mut reports {
                if report["status"] == "held" {
                    report["status"] = "approved".into();
                }
            }
        }
        let text = serde_json::to_string(&reports).unwrap();
        Ok(Box::new(self.buffer.take().map(move |r| {
            r.map(|mut r| {
                r.values.push(Value::Text(text.clone()));
                r
            })
        })))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/gate_boundary_tests.rs"]
mod boundary_tests;
