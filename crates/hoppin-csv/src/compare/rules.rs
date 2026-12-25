//! When two values count as the same.

use super::*;

pub(super) struct Rules {
    pub(super) numeric: Vec<bool>,
    pub(super) ignored: Vec<bool>,
    pub(super) required: Vec<bool>,
    pub(super) tokens: Vec<[Option<String>; 2]>,
    pub(super) has_nulls: bool,
    pub(super) strict_numeric: bool,
    pub(super) nulls: Vec<[u64; 2]>,
}

impl Rules {
    pub(super) fn new(
        headers: &csv::StringRecord,
        options: &Options<'_>,
        policy: &ComparePolicy,
    ) -> Result<Self, String> {
        let mut numeric = vec![false; headers.len()];
        for name in options.numeric {
            let matches = headers
                .iter()
                .enumerate()
                .filter(|(_, header)| header == name)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let [index] = matches.as_slice() else {
                return Err(format!("numeric column {name:?} must occur exactly once"));
            };
            numeric[*index] = true;
        }
        let mut tokens = vec![
            [
                options.null_token.map(str::to_string),
                options.null_token.map(str::to_string)
            ];
            headers.len()
        ];
        let mut configured = std::collections::BTreeSet::new();
        for rule in &policy.column_nulls {
            if !configured.insert(&rule.column) {
                return Err(format!(
                    "NULL rule for column {:?} is repeated",
                    rule.column
                ));
            }
            let matches = headers
                .iter()
                .enumerate()
                .filter(|(_, name)| *name == rule.column)
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let [index] = matches.as_slice() else {
                return Err(format!(
                    "NULL column {:?} must occur exactly once",
                    rule.column
                ));
            };
            tokens[*index] = [rule.before.clone(), rule.after.clone()];
        }
        let column_flags = |names: &[String], kind: &str| -> Result<Vec<bool>, String> {
            let mut flags = vec![false; headers.len()];
            for name in names {
                let matches = headers
                    .iter()
                    .enumerate()
                    .filter(|(_, header)| *header == name)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                let [index] = matches.as_slice() else {
                    return Err(format!("{kind} column {name:?} must occur exactly once"));
                };
                if flags[*index] {
                    return Err(format!("{kind} column {name:?} is repeated"));
                }
                flags[*index] = true;
            }
            Ok(flags)
        };
        let ignored = column_flags(&policy.ignored_columns, "ignored")?;
        let required = column_flags(&policy.required_columns, "required")?;
        if numeric.iter().zip(&ignored).any(|(n, i)| *n && *i) {
            return Err("a numeric column cannot also be ignored".into());
        }
        Ok(Self {
            numeric,
            ignored,
            required,
            has_nulls: options.null_token.is_some() || !policy.column_nulls.is_empty(),
            tokens,
            strict_numeric: policy.strict_numeric,
            nulls: vec![[0; 2]; headers.len()],
        })
    }

    pub(super) fn validate(
        &self,
        path: &Path,
        number: u64,
        side: usize,
        row: &csv::StringRecord,
    ) -> Result<(), String> {
        for (i, value) in row.iter().enumerate() {
            if self.required[i] && (value.is_empty() || self.is_null(side, i, value)) {
                return Err(format!(
                    "{}: required value is empty or NULL in column {} on data row {number}",
                    path.display(),
                    i + 1
                ));
            }
        }
        if self.strict_numeric {
            for (i, (is_numeric, value)) in self.numeric.iter().zip(row).enumerate() {
                if *is_numeric
                    && !self.is_null(side, i, value)
                    && hoppin_core::number::parse_number(value).is_none()
                {
                    return Err(format!(
                        "{}: invalid numeric value in column {} on data row {number}",
                        path.display(),
                        i + 1
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn is_null(&self, side: usize, column: usize, value: &str) -> bool {
        self.tokens[column][side].as_deref() == Some(value)
    }

    pub(super) fn count(&mut self, side: usize, row: &csv::StringRecord) {
        for (i, value) in row.iter().enumerate() {
            if self.is_null(side, i, value) {
                self.nulls[i][side] += 1;
            }
        }
    }

    pub(super) fn equal(&self, column: usize, x: &str, y: &str) -> bool {
        if self.ignored[column] {
            return true;
        }
        let a_null = self.is_null(0, column, x);
        let b_null = self.is_null(1, column, y);
        if a_null || b_null {
            return a_null && b_null;
        }
        if x == y {
            return true;
        }
        if !self.numeric[column] {
            return false;
        }
        let normalize = |value: &str| {
            let mut n = hoppin_core::number::parse_number(value)?;
            if n.contains('.') {
                n.truncate(n.trim_end_matches('0').trim_end_matches('.').len());
            }
            if n == "-0" {
                n = "0".into();
            }
            Some(n)
        };
        matches!((normalize(x), normalize(y)), (Some(a), Some(b)) if a == b)
    }

    pub(super) fn finish(self, report: &mut Report, headers: &csv::StringRecord) {
        if self.has_nulls {
            report.null_counts = headers
                .iter()
                .zip(self.nulls)
                .map(|(name, [before, after])| {
                    serde_json::json!({
                        "column": name, "before": before, "after": after,
                        "delta": i64::try_from(i128::from(after) - i128::from(before)).ok(),
                    })
                })
                .collect();
        }
    }
}
