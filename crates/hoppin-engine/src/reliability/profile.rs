use super::*;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Row, Schema, Value};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
#[derive(Debug, Clone, Serialize)]
pub struct ColumnProfile {
    pub column: String,
    pub inferred_type: String,
    pub null_rate: f64,
    pub unique_rate: f64,
    pub anomalies: usize,
    pub primary_key_candidate: bool,
    pub findings: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ProfileReport {
    pub rows_seen: u64,
    pub sampled_rows: usize,
    pub complete: bool,
    pub duplicate_rows: usize,
    pub columns: Vec<ColumnProfile>,
}
pub struct Profiler {
    schema: Schema,
    limit: usize,
    rows: u64,
    sample: Vec<Row>,
    bytes: usize,
}
impl Profiler {
    pub fn new(schema: Schema, limit: usize) -> Self {
        Self {
            schema,
            limit,
            rows: 0,
            sample: vec![],
            bytes: 0,
        }
    }
    pub fn observe(&mut self, row: &Row) {
        self.rows += 1;
        if self.sample.len() < self.limit && self.bytes + row_size(row) <= DEFAULT_MEMORY {
            self.bytes += row_size(row);
            self.sample.push(row.clone());
        }
    }
    pub fn report(&self) -> ProfileReport {
        let n = self.sample.len();
        let mut rows = HashSet::new();
        let mut duplicates = 0;
        for row in &self.sample {
            if !rows.insert(dataset_key(&row.values.iter().collect::<Vec<_>>())) {
                duplicates += 1;
            }
        }
        let columns = self
            .schema
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let values: Vec<_> = self.sample.iter().map(|r| &r.values[i]).collect();
                let nulls = values.iter().filter(|v| v.is_null()).count();
                let nonnull = n - nulls;
                let mut distinct = HashSet::new();
                let mut canonical = HashSet::new();
                let mut findings = BTreeSet::new();
                let mut numeric_values = vec![];
                let mut date_formats = HashSet::new();
                let mut date_count = 0;
                let mut width_full = false;
                let mut width_ascii = false;
                let mut bad = HashSet::new();
                for (k, v) in values.iter().enumerate() {
                    if v.is_null() {
                        continue;
                    }
                    let text = v.to_string();
                    distinct.insert(dataset_key(&[v]));
                    let normal =
                        hoppin_encoding::normalize::normalize_width(text.trim()).to_lowercase();
                    canonical.insert(normal);
                    if text.trim() != text {
                        findings.insert("unnecessary-whitespace".to_string());
                        bad.insert(k);
                    }
                    width_full |= text.chars().any(|c| ('\u{ff01}'..='\u{ff5e}').contains(&c));
                    width_ascii |= text.chars().any(|c| c.is_ascii_alphanumeric());
                    if text.len() > 1
                        && text.starts_with('0')
                        && text.bytes().all(|b| b.is_ascii_digit())
                    {
                        findings.insert("leading-zero-risk".into());
                    }
                    if let Ok(x) = numeric(v) {
                        use rust_decimal::prelude::ToPrimitive;
                        if let Some(x) = x.to_f64() {
                            numeric_values.push((k, x));
                        }
                    }
                    if hoppin_core::date::parse_date(&text).is_some() {
                        date_count += 1;
                        date_formats.insert(if text.contains('/') {
                            "slash"
                        } else if text.contains('年') {
                            "cjk"
                        } else if text.contains('-') {
                            "iso"
                        } else {
                            "compact"
                        });
                    }
                }
                if canonical.len() < distinct.len() {
                    findings.insert("spelling-variants".into());
                }
                if width_full && width_ascii {
                    findings.insert("mixed-width".into());
                }
                if date_formats.len() > 1 {
                    findings.insert("mixed-date-formats".into());
                }
                let nums = numeric_values.len();
                if nums > 0 && nums < nonnull && nums * 2 >= nonnull {
                    findings.insert("numeric-contamination".into());
                    for (k, v) in values.iter().enumerate() {
                        if !v.is_null() && numeric(v).is_err() {
                            bad.insert(k);
                        }
                    }
                }
                numeric_values.sort_by(|a, b| a.1.total_cmp(&b.1));
                let min = numeric_values.first().map(|x| x.1);
                let max = numeric_values.last().map(|x| x.1);
                if nums >= 4 {
                    let q1 = numeric_values[(nums - 1) / 4].1;
                    let q3 = numeric_values[(nums - 1) * 3 / 4].1;
                    let iqr = q3 - q1;
                    if iqr > 0.0 {
                        for &(k, x) in &numeric_values {
                            if x < q1 - 1.5 * iqr || x > q3 + 1.5 * iqr {
                                bad.insert(k);
                                findings.insert("outliers".into());
                            }
                        }
                    }
                }
                let ty = if nonnull == 0 {
                    "unknown".to_string()
                } else if date_count == nonnull {
                    "date".into()
                } else if nums == nonnull {
                    if values
                        .iter()
                        .filter(|v| !v.is_null())
                        .all(|v| v.to_string().parse::<i64>().is_ok())
                    {
                        "integer".into()
                    } else {
                        "decimal".into()
                    }
                } else {
                    f.ty.to_string()
                };
                ColumnProfile {
                    column: f.name.clone(),
                    inferred_type: ty,
                    null_rate: if n == 0 { 0.0 } else { nulls as f64 / n as f64 },
                    unique_rate: if nonnull == 0 {
                        0.0
                    } else {
                        distinct.len() as f64 / nonnull as f64
                    },
                    anomalies: bad.len(),
                    primary_key_candidate: n > 0 && nulls == 0 && distinct.len() == n,
                    findings: findings.into_iter().collect(),
                    min,
                    max,
                }
            })
            .collect();
        ProfileReport {
            rows_seen: self.rows,
            sampled_rows: n,
            complete: self.rows == n as u64,
            duplicate_rows: duplicates,
            columns,
        }
    }
}
pub struct Profile {
    config: ProfileOptions,
    profiler: Option<Profiler>,
}
impl Profile {
    pub fn new(config: ProfileOptions) -> Self {
        Self {
            config,
            profiler: None,
        }
    }
}
impl Transform for Profile {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.profiler = Some(Profiler::new(input.clone(), self.config.sample_size));
        Ok(Schema::new(vec![Field::new("profile", DataType::String)]))
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.profiler.as_mut().unwrap().observe(&row);
        Ok(Outcome::Hold)
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let report = self.profiler.as_ref().unwrap().report();
        Ok(Box::new(std::iter::once(Ok(Row {
            row: 1,
            values: vec![Value::Text(serde_json::to_string(&report).unwrap())],
        }))))
    }
}
