use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::BTreeMap;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Definition {
    ExternalUdf(UdfOptions),
    Profile(ProfileOptions),
    QualityGate(GateOptions),
    SchemaContract(ContractOptions),
    Reconcile(ReconcileOptions),
    UnitConvert(UnitOptions),
    Hierarchy(HierarchyOptions),
    FuzzyCluster(ClusterOptions),
    FuzzyLookup(FuzzyLookupOptions),
    TextChunk(TextChunkOptions),
    JsonBlock(JsonBlockOptions),
}
fn batch() -> usize {
    128
}
fn timeout() -> u64 {
    30000
}
fn max_bytes() -> usize {
    8 * 1024 * 1024
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct UdfOptions {
    /// REST, trusted process, or import-free sandboxed WASM.
    pub transport: String,
    pub url: Option<String>,
    pub program: Option<String>,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    pub columns: Vec<String>,
    pub outputs: BTreeMap<String, String>,
    #[serde(default = "batch")]
    pub batch_size: usize,
    #[serde(default = "timeout")]
    pub timeout_ms: u64,
    #[serde(default = "max_bytes")]
    pub max_bytes: usize,
    pub plugin_id: Option<String>,
    pub plugin_version: Option<String>,
    #[serde(
        default = "plugin_config",
        skip_serializing_if = "default_plugin_config"
    )]
    pub plugin_config: String,
    pub module: Option<String>,
    pub module_sha256: Option<String>,
    #[serde(default = "wasm_fuel", skip_serializing_if = "default_wasm_fuel")]
    pub fuel: u64,
    #[serde(default = "wasm_memory", skip_serializing_if = "default_wasm_memory")]
    pub memory: String,
}
fn plugin_config() -> String {
    "{}".into()
}
fn default_plugin_config(s: &str) -> bool {
    s == "{}"
}
fn wasm_fuel() -> u64 {
    10_000_000
}
fn wasm_memory() -> String {
    "16 MiB".into()
}
fn default_wasm_fuel(n: &u64) -> bool {
    *n == wasm_fuel()
}
fn default_wasm_memory(n: &str) -> bool {
    n == "16 MiB"
}

fn report() -> String {
    "quality_report".into()
}
fn sample() -> usize {
    10000
}
fn depth() -> usize {
    100
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ProfileOptions {
    #[serde(default = "sample")]
    pub sample_size: usize,
    #[serde(default)]
    pub sampling: Sampling,
    #[serde(default = "sample_seed")]
    pub seed: u64,
    /// What the data is, so that reports of different data are not compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
}
pub fn sample_seed() -> u64 {
    42
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sampling {
    #[default]
    First,
    Reservoir,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    #[default]
    Error,
    Warn,
    Hold,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct GateRule {
    pub name: String,
    /// row-count, null-rate, duplicate-count, failure-rate, sum.
    pub metric: String,
    #[serde(default)]
    pub columns: Vec<String>,
    pub condition: Option<String>,
    pub min: Option<String>,
    pub max: Option<String>,
    #[serde(default)]
    pub action: Action,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct GateOptions {
    #[serde(default)]
    pub rules: Vec<GateRule>,
    /// A TOML file of rules shared between pipelines, instead of `rules`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_file: Option<String>,
    /// The SHA-256 the rules file must have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_sha256: Option<String>,
    /// The version the rules file must have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules_version: Option<String>,
    #[serde(default = "report")]
    pub report_column: String,
    pub memory: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ContractOptions {
    pub columns: BTreeMap<String, String>,
    #[serde(default)]
    pub optional: Vec<String>,
    #[serde(default)]
    pub allow_extra: bool,
    #[serde(default)]
    pub cast: bool,
    #[serde(default)]
    pub max_length: BTreeMap<String, usize>,
    #[serde(default = "report")]
    pub report_column: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ReconcileOptions {
    pub from: String,
    /// count, sum:amount, null-count:column, distinct-count:a,b, duplicate-count:a,b.
    pub metrics: Vec<String>,
    #[serde(default)]
    pub tolerance: BTreeMap<String, String>,
    #[serde(default)]
    pub relative_tolerance: BTreeMap<String, String>,
    #[serde(default)]
    pub action: Action,
    /// Rows intentionally excluded, used only for the count metric.
    #[serde(default)]
    pub excluded_rows: u64,
    /// Explicit aggregate adjustments for explained exclusions, by metric.
    #[serde(default)]
    pub excluded: BTreeMap<String, String>,
    pub exclusion_reason: Option<String>,
    pub memory: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct UnitOptions {
    pub column: String,
    pub into: String,
    pub from: String,
    pub to: String,
    /// Optional user-defined affine conversion: output = input * factor + offset.
    pub factor: Option<String>,
    pub offset: Option<String>,
    #[serde(default = "unit_scale")]
    pub scale: u8,
    #[serde(default)]
    pub rounding: UnitRounding,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct HierarchyOptions {
    pub id: String,
    pub parent: String,
    #[serde(default = "depth")]
    pub max_depth: usize,
    pub memory: Option<String>,
    #[serde(default)]
    pub mode: HierarchyMode,
    #[serde(default)]
    pub include_self: bool,
    #[serde(default = "hierarchy_rows")]
    pub max_rows: u64,
    #[serde(default = "ancestor_column")]
    pub ancestor_column: String,
    #[serde(default = "distance_column")]
    pub distance_column: String,
}
fn unit_scale() -> u8 {
    18
}
fn hierarchy_rows() -> u64 {
    1_000_000
}
fn ancestor_column() -> String {
    "hierarchy_ancestor".into()
}
fn distance_column() -> String {
    "hierarchy_distance".into()
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HierarchyMode {
    #[default]
    Paths,
    Ancestors,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitRounding {
    #[default]
    HalfEven,
    Error,
}
fn threshold() -> f64 {
    0.8
}
fn cluster_column() -> String {
    "cluster_id".into()
}
fn size_column() -> String {
    "cluster_size".into()
}
fn key_column() -> String {
    "cluster_key".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ClusterOptions {
    pub columns: Vec<String>,
    #[serde(default)]
    pub block_by: Vec<String>,
    #[serde(default = "threshold")]
    pub threshold: f64,
    #[serde(default)]
    pub normalize: bool,
    #[serde(default)]
    pub nulls_equal: bool,
    #[serde(default = "cluster_column")]
    pub cluster_column: String,
    #[serde(default = "size_column")]
    pub size_column: String,
    #[serde(default = "key_column")]
    pub key_column: String,
    pub memory: Option<String>,
}
/// The measure a `fuzzy-lookup` compares two texts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FuzzyAlgorithm {
    /// The number of edits.
    Levenshtein,
    /// Equal US Soundex codes.
    Soundex,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FuzzyMode {
    /// The closest match.
    #[default]
    Closest,
    /// One row for each match, closest first.
    All,
    /// All matches joined into one value.
    Concat,
}
/// A column taken from the matched row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FuzzyValue {
    pub column: String,
    pub name: String,
}
fn most_edits() -> i64 {
    5
}
fn most_matches() -> usize {
    10
}
fn separator() -> String {
    ",".into()
}
fn match_column() -> String {
    "match".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct FuzzyLookupOptions {
    /// The step with the lookup table.
    pub from: String,
    pub column: String,
    pub lookup_column: String,
    pub algorithm: FuzzyAlgorithm,
    #[serde(default)]
    pub mode: FuzzyMode,
    #[serde(default)]
    pub min: i64,
    #[serde(default = "most_edits")]
    pub max: i64,
    #[serde(default = "most_matches")]
    pub max_matches: usize,
    #[serde(default = "separator")]
    pub separator: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "match_column")]
    pub match_column: String,
    pub score_column: Option<String>,
    #[serde(default)]
    pub values: Vec<FuzzyValue>,
}
/// Where a `text-chunk` step cuts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChunkStrategy {
    /// At whitespace.
    #[default]
    Character,
    /// Between paragraphs.
    Paragraph,
    /// At Markdown headings.
    Markdown,
}
fn chunk_size() -> usize {
    1000
}
fn chunk_overlap() -> i64 {
    200
}
fn chunk_column() -> String {
    "chunk_text".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct TextChunkOptions {
    pub column: String,
    #[serde(default)]
    pub strategy: ChunkStrategy,
    /// The most characters (UTF-16 units) in a chunk.
    #[serde(default = "chunk_size")]
    pub size: usize,
    #[serde(default = "chunk_overlap")]
    pub overlap: i64,
    /// Between paragraphs (default: an empty line).
    #[serde(default)]
    pub separator: String,
    #[serde(default = "chunk_column")]
    pub chunk_column: String,
    pub index_column: Option<String>,
    pub position_column: Option<String>,
    pub id_column: Option<String>,
    pub count_column: Option<String>,
    /// The column with each text's id (default: numbered here).
    pub source_id_column: Option<String>,
}
/// One key of a `json-block` object and the column it takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct JsonBlockField {
    pub element: String,
    pub column: String,
}
fn json_key() -> String {
    "data".into()
}
fn json_column() -> String {
    "json".into()
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct JsonBlockOptions {
    pub fields: Vec<JsonBlockField>,
    /// The key that holds the block's rows.
    #[serde(default = "json_key")]
    pub key: String,
    /// The rows in a block (0: all of them in one).
    #[serde(default)]
    pub size: usize,
    #[serde(default = "json_column")]
    pub column: String,
}
impl Definition {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::ExternalUdf(_) => "external-udf",
            Self::Profile(_) => "profile",
            Self::QualityGate(_) => "quality-gate",
            Self::SchemaContract(_) => "schema-contract",
            Self::Reconcile(_) => "reconcile",
            Self::UnitConvert(_) => "unit-convert",
            Self::Hierarchy(_) => "hierarchy",
            Self::FuzzyCluster(_) => "fuzzy-cluster",
            Self::FuzzyLookup(_) => "fuzzy-lookup",
            Self::TextChunk(_) => "text-chunk",
            Self::JsonBlock(_) => "json-block",
        }
    }
    pub fn second_input(&self) -> Option<&str> {
        match self {
            Self::Reconcile(c) => Some(&c.from),
            Self::FuzzyLookup(c) => Some(&c.from),
            _ => None,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let mem = match self {
            Self::QualityGate(c) => c.memory.as_deref(),
            Self::Reconcile(c) => c.memory.as_deref(),
            Self::Hierarchy(c) => c.memory.as_deref(),
            Self::FuzzyCluster(c) => c.memory.as_deref(),
            _ => None,
        };
        if let Some(m) = mem
            && !m.contains("${")
        {
            crate::spill::parse_memory(m)?;
        }
        match self {
            Self::ExternalUdf(c) => {
                if !["rest", "process", "wasm", "native"].contains(&c.transport.as_str()) {
                    return Err("UDF transport must be rest, process, wasm or native".into());
                }
                if c.batch_size == 0
                    || c.batch_size > 10000
                    || c.timeout_ms == 0
                    || c.timeout_ms > 3600000
                    || c.max_bytes == 0
                    || c.max_bytes > 256 * 1024 * 1024
                {
                    return Err(
                        "UDF batch-size, timeout-ms or max-bytes is outside its supported limits"
                            .into(),
                    );
                }
                if c.columns.is_empty()
                    || c.outputs.is_empty()
                    || c.columns.len() > 2048
                    || c.outputs.len() > 2048
                    || c.columns
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != c.columns.len()
                    || c.columns
                        .iter()
                        .chain(c.outputs.keys())
                        .any(|s| s.is_empty() || s.len() > 4096)
                {
                    return Err("UDF needs 1..2048 distinct input columns and typed outputs with names up to 4096 bytes".into());
                }
                if c.transport != "native"
                    && (c.plugin_id.is_some()
                        || c.plugin_version.is_some()
                        || c.plugin_config != "{}")
                {
                    return Err(
                        "plugin-id, plugin-version and plugin-config require native transport"
                            .into(),
                    );
                }
                if ["wasm", "native"].contains(&c.transport.as_str()) {
                    if c.url.is_some()
                        || (c.transport == "wasm" && c.program.is_some())
                        || !c.arguments.is_empty()
                        || !c.headers.is_empty()
                        || (c.transport == "wasm" && !c.environment.is_empty())
                    {
                        return Err(
                            "WASM/native UDF does not accept REST or custom argument settings"
                                .into(),
                        );
                    }
                    if c.module.as_ref().is_none_or(|v| {
                        v.trim().is_empty() || crate::remote::Remote::parse(v).is_some()
                    }) {
                        return Err("WASM/native UDF needs a local module file".into());
                    }
                    let digest = c
                        .module_sha256
                        .as_deref()
                        .ok_or("WASM/native UDF needs module-sha256")?;
                    if !digest.contains("${") {
                        crate::reference::digest_bytes(digest)?;
                    }
                    if c.fuel == 0 || c.fuel > 100_000_000 {
                        return Err("WASM fuel must be 1..100000000".into());
                    }
                    if !c.memory.contains("${") {
                        let n = crate::spill::parse_memory(&c.memory)?;
                        if !(65536..=256 * 1024 * 1024).contains(&n) {
                            return Err("WASM memory must be 64 KiB..256 MiB".into());
                        }
                    }
                } else if c.module.is_some() || c.module_sha256.is_some() {
                    return Err("module and module-sha256 require wasm or native transport".into());
                }
                if c.transport == "native" {
                    for value in [&c.plugin_id, &c.plugin_version] {
                        if value.as_ref().is_none_or(|s| {
                            s.is_empty()
                                || s.len() > 128
                                || !s
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
                        }) {
                            return Err("native UDF needs plugin-id and plugin-version (1..128 ASCII identifier characters)".into());
                        }
                    }
                    if c.program.as_ref().is_some_and(|p| {
                        !p.contains("${") && !std::path::Path::new(p).is_absolute()
                    }) {
                        return Err("native UDF program must be an absolute Hoppin CLI path".into());
                    }
                    if c.fuel != wasm_fuel() || c.memory != wasm_memory() {
                        return Err("native code does not support WASM fuel/memory limits".into());
                    }
                    if c.plugin_config.len() > 65536 {
                        return Err("native plugin-config exceeds 64 KiB".into());
                    }
                    if !c.plugin_config.contains("${")
                        && !serde_json::from_str::<serde_json::Value>(&c.plugin_config)
                            .is_ok_and(|v| v.is_object())
                    {
                        return Err("plugin-config must be a JSON object".into());
                    }
                }
                if c.transport == "rest" {
                    if c.program.is_some() || !c.arguments.is_empty() || !c.environment.is_empty() {
                        return Err("REST UDF does not accept process settings".into());
                    }
                    if c.url.as_ref().is_none_or(|u| {
                        !u.contains("${") && !u.starts_with("http://") && !u.starts_with("https://")
                    }) {
                        return Err("REST UDF needs an HTTP(S) url".into());
                    }
                } else if c.transport == "process" {
                    if c.url.is_some() || !c.headers.is_empty() {
                        return Err("process UDF does not accept REST settings".into());
                    }
                    if c.program
                        .as_ref()
                        .is_none_or(|p| !p.contains("${") && !std::path::Path::new(p).is_absolute())
                    {
                        return Err("process UDF program must be an absolute path".into());
                    }
                    if !c.arguments.iter().any(|a| a == "{input}") {
                        return Err("process UDF arguments must contain {input} (a private JSON input file)".into());
                    }
                }
            }
            Self::Profile(c) if c.sample_size == 0 || c.sample_size > 1_000_000 => {
                return Err("sample-size must be 1..1000000".into());
            }
            Self::QualityGate(c) => match &c.rules_file {
                Some(_) if !c.rules.is_empty() => {
                    return Err("quality-gate takes rules or rules-file, not both".into());
                }
                Some(_) => {}
                None if (c.rules_version.is_some() || c.rules_sha256.is_some())
                    && c.rules.is_empty() =>
                {
                    return Err("rules-version and rules-sha256 need rules-file".into());
                }
                None => check_rules(&c.rules)?,
            },
            Self::SchemaContract(c) => {
                if c.columns.is_empty() {
                    return Err("schema-contract needs columns".into());
                }
                if c.optional
                    .iter()
                    .chain(c.max_length.keys())
                    .any(|s| !c.columns.contains_key(s))
                {
                    return Err("optional/max-length column must exist in columns".into());
                }
            }
            Self::Reconcile(c) => {
                if c.metrics.is_empty() || c.metrics.len() > 128 {
                    return Err("reconcile needs 1..128 metrics".into());
                }
                if (c.excluded_rows > 0 || !c.excluded.is_empty())
                    && c.exclusion_reason
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty())
                {
                    return Err("exclusions need an exclusion-reason".into());
                }
                if (c.excluded_rows > 0
                    && (!c.metrics.iter().any(|m| m == "count")
                        || c.excluded.contains_key("count")))
                    || c.excluded.keys().any(|k| !c.metrics.contains(k))
                {
                    return Err("excluded metrics must appear in metrics; use excluded-rows or excluded.count, not both".into());
                }
                if c.metrics
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != c.metrics.len()
                {
                    return Err("reconcile metrics must be unique".into());
                }
                if c.tolerance
                    .keys()
                    .chain(c.relative_tolerance.keys())
                    .any(|k| !c.metrics.contains(k))
                {
                    return Err("tolerance names must appear in metrics".into());
                }
            }
            Self::TextChunk(c) => {
                if c.column.is_empty() || c.chunk_column.is_empty() {
                    return Err("text-chunk needs `column`".into());
                }
            }
            Self::JsonBlock(c) => {
                if c.fields.is_empty() || c.column.is_empty() {
                    return Err("json-block needs `fields`".into());
                }
            }
            Self::FuzzyLookup(c) => {
                if [&c.from, &c.column, &c.lookup_column, &c.match_column]
                    .iter()
                    .any(|v| v.is_empty())
                {
                    return Err("fuzzy-lookup needs `from`, `column` and `lookup-column`".into());
                }
            }
            Self::FuzzyCluster(c) => {
                if c.columns.is_empty()
                    || c.columns.len() > 16
                    || c.block_by.len() > 32
                    || c.columns
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != c.columns.len()
                    || c.block_by
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != c.block_by.len()
                {
                    return Err("fuzzy-cluster needs 1..16 distinct text columns and at most 32 distinct blocking columns".into());
                }
                if !c.threshold.is_finite() || !(0.0..=1.0).contains(&c.threshold) {
                    return Err("fuzzy-cluster threshold must be 0..1".into());
                }
            }
            Self::UnitConvert(c) if c.scale > 28 => {
                return Err("unit-convert scale must be 0..28".into());
            }
            Self::Hierarchy(c) => {
                if c.max_depth == 0 || c.max_depth > 10000 {
                    return Err("max-depth must be 1..10000".into());
                }
                if c.max_rows == 0 {
                    return Err("hierarchy max-rows must be positive".into());
                }
                if c.mode == HierarchyMode::Ancestors
                    && (c.ancestor_column.is_empty()
                        || c.distance_column.is_empty()
                        || c.ancestor_column == c.distance_column)
                {
                    return Err(
                        "ancestor and distance columns must be nonempty and distinct".into(),
                    );
                }
                if c.mode == HierarchyMode::Paths && c.include_self {
                    return Err("include-self requires hierarchy mode=ancestors".into());
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn substitute(&self, f: &mut impl FnMut(&str) -> String) -> Self {
        fn walk(v: &mut toml::Value, f: &mut impl FnMut(&str) -> String) {
            match v {
                toml::Value::String(s) => *s = f(s),
                toml::Value::Array(a) => {
                    for v in a {
                        walk(v, f)
                    }
                }
                toml::Value::Table(t) => {
                    let old = std::mem::take(t);
                    for (k, mut v) in old {
                        walk(&mut v, f);
                        t.insert(f(&k), v);
                    }
                }
                _ => {}
            }
        }
        let mut v = toml::Value::try_from(self).expect("reliability definition serializes");
        walk(&mut v, f);
        v.try_into()
            .expect("substitution preserves the definition shape")
    }
}

/// The rules of a quality gate, written in the step or read from a file.
fn check_rules(rules: &[GateRule]) -> Result<(), String> {
    if rules.is_empty() {
        return Err("quality-gate requires rules".into());
    }
    let mut names = std::collections::HashSet::new();
    for r in rules {
        if r.name.is_empty() || !names.insert(&r.name) {
            return Err("quality-gate rule names must be nonempty and unique".into());
        }
        if ![
            "row-count",
            "null-rate",
            "duplicate-count",
            "failure-rate",
            "sum",
        ]
        .contains(&r.metric.as_str())
        {
            return Err(format!("unknown quality metric {}", r.metric));
        }
        if r.min.is_none() && r.max.is_none() {
            return Err(format!("rule {} needs min or max", r.name));
        }
        if r.metric == "failure-rate" && r.condition.is_none() {
            return Err("failure-rate needs a condition (true means valid)".into());
        }
        if ["null-rate", "duplicate-count", "sum"].contains(&r.metric.as_str())
            && r.columns.is_empty()
        {
            return Err(format!("{} needs columns", r.metric));
        }
        if r.metric == "sum" && r.columns.len() != 1 {
            return Err("sum needs one column".into());
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesFile {
    version: String,
    rules: Vec<GateRule>,
}

impl GateOptions {
    /// Puts the rules of `rules-file` in their place; `path` is where it is.
    /// The version of the file stays in `rules-version` for the report.
    pub fn load_rules(&mut self, path: &std::path::Path) -> Result<(), String> {
        use std::io::Read;
        const MAX: u64 = 1 << 20;
        let what = path.display();
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX + 1).read_to_string(&mut text))
            .map_err(|e| format!("rules file {what}: {e}"))?;
        if text.len() as u64 > MAX {
            return Err(format!("rules file {what}: larger than 1 MiB"));
        }
        let digest = hex(&sha2::Sha256::digest(text.as_bytes()));
        if let Some(want) = &self.rules_sha256
            && !want.eq_ignore_ascii_case(&digest)
        {
            return Err(format!(
                "rules file {what}: its SHA-256 is {digest}, the step asks for {want}"
            ));
        }
        let file: RulesFile =
            toml::from_str(&text).map_err(|e| format!("rules file {what}: {e}"))?;
        if let Some(want) = &self.rules_version
            && *want != file.version
        {
            return Err(format!(
                "rules file {what} is version {}, the step asks for {want}",
                file.version
            ));
        }
        check_rules(&file.rules).map_err(|e| format!("rules file {what}: {e}"))?;
        self.rules = file.rules;
        self.rules_version = Some(file.version);
        // What the rules were, for the report.
        self.rules_sha256 = Some(digest);
        self.rules_file = None;
        Ok(())
    }
}
