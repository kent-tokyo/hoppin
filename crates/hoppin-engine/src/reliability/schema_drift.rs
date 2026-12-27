//! Versionable, data-free input structure snapshots and explicit drift policies.
use super::ContractOptions;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSchema {
    pub version: u32,
    pub source: String,
    pub format: String,
    pub sheet: Option<String>,
    pub sheets: Vec<String>,
    pub header_row: Option<u64>,
    pub header_rows: u32,
    pub columns: Vec<InputColumn>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputColumn {
    pub name: String,
    pub data_type: String,
    pub max_chars: usize,
    pub precision: usize,
    pub scale: usize,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedContract {
    pub schema: InputSchema,
    #[serde(default)]
    pub optional: Vec<String>,
    #[serde(default)]
    pub allow_extra: bool,
    #[serde(default)]
    pub max_length: BTreeMap<String, usize>,
    /// CSV streams carry text; conversion validates every value against the
    /// observed/declared target types instead of trusting a preview alone.
    #[serde(default)]
    pub cast: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub code: String,
    pub severity: Severity,
    pub column: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    pub suggestions: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drift {
    pub severity: Severity,
    pub changes: Vec<Change>,
    pub header_candidates: Vec<u64>,
    pub sheet_candidates: Vec<String>,
}
/// Raw preview cells used only to suggest a new header, never to load values.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderCandidate {
    pub row: u64,
    pub cells: Vec<String>,
}
impl InputSchema {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("unsupported input schema version".into());
        }
        if self.source.is_empty()
            || self.source.len() > 1024
            || self.format.is_empty()
            || self.format.len() > 64
            || self.header_rows == 0
            || self.header_rows > 20
            || self.header_row == Some(0)
            || self.columns.is_empty()
            || self.columns.len() > 2048
            || self.sheets.len() > 1024
        {
            return Err("invalid input schema size or layout".into());
        }
        let mut names = BTreeSet::new();
        for c in &self.columns {
            if c.name.is_empty()
                || c.name.chars().count() > 512
                || c.name.chars().any(char::is_control)
                || !names.insert(&c.name)
            {
                return Err("schema column names must be nonempty, bounded and unique".into());
            }
            crate::definition::parse_type(&c.data_type)?;
            if c.precision > 1_000_000 || c.scale > 1_000_000 || c.scale > c.precision {
                return Err("invalid observed numeric precision/scale".into());
            }
        }
        if self
            .sheets
            .iter()
            .chain(self.sheet.iter())
            .any(|s| s.is_empty() || s.chars().count() > 512 || s.chars().any(char::is_control))
        {
            return Err("invalid sheet name".into());
        }
        Ok(())
    }
}
impl SavedContract {
    pub fn validate(&self) -> Result<(), String> {
        self.schema.validate()?;
        let names = self
            .schema
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<BTreeSet<_>>();
        if self
            .optional
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            .len()
            != self.optional.len()
            || self
                .optional
                .iter()
                .chain(self.max_length.keys())
                .any(|n| !names.contains(n.as_str()))
        {
            return Err(
                "optional and max-length names must be contract columns without duplicates".into(),
            );
        }
        Ok(())
    }
    pub fn runtime(&self) -> Result<ContractOptions, String> {
        self.validate()?;
        Ok(ContractOptions {
            columns: self
                .schema
                .columns
                .iter()
                .map(|c| (c.name.clone(), c.data_type.clone()))
                .collect(),
            optional: self.optional.clone(),
            allow_extra: self.allow_extra,
            cast: self.cast,
            max_length: self.max_length.clone(),
            report_column: {
                let mut name = "schema_report".to_string();
                while self.schema.columns.iter().any(|c| c.name == name) {
                    name.push('_');
                }
                name
            },
        })
    }
    pub fn compare(
        &self,
        current: &InputSchema,
        grid: &[HeaderCandidate],
    ) -> Result<Drift, String> {
        self.validate()?;
        current.validate()?;
        if grid.iter().map(|r| r.cells.len()).sum::<usize>() > 16_384
            || grid
                .iter()
                .flat_map(|r| &r.cells)
                .map(String::len)
                .sum::<usize>()
                > 1_048_576
            || grid.iter().any(|r| r.row == 0 || r.row > u64::MAX - 20)
            || grid.len() > 256
            || grid
                .iter()
                .any(|r| r.cells.len() > 2048 || r.cells.iter().any(|s| s.len() > 65536))
        {
            return Err("header candidate grid exceeds its limit".into());
        }
        let mut suggestion_budget = 4_000_000usize;
        let mut changes = Vec::new();
        let mut add = |code: &str,
                       severity,
                       column: Option<String>,
                       expected: Option<String>,
                       actual: Option<String>,
                       suggestions: Vec<String>| {
            changes.push(Change {
                code: code.into(),
                severity,
                column,
                expected,
                actual,
                suggestions,
            })
        };
        let before = self
            .schema
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect::<BTreeMap<_, _>>();
        let after = current
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect::<BTreeMap<_, _>>();
        for old in &self.schema.columns {
            match after.get(old.name.as_str()) {
                None => {
                    let suggestions = closest(
                        &old.name,
                        current
                            .columns
                            .iter()
                            .filter(|c| !before.contains_key(c.name.as_str()))
                            .map(|c| c.name.as_str()),
                        &mut suggestion_budget,
                    )
                    .map(|s| vec![s.into()])
                    .unwrap_or_default();
                    add(
                        "missing-column",
                        if self.optional.contains(&old.name) {
                            Severity::Warning
                        } else {
                            Severity::Error
                        },
                        Some(old.name.clone()),
                        Some(old.data_type.clone()),
                        None,
                        suggestions,
                    );
                }
                Some(new) => {
                    if crate::definition::parse_type(&old.data_type)?
                        != crate::definition::parse_type(&new.data_type)?
                    {
                        add(
                            "type-changed",
                            if self.cast {
                                Severity::Warning
                            } else {
                                Severity::Error
                            },
                            Some(old.name.clone()),
                            Some(old.data_type.clone()),
                            Some(new.data_type.clone()),
                            vec![],
                        );
                    }
                    if let Some(max) = self.max_length.get(&old.name) {
                        if new.max_chars > *max {
                            add(
                                "length-limit",
                                Severity::Error,
                                Some(old.name.clone()),
                                Some(max.to_string()),
                                Some(new.max_chars.to_string()),
                                vec![],
                            );
                        }
                    } else if new.max_chars > old.max_chars {
                        add(
                            "length-increased",
                            Severity::Warning,
                            Some(old.name.clone()),
                            Some(old.max_chars.to_string()),
                            Some(new.max_chars.to_string()),
                            vec![],
                        );
                    }
                    if new.precision > old.precision || new.scale > old.scale {
                        add(
                            "precision-increased",
                            Severity::Warning,
                            Some(old.name.clone()),
                            Some(format!("{},{}", old.precision, old.scale)),
                            Some(format!("{},{}", new.precision, new.scale)),
                            vec![],
                        );
                    }
                }
            }
        }
        for new in &current.columns {
            if !before.contains_key(new.name.as_str()) {
                add(
                    "added-column",
                    if self.allow_extra {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    Some(new.name.clone()),
                    None,
                    Some(new.data_type.clone()),
                    vec![],
                );
            }
        }
        let old_order = self
            .schema
            .columns
            .iter()
            .filter(|c| after.contains_key(c.name.as_str()))
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>();
        let new_order = current
            .columns
            .iter()
            .filter(|c| before.contains_key(c.name.as_str()))
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>();
        if old_order != new_order {
            add(
                "reordered-columns",
                Severity::Info,
                None,
                None,
                None,
                vec![],
            );
        }
        if self.schema.format != current.format {
            add(
                "format-changed",
                Severity::Warning,
                None,
                Some(self.schema.format.clone()),
                Some(current.format.clone()),
                vec![],
            );
        }
        let mut sheet_candidates = Vec::new();
        if self.schema.sheet != current.sheet {
            if let Some(name) = &self.schema.sheet {
                if current.sheets.contains(name) {
                    sheet_candidates.push(name.clone());
                } else if let Some(candidate) = closest(
                    name,
                    current.sheets.iter().map(String::as_str),
                    &mut suggestion_budget,
                ) {
                    sheet_candidates.push(candidate.into());
                } else if let Some(name) = &current.sheet {
                    sheet_candidates.push(name.clone());
                }
            }
            add(
                "sheet-changed",
                Severity::Warning,
                None,
                self.schema.sheet.clone(),
                current.sheet.clone(),
                sheet_candidates.clone(),
            );
        }
        if self.schema.header_row != current.header_row
            || self.schema.header_rows != current.header_rows
        {
            add(
                "header-moved",
                Severity::Warning,
                None,
                self.schema.header_row.map(|n| n.to_string()),
                current.header_row.map(|n| n.to_string()),
                vec![],
            );
        }
        let header_candidates = header_candidates(&self.schema, current, grid);
        let severity = changes
            .iter()
            .map(|c| c.severity)
            .max()
            .unwrap_or(Severity::Info);
        Ok(Drift {
            severity,
            changes,
            header_candidates,
            sheet_candidates,
        })
    }
}
fn header_candidates(
    expected: &InputSchema,
    current: &InputSchema,
    grid: &[HeaderCandidate],
) -> Vec<u64> {
    if grid.is_empty() {
        return Vec::new();
    }
    let wanted = expected
        .columns
        .iter()
        .map(|c| c.name.trim())
        .collect::<BTreeSet<_>>();
    let rows = grid.iter().map(|r| (r.row, r)).collect::<BTreeMap<_, _>>();
    let mut scores = Vec::new();
    for start in grid {
        let mut names = BTreeSet::new();
        for col in 0..start.cells.len() {
            let value = (0..expected.header_rows)
                .filter_map(|offset| rows.get(&(start.row + u64::from(offset))).copied())
                .filter_map(|r| r.cells.get(col))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("_");
            if !value.is_empty() {
                names.insert(value);
            }
        }
        let hits = wanted.iter().filter(|name| names.contains(**name)).count();
        if hits > 0 && hits * 5 >= wanted.len() * 3 && Some(start.row) != current.header_row {
            scores.push((hits, start.row));
        }
    }
    scores.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scores.truncate(3);
    scores.into_iter().map(|(_, row)| row).collect()
}

// Suggestions are advisory: stop once the shared work budget is exhausted.
fn closest<'a>(
    name: &str,
    candidates: impl Iterator<Item = &'a str>,
    budget: &mut usize,
) -> Option<&'a str> {
    let mut scored = Vec::new();
    let n = name.chars().count();
    for candidate in candidates {
        let cost = (n + 1)
            .saturating_mul(candidate.chars().count() + 1)
            .saturating_mul(2);
        if cost > *budget {
            break;
        }
        *budget -= cost;
        if let Some(c) = crate::suggest::closest(name, [candidate]) {
            scored.push((crate::suggest::distance(name, c), c));
        }
    }
    scored.into_iter().min_by_key(|(d, _)| *d).map(|(_, c)| c)
}
