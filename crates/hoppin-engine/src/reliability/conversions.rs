use super::*;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
fn unit(s: &str) -> Option<(&'static str, Decimal, Decimal)> {
    let d = |s: &str| s.parse::<Decimal>().unwrap();
    Some(match s {
        "m" => ("length", d("1"), d("0")),
        "cm" => ("length", d("0.01"), d("0")),
        "mm" => ("length", d("0.001"), d("0")),
        "km" => ("length", d("1000"), d("0")),
        "in" => ("length", d("0.0254"), d("0")),
        "ft" => ("length", d("0.3048"), d("0")),
        "kg" => ("mass", d("1"), d("0")),
        "g" => ("mass", d("0.001"), d("0")),
        "mg" => ("mass", d("0.000001"), d("0")),
        "lb" => ("mass", d("0.45359237"), d("0")),
        "s" => ("time", d("1"), d("0")),
        "min" => ("time", d("60"), d("0")),
        "h" => ("time", d("3600"), d("0")),
        "L" => ("volume", d("1"), d("0")),
        "mL" => ("volume", d("0.001"), d("0")),
        "m3" => ("volume", d("1000"), d("0")),
        "K" => ("temperature", d("1"), d("0")),
        "C" => ("temperature", d("1"), d("273.15")),
        _ => return None,
    })
}
pub struct Units {
    config: UnitOptions,
    index: usize,
    from: (Decimal, Decimal),
    to: (Decimal, Decimal),
}
impl Units {
    pub fn new(config: UnitOptions) -> Self {
        Self {
            config,
            index: 0,
            from: (Decimal::ONE, Decimal::ZERO),
            to: (Decimal::ONE, Decimal::ZERO),
        }
    }
}
impl Transform for Units {
    fn output_schema(&mut self, s: &Schema) -> Result<Schema, DataError> {
        self.index = column(s, &self.config.column)?;
        if let Some(f) = &self.config.factor {
            self.from = (
                numeric(&Value::Text(f.clone()))?,
                self.config
                    .offset
                    .as_ref()
                    .map(|v| numeric(&Value::Text(v.clone())))
                    .transpose()?
                    .unwrap_or(Decimal::ZERO),
            );
        } else {
            if self.config.offset.is_some() {
                return Err(err("custom offset requires factor"));
            }
            let a = unit(&self.config.from)
                .ok_or_else(|| err("unknown source unit; supply factor for a custom conversion"))?;
            let b = unit(&self.config.to).ok_or_else(|| {
                err("unknown destination unit; supply factor for a custom conversion")
            })?;
            if a.0 != b.0 {
                return Err(err("unit dimensions differ"));
            }
            self.from = (a.1, a.2);
            self.to = (b.1, b.2);
        }
        let mut s = s.clone();
        add(
            &mut s,
            &self.config.into,
            DataType::Decimal {
                precision: 38,
                scale: 18,
            },
        )?;
        Ok(s)
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let v = &row.values[self.index];
        let value = if v.is_null() {
            Value::Null
        } else {
            let n = crate::expr::exact_mul(numeric(v)?, self.from.0)
                .and_then(|x| crate::expr::exact_add(x, self.from.1))
                .and_then(|x| crate::expr::exact_add(x, -self.to.1))
                .and_then(|x| x.checked_div(self.to.0))
                .ok_or_else(|| err("unit conversion decimal overflow"))?;
            Value::Decimal(n.normalize().to_string())
        };
        row.values.push(value);
        Ok(Outcome::Keep(row))
    }
}
pub struct Hierarchy {
    config: HierarchyOptions,
    id: usize,
    parent: usize,
    rows: Vec<Row>,
    lookup: HashMap<String, usize>,
    bytes: usize,
    budget: usize,
}
impl Hierarchy {
    pub fn new(config: HierarchyOptions) -> Self {
        let budget = config
            .memory
            .as_deref()
            .map(|s| crate::spill::parse_memory(s).expect("validated memory"))
            .unwrap_or(DEFAULT_MEMORY);
        Self {
            config,
            id: 0,
            parent: 0,
            rows: vec![],
            lookup: HashMap::new(),
            bytes: 0,
            budget,
        }
    }
}
impl Transform for Hierarchy {
    fn output_schema(&mut self, s: &Schema) -> Result<Schema, DataError> {
        self.id = column(s, &self.config.id)?;
        self.parent = column(s, &self.config.parent)?;
        if s.fields[self.id].ty != s.fields[self.parent].ty {
            return Err(err("hierarchy id and parent types differ"));
        }
        let mut s = s.clone();
        add(&mut s, "hierarchy_path", DataType::String)?;
        add(&mut s, "hierarchy_depth", DataType::Integer)?;
        Ok(s)
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if row.values[self.id].is_null() {
            return Err(err("hierarchy id cannot be NULL"));
        }
        let key = dataset_key(&[&row.values[self.id]]);
        if self.lookup.contains_key(&key) {
            return Err(err("hierarchy contains duplicate ids"));
        }
        self.bytes += row_size(&row) + key.len() + 64;
        if self.bytes > self.budget {
            return Err(err("hierarchy index exceeds memory"));
        }
        self.lookup.insert(key, self.rows.len());
        self.rows.push(row);
        Ok(Outcome::Hold)
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        // Validate every path before releasing the first output row.
        let mut paths = Vec::with_capacity(self.rows.len());
        let mut path_bytes = 0usize;
        for i in 0..self.rows.len() {
            let mut path = vec![];
            let mut seen = HashSet::new();
            let mut next = Some(i);
            while let Some(at) = next {
                if !seen.insert(at) {
                    return Err(err("hierarchy cycle detected"));
                }
                if path.len() >= self.config.max_depth {
                    return Err(err("hierarchy max-depth exceeded"));
                }
                let r = &self.rows[at];
                path.push(r.values[self.id].to_string());
                next = if r.values[self.parent].is_null() {
                    None
                } else {
                    Some(
                        *self
                            .lookup
                            .get(&dataset_key(&[&r.values[self.parent]]))
                            .ok_or_else(|| err("hierarchy parent does not exist"))?,
                    )
                };
            }
            path.reverse();
            path_bytes += path.iter().map(|s| s.len() + 32).sum::<usize>();
            if self.bytes.saturating_add(path_bytes) > self.budget {
                return Err(err("hierarchy paths exceed memory"));
            }
            paths.push(path);
        }
        let rows = std::mem::take(&mut self.rows);
        Ok(Box::new(rows.into_iter().zip(paths).map(|(mut r, p)| {
            r.values
                .push(Value::Text(serde_json::to_string(&p).unwrap()));
            r.values.push(Value::Int(p.len() as i64 - 1));
            Ok(r)
        })))
    }
}
