//! Optional lookup policies. Defaults preserve stream-lookup compatibility.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MatchMode {
    First,
    Last,
    All,
    Error,
    Count,
    Collect,
    Priority,
    UniqueOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unmatched {
    #[default]
    Default,
    Skip,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct LookupOptions {
    pub mode: Option<MatchMode>,
    pub reference_memory: Option<String>,
    pub nulls_equal: Option<bool>,
    pub unmatched: Unmatched,
    pub match_status: Option<String>,
    pub match_count: Option<String>,
    pub matched_key: Option<String>,
    pub match_score: Option<String>,
    pub priority: Option<String>,
    pub priority_desc: bool,
    pub as_of: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub allow_overlaps: bool,
    pub version_column: Option<String>,
    pub reference_version: Option<String>,
    pub fuzzy_threshold: Option<f64>,
    /// Exact blocking columns (same names on both streams).
    #[serde(deserialize_with = "block_keys", serialize_with = "write_block_keys")]
    pub block_by: Vec<(String, String)>,
    pub fuzzy_normalize: bool,
}
impl LookupOptions {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(m) = &self.reference_memory
            && !m.contains("${")
        {
            crate::spill::parse_memory(m)?;
        }
        if (!self.block_by.is_empty() || self.fuzzy_normalize) && self.fuzzy_threshold.is_none() {
            return Err("block-by and fuzzy-normalize require fuzzy-threshold".into());
        }
        if self.block_by.len() > 32
            || self
                .block_by
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != self.block_by.len()
        {
            return Err("block-by needs at most 32 distinct column names".into());
        }
        if self.fuzzy_threshold.is_some() && self.as_of.is_some() {
            return Err("combine fuzzy and temporal matching in separate lookup steps".into());
        }
        if self.as_of.is_some() != self.valid_from.is_some()
            || (self.valid_to.is_some() && self.as_of.is_none())
        {
            return Err("temporal lookup needs both as-of and valid-from; valid-to is optional (as-of join)".into());
        }
        if self.mode == Some(MatchMode::Priority) && self.priority.is_none() {
            return Err("mode = priority needs a priority column".into());
        }
        if self.version_column.is_some() != self.reference_version.is_some() {
            return Err("version-column and reference-version must be specified together".into());
        }
        if self
            .fuzzy_threshold
            .is_some_and(|x| !x.is_finite() || !(0.0..=1.0).contains(&x))
        {
            return Err("fuzzy-threshold must be between 0 and 1".into());
        }
        if self.match_score.is_some() && self.fuzzy_threshold.is_none() {
            return Err("match-score needs fuzzy-threshold".into());
        }
        Ok(())
    }
    pub fn substitute(&self, f: &mut impl FnMut(&str) -> String) -> Self {
        let mut o = self.clone();
        for v in [
            &mut o.reference_memory,
            &mut o.match_status,
            &mut o.match_count,
            &mut o.matched_key,
            &mut o.match_score,
            &mut o.priority,
            &mut o.as_of,
            &mut o.valid_from,
            &mut o.valid_to,
            &mut o.version_column,
            &mut o.reference_version,
        ]
        .into_iter()
        .flatten()
        {
            *v = f(v);
        }
        o.block_by = o.block_by.iter().map(|(a, b)| (f(a), f(b))).collect();
        o
    }
}

fn block_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        Columns(Vec<String>),
        Pairs(Vec<(String, String)>),
        Mapped(std::collections::BTreeMap<String, String>),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::Columns(v) => v.into_iter().map(|n| (n.clone(), n)).collect(),
        Keys::Pairs(v) => v,
        Keys::Mapped(v) => v.into_iter().collect(),
    })
}
fn write_block_keys<S: serde::Serializer>(v: &[(String, String)], s: S) -> Result<S::Ok, S::Error> {
    if v.iter().all(|(a, b)| a == b) {
        v.iter().map(|(a, _)| a).collect::<Vec<_>>().serialize(s)
    } else {
        v.serialize(s)
    }
}
