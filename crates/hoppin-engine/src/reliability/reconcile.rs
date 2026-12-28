use super::*;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Row, Schema, Value};
use rust_decimal::Decimal;
use std::collections::HashSet;
struct Metric {
    name: String,
    op: String,
    columns: Vec<usize>,
    value: Decimal,
    seen: HashSet<String>,
}
impl Metric {
    fn new(name: &str, schema: &Schema) -> Result<Self, DataError> {
        let (op, cols) = name.split_once(':').unwrap_or((name, ""));
        if ![
            "count",
            "sum",
            "null-count",
            "distinct-count",
            "duplicate-count",
        ]
        .contains(&op)
        {
            return Err(err(format!("unknown reconciliation metric {name}")));
        }
        let columns = if cols.is_empty() {
            vec![]
        } else {
            cols.split(',')
                .map(|c| column(schema, c))
                .collect::<Result<_, _>>()?
        };
        if (op == "count" && !columns.is_empty())
            || (op != "count" && columns.is_empty())
            || (op == "sum" && columns.len() != 1)
        {
            return Err(err(format!("invalid reconciliation metric {name}")));
        }
        Ok(Self {
            name: name.into(),
            op: op.into(),
            columns,
            value: Decimal::ZERO,
            seen: HashSet::new(),
        })
    }
    fn observe(&mut self, row: &Row, bytes: &mut usize, budget: usize) -> Result<(), DataError> {
        let value = match self.op.as_str() {
            "count" => Decimal::ONE,
            "sum" => {
                let v = &row.values[self.columns[0]];
                if v.is_null() {
                    Decimal::ZERO
                } else {
                    numeric(v)?
                }
            }
            "null-count" => Decimal::from(u8::from(
                self.columns.iter().any(|&i| row.values[i].is_null()),
            )),
            _ => {
                let key = dataset_key(
                    &self
                        .columns
                        .iter()
                        .map(|&i| &row.values[i])
                        .collect::<Vec<_>>(),
                );
                let size = key.len() + 64;
                let new = self.seen.insert(key);
                if new {
                    *bytes += size;
                    if *bytes > budget {
                        return Err(err("reconciliation distinct-key state exceeds memory"));
                    }
                }
                Decimal::from(u8::from(if self.op == "distinct-count" {
                    new
                } else {
                    !new
                }))
            }
        };
        self.value = crate::expr::exact_add(self.value, value)
            .ok_or_else(|| err("reconciliation decimal overflow"))?;
        Ok(())
    }
}
pub struct Reconcile {
    config: ReconcileOptions,
    left: Vec<Metric>,
    right: Vec<Metric>,
    second: Option<Schema>,
    bytes: usize,
    budget: usize,
    absolute: Vec<Decimal>,
    relative: Vec<Decimal>,
    excluded: Vec<Decimal>,
}
impl Reconcile {
    pub fn new(config: ReconcileOptions) -> Self {
        let budget = config
            .memory
            .as_deref()
            .map(|s| crate::spill::parse_memory(s).expect("validated memory"))
            .unwrap_or(DEFAULT_MEMORY);
        Self {
            config,
            left: vec![],
            right: vec![],
            second: None,
            bytes: 0,
            budget,
            absolute: vec![],
            relative: vec![],
            excluded: vec![],
        }
    }
}
impl Transform for Reconcile {
    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.second = Some(schema.clone());
        Ok(())
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let second = self
            .second
            .as_ref()
            .ok_or_else(|| err("reconcile needs a second input"))?;
        self.left = self
            .config
            .metrics
            .iter()
            .map(|m| Metric::new(m, input))
            .collect::<Result<_, _>>()?;
        self.right = self
            .config
            .metrics
            .iter()
            .map(|m| Metric::new(m, second))
            .collect::<Result<_, _>>()?;
        self.absolute.clear();
        self.relative.clear();
        self.excluded.clear();
        for m in &self.config.metrics {
            let abs = self
                .config
                .tolerance
                .get(m)
                .map(|v| numeric(&Value::Text(v.clone())))
                .transpose()?
                .unwrap_or(Decimal::ZERO);
            let rel = self
                .config
                .relative_tolerance
                .get(m)
                .map(|v| numeric(&Value::Text(v.clone())))
                .transpose()?
                .unwrap_or(Decimal::ZERO);
            if abs < Decimal::ZERO || rel < Decimal::ZERO {
                return Err(err("reconciliation tolerances must be nonnegative"));
            }
            let excluded = self
                .config
                .excluded
                .get(m)
                .map(|v| numeric(&Value::Text(v.clone())))
                .transpose()?
                .unwrap_or_else(|| {
                    if m == "count" {
                        Decimal::from(self.config.excluded_rows)
                    } else {
                        Decimal::ZERO
                    }
                });
            if !m.starts_with("sum:") && (excluded < Decimal::ZERO || !excluded.fract().is_zero()) {
                return Err(err(
                    "excluded count/cardinality metrics must be nonnegative integers",
                ));
            }
            self.excluded.push(excluded);
            self.absolute.push(abs);
            self.relative.push(rel);
        }
        Ok(Schema::new(
            [
                "metric",
                "input",
                "output",
                "difference",
                "tolerance",
                "status",
                "exclusion_reason",
                "expected",
                "excluded",
            ]
            .iter()
            .map(|s| Field::new(*s, DataType::String))
            .collect(),
        ))
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        for m in &mut self.left {
            m.observe(&row, &mut self.bytes, self.budget)?;
        }
        Ok(Outcome::Hold)
    }
    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        for m in &mut self.right {
            m.observe(&row, &mut self.bytes, self.budget)?;
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let mut rows = vec![];
        let mut failures = Vec::new();
        for (i, (a, b)) in self.left.iter().zip(&self.right).enumerate() {
            let excluded = self.excluded[i];
            let expected = crate::expr::exact_add(a.value, -excluded)
                .ok_or_else(|| err("exclusion adjustment overflow"))?;
            if expected < Decimal::ZERO && a.op != "sum" {
                return Err(err("excluded adjustment exceeds input metric"));
            }
            let diff = crate::expr::exact_add(b.value, -expected)
                .ok_or_else(|| err("reconciliation difference overflow"))?;
            let tol = self.absolute[i].max(
                crate::expr::exact_mul(expected.abs(), self.relative[i])
                    .ok_or_else(|| err("reconciliation tolerance overflow"))?,
            );
            let failed = diff.abs() > tol;
            if failed {
                failures.push(format!("{}: input {}, excluded {excluded}, expected {expected}, output {}, difference {diff}, tolerance {tol}",a.name,a.value,b.value));
            }
            rows.push(Row {
                row: i as u64 + 1,
                values: vec![
                    a.name.clone(),
                    a.value.to_string(),
                    b.value.to_string(),
                    diff.to_string(),
                    tol.to_string(),
                    if failed {
                        "warning".into()
                    } else {
                        "pass".into()
                    },
                    self.config.exclusion_reason.clone().unwrap_or_default(),
                    expected.to_string(),
                    excluded.to_string(),
                ]
                .into_iter()
                .map(Value::Text)
                .collect(),
            });
        }
        if !failures.is_empty() && self.config.action != Action::Warn {
            return Err(err(format!(
                "reconcile {}; {}",
                failures.join("; "),
                if self.config.action == Action::Hold {
                    "approval required; output withheld"
                } else {
                    "output withheld"
                }
            )));
        }
        Ok(Box::new(rows.into_iter().map(Ok)))
    }
}
