//! Comparing by key two files already sorted on it.

use super::*;

/// Compare inputs already sorted by the exact UTF-8 values of their key
/// columns, using bounded memory and no temporary index. Each input is fully
/// checked for strict key order, duplicate keys, and empty key components.
pub fn compare_keyed_sorted(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
) -> Result<Report, String> {
    compare_keyed_sorted_with_options(before, after, delimiter, keys, &Options::default())
}

/// Compare sorted keys with the same numeric and NULL rules as indexed comparison.
pub fn compare_keyed_sorted_with_options(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
) -> Result<Report, String> {
    compare_keyed_sorted_with_options_validated(before, after, delimiter, keys, options, false)
}

pub fn compare_keyed_sorted_with_options_validated(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    strict_numeric: bool,
) -> Result<Report, String> {
    compare_keyed_sorted_with_options_policy(
        before,
        after,
        delimiter,
        keys,
        options,
        &ComparePolicy {
            strict_numeric,
            ..Default::default()
        },
    )
}

pub fn compare_keyed_sorted_with_options_policy(
    before: &Path,
    after: &Path,
    delimiter: u8,
    keys: &[String],
    options: &Options<'_>,
    policy: &ComparePolicy,
) -> Result<Report, String> {
    let mut a = reader(before, delimiter, policy.before_encoding)?;
    let mut b = reader(after, delimiter, policy.after_encoding)?;
    let headers = a
        .headers()
        .map_err(|e| format!("{}: {e}", before.display()))?
        .clone();
    let other = b
        .headers()
        .map_err(|e| format!("{}: {e}", after.display()))?
        .clone();
    if headers.is_empty() || other.is_empty() {
        return Err("both CSV files need a header row".into());
    }
    if headers != other {
        return compare_with_options_policy(before, after, delimiter, options, policy);
    }
    let indices = key_indices(&headers, keys)?;
    let mut rules = Rules::new(&headers, options, policy)?;
    if indices.iter().any(|&i| rules.ignored[i]) {
        return Err("a key column cannot also be ignored".into());
    }
    let mut left = SortedReader::new(
        a,
        before,
        &indices,
        indices
            .iter()
            .map(|&i| rules.tokens[i][0].clone())
            .collect(),
    );
    let mut right = SortedReader::new(
        b,
        after,
        &indices,
        indices
            .iter()
            .map(|&i| rules.tokens[i][1].clone())
            .collect(),
    );
    let mut report = Report::new();
    report.ignored_columns.clone_from(&policy.ignored_columns);
    let mut x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
    let mut y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
    while x.is_some() || y.is_some() {
        let ordering = match (&x, &y) {
            (Some(a), Some(b)) => a.0.cmp(&b.0),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => break,
        };
        match ordering {
            std::cmp::Ordering::Less => {
                let (key, _, _) = x.as_ref().expect("left row");
                report.missing_after += 1;
                report.difference(|| missing("missing_after", key));
                x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
            }
            std::cmp::Ordering::Greater => {
                let (key, _, _) = y.as_ref().expect("right row");
                report.missing_before += 1;
                report.difference(|| missing("missing_before", key));
                y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
            }
            std::cmp::Ordering::Equal => {
                let (key, a, left_duplicate) = x.as_ref().expect("left row");
                let (_, b, right_duplicate) = y.as_ref().expect("right row");
                if !left_duplicate && !right_duplicate {
                    report.compared_rows += 1;
                    for (i, (before, after)) in a.iter().zip(b.iter()).enumerate() {
                        if !rules.equal(i, before, after) {
                            report.difference(|| {
                            let (column, ct) = shown(headers.get(i).unwrap_or(""));
                            let (before, bt) = shown(before);
                            let (after, at) = shown(after);
                            serde_json::json!({"kind":"value", "key":key.iter().map(|v| shown(v).0).collect::<Vec<_>>(), "key_truncated":key.iter().map(|v| shown(v).1).collect::<Vec<_>>(), "column":i+1, "column_name":column, "column_name_truncated":ct, "before":before, "after":after, "before_truncated":bt, "after_truncated":at})
                        });
                        }
                    }
                }
                x = left.next_group(&mut rules, &mut report, 0, options.report_duplicates)?;
                y = right.next_group(&mut rules, &mut report, 1, options.report_duplicates)?;
            }
        }
    }
    rules.finish(&mut report, &headers);
    Ok(report)
}

pub(super) fn missing(kind: &str, key: &[String]) -> serde_json::Value {
    serde_json::json!({"kind":kind, "key":key.iter().map(|v| shown(v).0).collect::<Vec<_>>(), "key_truncated":key.iter().map(|v| shown(v).1).collect::<Vec<_>>()})
}

pub(super) struct SortedReader<'a> {
    pub(super) reader: CsvReader,
    pub(super) path: &'a Path,
    pub(super) indices: &'a [usize],
    pub(super) null_tokens: Vec<Option<String>>,
    pub(super) previous: Option<Vec<String>>,
    pub(super) number: u64,
    pub(super) pending: Option<(Vec<String>, csv::StringRecord, u64)>,
}

impl<'a> SortedReader<'a> {
    pub(super) fn new(
        reader: CsvReader,
        path: &'a Path,
        indices: &'a [usize],
        null_tokens: Vec<Option<String>>,
    ) -> Self {
        Self {
            reader,
            path,
            indices,
            null_tokens,
            previous: None,
            number: 0,
            pending: None,
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<(Vec<String>, csv::StringRecord, u64)>, String> {
        let mut record = csv::StringRecord::new();
        if !self
            .reader
            .read_record(&mut record)
            .map_err(|e| format!("{}: {e}", self.path.display()))?
        {
            return Ok(None);
        }
        self.number += 1;
        let key: Vec<String> = self
            .indices
            .iter()
            .map(|&i| record.get(i).unwrap_or("").to_owned())
            .collect();
        if key
            .iter()
            .zip(&self.null_tokens)
            .any(|(part, token)| part.is_empty() || token.as_deref() == Some(part.as_str()))
        {
            return Err(format!(
                "{}: empty key on data row {}",
                self.path.display(),
                self.number
            ));
        }
        if let Some(previous) = &self.previous {
            match key.cmp(previous) {
                std::cmp::Ordering::Equal => {}
                std::cmp::Ordering::Less => {
                    return Err(format!(
                        "{}: key out of order on data row {}",
                        self.path.display(),
                        self.number
                    ));
                }
                std::cmp::Ordering::Greater => {}
            }
        }
        self.previous = Some(key.clone());
        Ok(Some((key, record, self.number)))
    }

    pub(super) fn next_group(
        &mut self,
        rules: &mut Rules,
        report: &mut Report,
        side: usize,
        report_duplicates: bool,
    ) -> Result<Option<(Vec<String>, csv::StringRecord, bool)>, String> {
        let first = match self.pending.take() {
            Some(row) => Some(row),
            None => self.next()?,
        };
        let Some((key, record, number)) = first else {
            return Ok(None);
        };
        rules.validate(self.path, number, side, &record)?;
        if side == 0 {
            report.before_rows += 1;
        } else {
            report.after_rows += 1;
        }
        rules.count(side, &record);
        let mut duplicated = false;
        while let Some((next_key, next_record, number)) = self.next()? {
            if next_key != key {
                self.pending = Some((next_key, next_record, number));
                break;
            }
            if !report_duplicates {
                return Err(format!(
                    "{}: duplicate key on data row {number}",
                    self.path.display()
                ));
            }
            rules.validate(self.path, number, side, &next_record)?;
            duplicated = true;
            if side == 0 {
                report.before_rows += 1;
                report.duplicate_before += 1;
            } else {
                report.after_rows += 1;
                report.duplicate_after += 1;
            }
            rules.count(side, &next_record);
            let kind = if side == 0 {
                "duplicate_before"
            } else {
                "duplicate_after"
            };
            report.difference(|| {
                serde_json::json!({
                    "kind": kind, "row": number,
                    "key": key.iter().map(|value| shown(value).0).collect::<Vec<_>>(),
                    "key_truncated": key.iter().map(|value| shown(value).1).collect::<Vec<_>>(),
                })
            });
        }
        Ok(Some((key, record, duplicated)))
    }
}
