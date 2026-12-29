use super::*;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Field, Row, Schema, Value};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
#[derive(Debug, Clone, Serialize)]
pub struct Frequency {
    pub value: String,
    pub count: usize,
    pub truncated: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct HistogramBin {
    pub lower: f64,
    pub upper: f64,
    pub count: usize,
}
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
    pub q1: Option<f64>,
    pub median: Option<f64>,
    pub q3: Option<f64>,
    pub mean: Option<f64>,
    pub stddev: Option<f64>,
    pub numeric_count: usize,
    pub null_count: usize,
    pub distinct_count: usize,
    pub histogram: Vec<HistogramBin>,
    pub top_values: Vec<Frequency>,
    pub other_count: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct ProfileReport {
    pub rows_seen: u64,
    pub sampled_rows: usize,
    pub complete: bool,
    pub duplicate_rows: usize,
    pub columns: Vec<ColumnProfile>,
    pub sampling: Sampling,
    pub seed: String,
    pub memory_limited: bool,
    pub sample_limit: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
}
pub struct Profiler {
    schema: Schema,
    limit: usize,
    rows: u64,
    sample: Vec<Row>,
    bytes: usize,
    sampling: Sampling,
    seed: u64,
    random: u64,
    memory_limited: bool,
    memory_limit: usize,
}
impl Profiler {
    pub fn new(schema: Schema, limit: usize) -> Self {
        Self::with_sampling(schema, limit, Sampling::First, sample_seed())
    }
    pub fn with_sampling(schema: Schema, limit: usize, sampling: Sampling, seed: u64) -> Self {
        Self {
            schema,
            limit,
            rows: 0,
            sample: vec![],
            bytes: 0,
            sampling,
            seed,
            random: seed,
            memory_limited: false,
            memory_limit: DEFAULT_MEMORY,
        }
    }
    // SplitMix64 with rejection sampling; deterministic sampling, not a security RNG.
    fn index(&mut self, bound: u64) -> u64 {
        let threshold = bound.wrapping_neg() % bound;
        loop {
            self.random = self.random.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = self.random;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            z ^= z >> 31;
            if z >= threshold {
                return z % bound;
            }
        }
    }
    pub fn observe(&mut self, row: &Row) {
        self.rows = self.rows.saturating_add(1);
        let size = row_size(row);
        let slot = if self.sample.len() < self.limit {
            self.sample.len()
        } else if self.sampling == Sampling::Reservoir {
            usize::try_from(self.index(self.rows)).unwrap_or(usize::MAX)
        } else {
            return;
        };
        if slot >= self.limit {
            return;
        }
        let old = self.sample.get(slot).map(row_size).unwrap_or(0);
        let bytes = self.bytes.saturating_sub(old).saturating_add(size);
        if bytes > self.memory_limit {
            self.memory_limited = true;
            return;
        }
        self.bytes = bytes;
        if slot == self.sample.len() {
            self.sample.push(row.clone());
        } else {
            self.sample[slot] = row.clone();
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
                let mut distinct: HashMap<String, (String, usize, bool)> = HashMap::new();
                let mut canonical = HashSet::new();
                let mut findings = BTreeSet::new();
                let mut numeric_values = vec![];
                let mut date_formats = HashSet::new();
                let mut date_count = 0;
                let mut timestamp_count = 0;
                let mut boolean_count = 0;
                let mut width_full = false;
                let mut width_ascii = false;
                let mut bad = HashSet::new();
                for (k, v) in values.iter().enumerate() {
                    if v.is_null() {
                        continue;
                    }
                    let text = v.to_string();
                    let frequency = distinct.entry(dataset_key(&[v])).or_insert_with(|| {
                        (
                            text.chars().take(128).collect(),
                            0,
                            text.chars().count() > 128,
                        )
                    });
                    frequency.1 += 1;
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
                    if hoppin_core::date::parse_timestamp(text.trim()).is_some() {
                        timestamp_count += 1;
                    }
                    if ["true", "false", "y", "n"]
                        .contains(&text.trim().to_ascii_lowercase().as_str())
                    {
                        boolean_count += 1;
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
                let (q1, median, q3, mean, stddev, histogram) = distribution(&numeric_values);
                let mut top = distinct.iter().collect::<Vec<_>>();
                top.sort_by(|a, b| b.1.1.cmp(&a.1.1).then(a.0.cmp(b.0)));
                top.truncate(10);
                let other_count = nonnull - top.iter().map(|(_, v)| v.1).sum::<usize>();
                let top_values = top
                    .into_iter()
                    .map(|(_, (value, count, truncated))| Frequency {
                        value: value.clone(),
                        count: *count,
                        truncated: *truncated,
                    })
                    .collect();
                let ty = if nonnull == 0 {
                    "unknown".to_string()
                } else if timestamp_count == nonnull {
                    "timestamp".into()
                } else if boolean_count == nonnull {
                    "boolean".into()
                } else if date_count == nonnull {
                    "date".into()
                } else if nums == nonnull && !findings.contains("leading-zero-risk") {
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
                    q1,
                    median,
                    q3,
                    mean,
                    stddev,
                    histogram,
                    top_values,
                    other_count,
                    numeric_count: nums,
                    null_count: nulls,
                    distinct_count: distinct.len(),
                }
            })
            .collect();
        ProfileReport {
            rows_seen: self.rows,
            sampled_rows: n,
            complete: self.rows == n as u64,
            duplicate_rows: duplicates,
            columns,
            sampling: self.sampling,
            seed: self.seed.to_string(),
            dataset: None,
            memory_limited: self.memory_limited,
            sample_limit: self.limit,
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
        self.profiler = Some(Profiler::with_sampling(
            input.clone(),
            self.config.sample_size,
            self.config.sampling,
            self.config.seed,
        ));
        Ok(Schema::new(vec![Field::new("profile", DataType::String)]))
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.profiler.as_mut().unwrap().observe(&row);
        Ok(Outcome::Hold)
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let mut report = self.profiler.as_ref().unwrap().report();
        report.dataset = self.config.dataset.clone();
        Ok(Box::new(std::iter::once(Ok(Row {
            row: 1,
            values: vec![Value::Text(serde_json::to_string(&report).unwrap())],
        }))))
    }
}

// All numeric distribution values are approximate f64 display statistics.
// Nearest lower sample order statistics match the outlier rule above.
type Distribution = (
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Vec<HistogramBin>,
);
fn distribution(values: &[(usize, f64)]) -> Distribution {
    let n = values.len();
    if n == 0 {
        return (None, None, None, None, None, vec![]);
    }
    let min = values[0].1;
    let max = values[n - 1].1;
    let mut mean = 0.0;
    let mut m2 = 0.0;
    for (i, (_, x)) in values.iter().enumerate() {
        let delta = x - mean;
        mean += delta / (i + 1) as f64;
        m2 += delta * (x - mean);
    }
    let bins = if min == max { 1 } else { 10 };
    let mut histogram = (0..bins)
        .map(|i| HistogramBin {
            lower: min + (max - min) * i as f64 / bins as f64,
            upper: if i + 1 == bins {
                max
            } else {
                min + (max - min) * (i + 1) as f64 / bins as f64
            },
            count: 0,
        })
        .collect::<Vec<_>>();
    for (_, x) in values {
        let i = if bins == 1 {
            0
        } else {
            (((x - min) / (max - min) * bins as f64) as usize).min(bins - 1)
        };
        histogram[i].count += 1;
    }
    (
        Some(values[(n - 1) / 4].1),
        Some(if n.is_multiple_of(2) {
            (values[n / 2 - 1].1 + values[n / 2].1) / 2.0
        } else {
            values[n / 2].1
        }),
        Some(values[(n - 1) * 3 / 4].1),
        Some(mean),
        Some((m2 / n as f64).max(0.0).sqrt()),
        histogram,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_limit_is_reported_without_claiming_complete_or_uniform_data() {
        for sampling in [Sampling::First, Sampling::Reservoir] {
            let schema = Schema::new(vec![Field::new("x", DataType::String)]);
            let mut profiler = Profiler::with_sampling(schema, 2, sampling, 42);
            let row = Row {
                row: 1,
                values: vec![Value::Text("small".into())],
            };
            profiler.memory_limit = row_size(&row);
            profiler.observe(&row);
            profiler.observe(&row);
            let report = profiler.report();
            assert!(report.memory_limited);
            assert!(!report.complete);
            assert_eq!(report.sampled_rows, 1);
            assert_eq!(report.rows_seen, 2);
        }
    }
}
