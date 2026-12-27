use super::*;
use crate::expr::{self, Expr};
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use rust_decimal::Decimal;
use std::collections::HashSet;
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
        }
    }
}
impl Transform for Gate {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.rules.clear();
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
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.rows += 1;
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
        let mut reports = vec![];
        for (def, state) in self.config.rules.iter().zip(&self.rules) {
            let value = if def.metric.ends_with("rate") {
                if self.rows == 0 {
                    Decimal::ZERO
                } else {
                    state.value / Decimal::from(self.rows)
                }
            } else {
                state.value
            };
            let failed =
                state.min.is_some_and(|x| value < x) || state.max.is_some_and(|x| value > x);
            if failed && def.action != Action::Warn {
                return Err(err(format!(
                    "quality-gate {}: {} = {value}; {}",
                    def.name,
                    def.metric,
                    if def.action == Action::Hold {
                        "approval required; output withheld"
                    } else {
                        "quality threshold exceeded; output withheld"
                    }
                )));
            }
            reports.push(serde_json::json!({"name":def.name,"metric":def.metric,"value":value.to_string(),"status":if failed {"warning"}else{"pass"}}));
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
