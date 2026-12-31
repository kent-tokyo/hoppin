//! Recoverable database output primitives.

use std::path::Path;

use crate::db_step::{DbWriter, Write, connect, runtime};
use crate::definition::{PipelineDef, StepKind};
use crate::runner::{self, Capture, RunOptions};
use crate::spill::read_durable_rows;

/// A rejected row and the typed values available at the rejecting step.
#[derive(Debug, Clone)]
pub struct RejectedEntry {
    pub id: u64,
    pub step: String,
    pub rejected: hoppin_core::data::Rejected,
    pub schema: Option<hoppin_core::data::Schema>,
    pub row: Option<hoppin_core::data::Row>,
}

/// Re-run the original rejecting cast or validation step on a corrected row.
/// The caller must supply the resolved step from the original run.
pub fn validate_corrected_row(
    dir: &Path,
    entry: &RejectedEntry,
    step: &crate::definition::StepDef,
    corrected: hoppin_core::data::Row,
) -> Result<(hoppin_core::data::Schema, hoppin_core::data::Row), String> {
    if step.name != entry.step
        || !matches!(step.kind, StepKind::Cast { .. } | StepKind::Validate { .. })
    {
        return Err("reject replay requires the original cast or validate step".into());
    }
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let digest = step_digest(step).ok_or("rejecting step cannot be serialized losslessly")?;
    if manifest.step_digests.get(&step.name) != Some(&digest) {
        return Err("rejecting step differs from the prepared run".into());
    }
    let schema = entry
        .schema
        .as_ref()
        .ok_or("the rejected row has no typed schema")?;
    let original = entry
        .row
        .as_ref()
        .ok_or("the rejected row has no typed values")?;
    if corrected.row != original.row || corrected.values.len() != schema.fields.len() {
        return Err("corrected row does not match the rejected row".into());
    }
    let mut transform = runner::transform(step)?.ok_or("rejecting step cannot be replayed")?;
    let output = transform
        .output_schema(schema)
        .map_err(|error| error.to_string())?;
    match transform
        .apply(corrected)
        .map_err(|error| error.to_string())?
    {
        crate::transform::Outcome::Keep(row) => Ok((output, row)),
        crate::transform::Outcome::Reject { reason, .. } => {
            Err(format!("corrected row is still rejected: {reason}"))
        }
        _ => Err("corrected row did not produce one output row".into()),
    }
}

/// Apply a verified linear, row-local path after revalidating a rejection.
pub fn transform_corrected_row(
    dir: &Path,
    entry: &RejectedEntry,
    rejecting_step: &crate::definition::StepDef,
    corrected: hoppin_core::data::Row,
    downstream: &[crate::definition::StepDef],
    output_step: &str,
) -> Result<(hoppin_core::data::Schema, hoppin_core::data::Row), String> {
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if manifest.outputs.len() != 1 || manifest.outputs[0].step != output_step {
        return Err("reject replay requires one matching output".into());
    }
    let mut previous = rejecting_step.name.as_str();
    for name in downstream
        .iter()
        .map(|step| step.name.as_str())
        .chain(std::iter::once(output_step))
    {
        let outgoing: Vec<_> = manifest
            .links
            .iter()
            .filter(|link| link.0 == previous)
            .collect();
        let incoming = manifest.links.iter().filter(|link| link.1 == name).count();
        if outgoing.len() != 1 || outgoing[0].1 != name || outgoing[0].2 != "rows" || incoming != 1
        {
            return Err("reject replay requires a single linear rows path".into());
        }
        previous = name;
    }
    let (mut schema, mut row) = validate_corrected_row(dir, entry, rejecting_step, corrected)?;
    for step in downstream {
        if !matches!(
            step.kind,
            StepKind::Select { .. }
                | StepKind::Remove { .. }
                | StepKind::Rename { .. }
                | StepKind::Cast { .. }
                | StepKind::Calc { .. }
                | StepKind::Map { .. }
                | StepKind::IfNull { .. }
                | StepKind::Validate { .. }
                | StepKind::Pass
        ) {
            return Err(format!(
                "step `{}` is not a supported row-local replay step",
                step.name
            ));
        }
        let digest = step_digest(step).ok_or("downstream step cannot be serialized losslessly")?;
        if manifest.step_digests.get(&step.name) != Some(&digest) {
            return Err(format!(
                "step `{}` differs from the prepared run",
                step.name
            ));
        }
        if matches!(step.kind, StepKind::Pass) {
            continue;
        }
        let mut transform = runner::transform(step)?.ok_or("downstream step cannot be replayed")?;
        schema = transform
            .output_schema(&schema)
            .map_err(|e| e.to_string())?;
        row = match transform.apply(row).map_err(|e| e.to_string())? {
            crate::transform::Outcome::Keep(row) => row,
            crate::transform::Outcome::Reject { reason, .. } => {
                return Err(format!(
                    "corrected row is rejected by `{}`: {reason}",
                    step.name
                ));
            }
            _ => return Err(format!("step `{}` did not produce one row", step.name)),
        };
    }
    Ok((schema, row))
}

/// Revalidate and insert one corrected rejection into its keyed destination.
pub fn replay_corrected_row(
    dir: &Path,
    reject_id: u64,
    rejecting_step: &crate::definition::StepDef,
    corrected: hoppin_core::data::Row,
    downstream: &[crate::definition::StepDef],
    output_step: &str,
    url: &str,
) -> Result<u64, String> {
    let entry = read_rejected_entry(dir, reject_id)?;
    replay_verified_entry(
        dir,
        &entry,
        rejecting_step,
        corrected,
        downstream,
        output_step,
        url,
    )
}

/// An integrity-checked snapshot of a reject journal for a batch of repairs.
pub struct RejectedBatch {
    entries: std::collections::HashMap<u64, RejectedEntry>,
    dir: std::path::PathBuf,
    manifest_digest: String,
}

impl RejectedBatch {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let manifest_digest = file_digest(&dir.join("ready.json"))?;
        let entries = read_rejected_entries(dir)?
            .into_iter()
            .map(|entry| (entry.id, entry))
            .collect();
        if file_digest(&dir.join("ready.json"))? != manifest_digest {
            return Err("prepared run changed while reading".into());
        }
        Ok(Self {
            entries,
            dir: dir.to_path_buf(),
            manifest_digest,
        })
    }

    pub fn entry(&self, id: u64) -> Option<&RejectedEntry> {
        self.entries.get(&id)
    }

    pub fn replay(
        &self,
        id: u64,
        rejecting_step: &crate::definition::StepDef,
        corrected: hoppin_core::data::Row,
        downstream: &[crate::definition::StepDef],
        output_step: &str,
        url: &str,
    ) -> Result<u64, String> {
        if file_digest(&self.dir.join("ready.json"))? != self.manifest_digest {
            return Err("reject batch belongs to a different run".into());
        }
        let entry = self
            .entry(id)
            .ok_or_else(|| format!("rejected row {id} not found"))?;
        replay_verified_entry(
            &self.dir,
            entry,
            rejecting_step,
            corrected,
            downstream,
            output_step,
            url,
        )
    }
}

/// A verified reject snapshot and resolved pipeline that can be reused by an
/// interactive client for preview and replay of many corrections.
pub struct RejectReplaySession {
    batch: RejectedBatch,
    manifest: PreparedRun,
    steps: Vec<crate::definition::StepDef>,
}

impl RejectReplaySession {
    pub fn open(
        dir: &Path,
        definition: &PipelineDef,
        options: &RunOptions,
    ) -> Result<Self, String> {
        let batch = RejectedBatch::open(dir)?;
        let manifest: PreparedRun = serde_json::from_slice(
            &std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if file_digest(&dir.join("ready.json"))? != batch.manifest_digest {
            return Err("prepared run changed while opening replay session".into());
        }
        if manifest.outputs.len() != 1 {
            return Err("reject replay requires one output".into());
        }
        let steps = runner::resolve_replay_steps(definition, options)?;
        Ok(Self {
            batch,
            manifest,
            steps,
        })
    }

    pub fn len(&self) -> usize {
        self.batch.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.batch.entries.is_empty()
    }
    pub fn entry(&self, id: u64) -> Option<&RejectedEntry> {
        self.batch.entry(id)
    }

    /// Read committed correction markers from the original destination.
    pub fn resolved(&self) -> Result<std::collections::HashSet<u64>, String> {
        if file_digest(&self.batch.dir.join("ready.json"))? != self.batch.manifest_digest {
            return Err("reject batch belongs to a different run".into());
        }
        let output = &self.manifest.outputs[0];
        let url = self
            .steps
            .iter()
            .find_map(|step| match &step.kind {
                StepKind::DbOutput { url, .. } if step.name == output.step => Some(url.clone()),
                _ => None,
            })
            .ok_or("output connection missing")?;
        resolved_rejections(
            &self.batch.dir,
            &std::collections::HashMap::from([(output.step.clone(), url)]),
        )
    }

    /// Return a bounded page in stable reject-ID order.
    pub fn page(&self, after: u64, limit: usize) -> Result<Vec<&RejectedEntry>, String> {
        if !(1..=1000).contains(&limit) {
            return Err("page size must be between 1 and 1000".into());
        }
        let end = (self.len() as u64).min(after.saturating_add(limit as u64));
        if after >= end {
            return Ok(Vec::new());
        }
        (after + 1..=end)
            .map(|id| {
                self.entry(id)
                    .ok_or_else(|| format!("rejected row {id} not found"))
            })
            .collect()
    }

    /// Validate a correction and optionally commit it using the existing
    /// destination transaction and idempotent per-rejection marker.
    pub fn correct(
        &self,
        id: u64,
        changes: &[(String, String)],
        execute: bool,
    ) -> Result<(hoppin_core::data::Schema, hoppin_core::data::Row), String> {
        if file_digest(&self.batch.dir.join("ready.json"))? != self.batch.manifest_digest {
            return Err("reject batch belongs to a different run".into());
        }
        if changes.is_empty() {
            return Err("at least one correction is required".into());
        }
        let entry = self
            .entry(id)
            .ok_or_else(|| format!("rejected row {id} not found"))?;
        let schema = entry.schema.as_ref().ok_or("rejected row has no schema")?;
        let mut row = entry
            .row
            .clone()
            .ok_or("rejected row has no typed values")?;
        let mut seen = std::collections::HashSet::new();
        for (column, value) in changes {
            if !seen.insert(column) {
                return Err(format!("duplicate correction for {column}"));
            }
            let index = schema
                .index_of(column)
                .ok_or_else(|| format!("column `{column}` not found"))?;
            row.values[index] = hoppin_core::data::Value::Text(value.clone());
        }
        let output = &self.manifest.outputs[0];
        let rejecting = self
            .steps
            .iter()
            .find(|step| step.name == entry.step)
            .ok_or("rejecting step missing")?;
        let mut name = entry.step.as_str();
        let mut downstream = Vec::new();
        while name != output.step {
            let mut links = self.manifest.links.iter().filter(|link| link.0 == name);
            let next = links.next().ok_or("reject replay requires a single path")?;
            if links.next().is_some() {
                return Err("reject replay requires a single path".into());
            }
            name = &next.1;
            if name != output.step {
                downstream.push(
                    self.steps
                        .iter()
                        .find(|step| step.name == name)
                        .ok_or("downstream step missing")?
                        .clone(),
                );
            }
            if downstream.len() > self.steps.len() {
                return Err("cyclic replay path".into());
            }
        }
        let validated = transform_corrected_row(
            &self.batch.dir,
            entry,
            rejecting,
            row.clone(),
            &downstream,
            &output.step,
        )?;
        let url = self
            .steps
            .iter()
            .find_map(|step| match &step.kind {
                StepKind::DbOutput { url, .. } if step.name == output.step => Some(url),
                _ => None,
            })
            .ok_or("output connection missing")?;
        if execute {
            self.batch
                .replay(id, rejecting, row, &downstream, &output.step, url)?;
        }
        Ok(validated)
    }
}

fn replay_verified_entry(
    dir: &Path,
    entry: &RejectedEntry,
    rejecting_step: &crate::definition::StepDef,
    corrected: hoppin_core::data::Row,
    downstream: &[crate::definition::StepDef],
    output_step: &str,
    url: &str,
) -> Result<u64, String> {
    let reject_id = entry.id;
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if manifest.run_id.len() != 32
        || !manifest.run_id.bytes().all(|b| b.is_ascii_hexdigit())
        || manifest.outputs.len() != 1
    {
        return Err("invalid prepared run".into());
    }
    let output = &manifest.outputs[0];
    if output.step != output_step || connection_digest(url) != output.connection_digest {
        return Err("output connection differs from prepared run".into());
    }
    let original_marker = format!("{}:0", manifest.run_id);
    let original_identity = serde_json::to_string(&(&output.table, &output.digest, output.rows))
        .map_err(|e| e.to_string())?;
    if committed_identity(url, &original_marker)?.as_deref() != Some(&original_identity) {
        return Err("original output has not been committed".into());
    }
    let (schema, row) = transform_corrected_row(
        dir,
        entry,
        rejecting_step,
        corrected,
        downstream,
        output_step,
    )?;
    let keys = runtime()?.block_on(async {
        connect(url)
            .await?
            .primary_key(&output.table)
            .await
            .map_err(|e| e.to_string())
    })?;
    if keys.is_empty() {
        return Err("reject replay requires a target primary key".into());
    }
    for key in keys {
        let index = schema
            .index_of(&key)
            .ok_or_else(|| format!("primary key column `{key}` is missing"))?;
        if row.values[index].is_null() {
            return Err(format!("primary key column `{key}` is null"));
        }
    }
    let temp = dir.join(format!(
        ".reject-{reject_id}-{:016x}.tmp",
        fastrand::u64(..)
    ));
    let mut writer =
        crate::spill::DurableRowsWriter::create(&temp, &schema).map_err(|e| e.to_string())?;
    writer
        .write_row(&row)
        .and_then(|_| writer.finish())
        .map_err(|e| e.to_string())?;
    let expected = read_durable_rows(&temp, |_| Ok(())).map_err(|e| e.to_string())?;
    let digest: String = expected.digest.iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("reject-{reject_id}-{digest}.rows"));
    let link = std::fs::hard_link(&temp, &path);
    let _ = std::fs::remove_file(&temp);
    if let Err(error) = link
        && error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(error.to_string());
    }
    sync_directory(dir)?;
    let actual = read_durable_rows(&path, |_| Ok(())).map_err(|e| e.to_string())?;
    if actual != expected {
        return Err("rejected row was already prepared with different corrections".into());
    }
    append_captured_rows_checked(
        &path,
        url,
        &output.table,
        &format!("{}:reject:{reject_id}", manifest.run_id),
        Some((&digest, 1)),
    )
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredReject {
    id: u64,
    step: String,
    rejected: hoppin_core::data::Rejected,
    schema: Option<hoppin_core::data::Schema>,
    row: Option<String>,
}

/// Load one entry from a complete rejected-row journal.
fn read_rejected_entries_selected(
    dir: &Path,
    wanted: Option<u64>,
) -> Result<Vec<RejectedEntry>, String> {
    use std::io::BufRead;
    let manifest: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if manifest.rejected == 0 {
        return Ok(Vec::new());
    }
    let expected = manifest
        .reject_digest
        .as_ref()
        .ok_or("reject journal digest is missing")?;
    if file_digest(&dir.join("rejects.jsonl"))? != *expected {
        return Err("reject journal checksum mismatch".into());
    }
    let file = std::fs::File::open(dir.join("rejects.jsonl")).map_err(|e| e.to_string())?;
    let mut previous = 0;
    let mut found = Vec::new();
    for line in std::io::BufReader::new(file).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let record: StoredReject = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if record.id != previous + 1 {
            return Err("reject journal has missing or repeated IDs".into());
        }
        previous = record.id;
        let row = match record.row {
            Some(hex) => {
                if hex.len() % 2 != 0 || hex.len() > 256 * 1024 * 1024 {
                    return Err("invalid rejected row encoding".into());
                }
                let bytes = hex
                    .as_bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| {
                        let text = std::str::from_utf8(pair)
                            .map_err(|_| "invalid rejected row encoding")?;
                        u8::from_str_radix(text, 16).map_err(|_| "invalid rejected row encoding")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Some(crate::spill::decode(&bytes).ok_or("invalid rejected row")?)
            }
            None => None,
        };
        match (&record.schema, &row) {
            (Some(schema), Some(row)) if schema.fields.len() == row.values.len() => {}
            (None, None) => {}
            _ => return Err("rejected row does not match its schema".into()),
        }
        if wanted.is_none_or(|id| id == record.id) {
            found.push(RejectedEntry {
                id: record.id,
                step: record.step,
                rejected: record.rejected,
                schema: record.schema,
                row,
            });
        }
    }
    if previous != manifest.rejected {
        return Err("reject journal count does not match prepared run".into());
    }
    if file_digest(&dir.join("rejects.jsonl"))? != *expected {
        return Err("reject journal changed while reading".into());
    }
    Ok(found)
}

pub fn read_rejected_entries(dir: &Path) -> Result<Vec<RejectedEntry>, String> {
    read_rejected_entries_selected(dir, None)
}

pub fn read_rejected_entry(dir: &Path, wanted: u64) -> Result<RejectedEntry, String> {
    read_rejected_entries_selected(dir, Some(wanted))?
        .into_iter()
        .find(|entry| entry.id == wanted)
        .ok_or_else(|| format!("rejected row {wanted} not found"))
}

/// A prepared output. Connection settings are supplied again when resuming.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PreparedOutput {
    pub step: String,
    pub table: String,
    pub file: String,
    pub rows: u64,
    pub digest: String,
    pub connection_digest: String,
}

/// Metadata written only after all captured outputs have been validated.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PreparedRun {
    pub run_id: String,
    pub outputs: Vec<PreparedOutput>,
    pub rejected: u64,
    pub reject_digest: Option<String>,
    pub step_digests: std::collections::BTreeMap<String, String>,
    pub links: Vec<(String, String, String)>,
}

/// Materialize database output rows before applying any output.
pub fn prepare_captured_run(
    def: &PipelineDef,
    opts: &RunOptions,
    dir: &Path,
) -> Result<PreparedRun, String> {
    use std::io::Write as _;
    let plan = runner::plan(def, opts)?;
    if !plan.checkpoints.is_empty() {
        return Err("incremental inputs are not supported for captured runs".into());
    }
    for (name, endpoint) in &plan.inputs {
        let step = plan
            .steps
            .iter()
            .find(|step| &step.name == name)
            .ok_or("input step missing")?;
        if !matches!(endpoint, runner::Endpoint::File(_))
            || !matches!(
                step.kind,
                StepKind::CsvInput { .. } | StepKind::ExcelInput { .. }
            )
        {
            return Err(format!(
                "step `{name}`: captured runs require local CSV or Excel input"
            ));
        }
    }
    for step in &plan.steps {
        if step.kind.writes() && !matches!(step.kind, StepKind::DbOutput { .. }) {
            return Err(format!("step `{}` has side effects", step.name));
        }
    }
    if plan.outputs.is_empty() {
        return Err("captured run requires a database output".into());
    }
    let mut outputs = Vec::new();
    let mut files = std::collections::HashMap::new();
    for (index, (name, endpoint)) in plan.outputs.iter().enumerate() {
        let step = plan
            .steps
            .iter()
            .find(|step| &step.name == name)
            .ok_or("output step missing")?;
        let StepKind::DbOutput {
            mode: None,
            truncate: false,
            stage: None,
            stage_url: None,
            ..
        } = &step.kind
        else {
            return Err(format!(
                "step `{name}`: captured runs require append database outputs"
            ));
        };
        let runner::Endpoint::Db { url, what } = endpoint else {
            return Err(format!("step `{name}` is not a database output"));
        };
        if !url.starts_with("sqlite:")
            && !url.starts_with("postgres:")
            && !url.starts_with("postgresql:")
            && !url.starts_with("mysql:")
        {
            return Err(format!(
                "step `{name}` requires SQLite, PostgreSQL or MySQL"
            ));
        }
        let file = format!("output-{index}.rows");
        files.insert(name.clone(), dir.join(&file));
        outputs.push(PreparedOutput {
            step: name.clone(),
            table: what.clone(),
            file,
            rows: 0,
            digest: String::new(),
            connection_digest: connection_digest(url),
        });
    }
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
        .create(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let parent = dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    sync_directory(parent)?;
    let mut capture_opts = opts.clone();
    capture_opts.capture = Some(std::sync::Arc::new(Capture::durable_outputs(files)));
    capture_opts.state_file = None;
    capture_opts.reject_file = Some(dir.join("rejects.csv"));
    let result = runner::run(def, &capture_opts)?;
    for output in &mut outputs {
        let info =
            read_durable_rows(&dir.join(&output.file), |_| Ok(())).map_err(|e| e.to_string())?;
        output.rows = info.rows;
        output.digest = info.digest.iter().map(|b| format!("{b:02x}")).collect();
    }
    let step_digests = plan
        .steps
        .iter()
        .filter_map(|step| step_digest(step).map(|digest| (step.name.clone(), digest)))
        .collect();
    let prepared = PreparedRun {
        run_id: format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..)),
        outputs,
        rejected: result.report.rejected,
        reject_digest: if result.report.rejected > 0 {
            Some(file_digest(&dir.join("rejects.jsonl"))?)
        } else {
            None
        },
        step_digests,
        links: plan
            .links
            .iter()
            .map(|link| {
                (
                    link.from.clone(),
                    link.to.clone(),
                    link.when.name().to_string(),
                )
            })
            .collect(),
    };
    let bytes = serde_json::to_vec_pretty(&prepared).map_err(|e| e.to_string())?;
    sync_directory(dir)?;
    let path = dir.join("ready.json");
    let temporary = dir.join("ready.json.tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    #[cfg(feature = "fault-injection")]
    hold("ready", ":0")?;
    std::fs::rename(&temporary, &path).map_err(|e| e.to_string())?;
    sync_directory(dir)?;
    Ok(prepared)
}

/// Holds the process at a named point until the test lets it go on or kills
/// it (`formal/quint`). `HOPPIN_TEST_STEPS` names a directory: the
/// n-th point is written to `n` there, and `n.go` lets the process go on.
#[cfg(feature = "fault-injection")]
pub(crate) fn hold(point: &str, marker: &str) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static POINT: AtomicU64 = AtomicU64::new(0);
    let Some(dir) = std::env::var_os("HOPPIN_TEST_STEPS") else {
        return Ok(());
    };
    let dir = Path::new(&dir);
    let n = POINT.fetch_add(1, Ordering::Relaxed);
    let output = marker.rsplit(':').next().unwrap_or_default();
    let temporary = dir.join(format!("{n}.tmp"));
    std::fs::write(&temporary, format!("{point} {output}"))
        .and_then(|_| std::fs::rename(&temporary, dir.join(n.to_string())))
        .map_err(|e| e.to_string())?;
    let go = dir.join(format!("{n}.go"));
    while !go.exists() {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), String> {
    std::fs::File::open(path)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| format!("cannot sync {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn connection_digest(url: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn file_digest(path: &Path) -> Result<String, String> {
    use sha2::Digest;
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = sha2::Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub(crate) fn step_digest(step: &crate::definition::StepDef) -> Option<String> {
    let def = PipelineDef {
        name: "replay-step".into(),
        description: None,
        tags: Vec::new(),
        fail_on_rejected: false,
        accept_findings: Vec::new(),
        parameters: Vec::new(),
        functions: Vec::new(),
        function_files: Vec::new(),
        steps: vec![step.clone()],
        hops: Vec::new(),
        distribute: Default::default(),
        layout: Vec::new(),
        canvas_notes: Vec::new(),
        setting_notes: Vec::new(),
        source_comments: Vec::new(),
    };
    let text = def.to_toml();
    let parsed = crate::definition::parse(&text).ok()?;
    if parsed.steps.first()?.kind != step.kind {
        return None;
    }
    Some(connection_digest(&text))
}

/// Apply the outputs of a complete prepared run with caller-supplied connections.
pub fn apply_captured_run(
    dir: &Path,
    connections: &std::collections::HashMap<String, String>,
) -> Result<Vec<u64>, String> {
    let bytes = std::fs::read(dir.join("ready.json")).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!(
                "{} has no saved run (no ready.json): either it is not a run directory, or the \
                 run stopped before its outputs were captured and nothing was written; start it \
                 again with `--recoverable` and a new directory",
                dir.display()
            )
        } else {
            e.to_string()
        }
    })?;
    let run: PreparedRun = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if run.run_id.len() != 32
        || !run.run_id.bytes().all(|c| c.is_ascii_hexdigit())
        || run.outputs.is_empty()
    {
        return Err("invalid prepared run identifier or outputs".into());
    }
    if run.rejected > 0 {
        read_rejected_entry(dir, 1)?;
    }
    let mut names = std::collections::HashSet::new();
    for (index, output) in run.outputs.iter().enumerate() {
        if output.file != format!("output-{index}.rows") || !names.insert(&output.step) {
            return Err("invalid or repeated prepared output".into());
        }
        let url = connections
            .get(&output.step)
            .ok_or_else(|| format!("missing connection for step `{}`", output.step))?;
        if connection_digest(url) != output.connection_digest {
            return Err(format!("connection for step `{}` changed", output.step));
        }
        let info =
            read_durable_rows(&dir.join(&output.file), |_| Ok(())).map_err(|e| e.to_string())?;
        let digest: String = info.digest.iter().map(|b| format!("{b:02x}")).collect();
        if info.rows != output.rows || digest != output.digest {
            return Err(format!("captured rows for step `{}` changed", output.step));
        }
    }
    let mut applied = Vec::new();
    for (index, output) in run.outputs.iter().enumerate() {
        let marker = format!("{}:{index}", run.run_id);
        #[cfg(feature = "fault-injection")]
        hold("look", &marker)?;
        let url = connections.get(&output.step).expect("validated");
        applied.push(append_captured_rows_checked(
            &dir.join(&output.file),
            url,
            &output.table,
            &marker,
            Some((&output.digest, output.rows)),
        )?);
    }
    Ok(applied)
}

fn committed_identity(url: &str, marker: &str) -> Result<Option<String>, String> {
    runtime()?.block_on(async {
        let mut db = connect(url).await?;
        crate::db_step::recovery_ledger(&mut db).await?;
        let sql = format!(
            "SELECT identity FROM hoppin_recovery_commits WHERE marker = {}",
            db.dialect().quote_str(marker)
        );
        let rows = db
            .query_text(&sql)
            .await
            .map_err(|error| error.to_string())?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => row
                .first()
                .and_then(Clone::clone)
                .map(Some)
                .ok_or_else(|| "invalid recovery ledger record".into()),
            _ => Err("duplicate recovery ledger records".into()),
        }
    })
}

/// Count rejections that have no committed correction in the output database.
/// Return IDs whose correction and marker are committed in the output.
pub fn resolved_rejections(
    dir: &Path,
    connections: &std::collections::HashMap<String, String>,
) -> Result<std::collections::HashSet<u64>, String> {
    let run: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if run.outputs.len() != 1 {
        return Err("resolution status requires a single output".into());
    }
    if run.run_id.len() != 32 || !run.run_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid prepared run ID".into());
    }
    if run.rejected > 0 {
        read_rejected_entry(dir, 1)?;
    }
    let output = &run.outputs[0];
    let url = connections
        .get(&output.step)
        .ok_or("missing output connection")?;
    if connection_digest(url) != output.connection_digest {
        return Err("output connection differs from prepared run".into());
    }
    let prefix = format!("{}:reject:", run.run_id);
    runtime()?.block_on(async {
        let mut db = connect(url).await?;
        crate::db_step::recovery_ledger(&mut db).await?;
        let sql = format!(
            "SELECT marker, identity FROM hoppin_recovery_commits WHERE marker LIKE {}",
            db.dialect().quote_str(&format!("{prefix}%"))
        );
        let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
        let mut result = std::collections::HashSet::new();
        for row in rows {
            let [Some(marker), Some(identity)] = row.as_slice() else {
                return Err("invalid correction record".into());
            };
            let suffix = marker
                .strip_prefix(&prefix)
                .ok_or("invalid correction marker")?;
            let id: u64 = suffix.parse().map_err(|_| "invalid correction marker")?;
            if id == 0 || id > run.rejected || id.to_string() != suffix || !result.insert(id) {
                return Err("invalid correction marker".into());
            }
            let (table, digest, count): (String, String, u64) =
                serde_json::from_str(identity).map_err(|_| "invalid correction record")?;
            if table != output.table
                || digest.len() != 64
                || !digest.bytes().all(|b| b.is_ascii_hexdigit())
                || count != 1
            {
                return Err("invalid correction record".into());
            }
        }
        Ok(result)
    })
}

/// Count rejections that have no committed correction in the output database.
pub fn remaining_rejections(
    dir: &Path,
    connections: &std::collections::HashMap<String, String>,
) -> Result<u64, String> {
    let run: PreparedRun =
        serde_json::from_slice(&std::fs::read(dir.join("ready.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if run.outputs.len() != 1 || run.rejected == 0 {
        return Ok(run.rejected);
    }
    Ok(run.rejected - resolved_rejections(dir, connections)?.len() as u64)
}

/// Append a previously captured output to SQLite or PostgreSQL.
///
/// `marker` identifies one immutable output of one run and must be reused
/// only for that output. The marker and rows commit in the same transaction.
/// A previously committed marker succeeds only when the target and captured
/// content match the original output.
pub fn append_captured_rows(
    path: &Path,
    url: &str,
    table: &str,
    marker: &str,
) -> Result<u64, String> {
    append_captured_rows_checked(path, url, table, marker, None)
}

fn append_captured_rows_checked(
    path: &Path,
    url: &str,
    table: &str,
    marker: &str,
    expected: Option<(&str, u64)>,
) -> Result<u64, String> {
    if marker.is_empty() {
        return Err("recovery marker must not be empty".into());
    }
    let info = read_durable_rows(path, |_| Ok(())).map_err(|error| error.to_string())?;
    let digest = info
        .digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if expected
        .is_some_and(|(expected_digest, rows)| expected_digest != digest || rows != info.rows)
    {
        return Err("captured output differs from prepared run".into());
    }
    let identity = serde_json::to_string(&(table, digest, info.rows)).map_err(|e| e.to_string())?;
    if let Some(existing) = committed_identity(url, marker)? {
        return if existing == identity {
            Ok(info.rows)
        } else {
            Err("recovery marker belongs to a different output".into())
        };
    }
    #[cfg(feature = "fault-injection")]
    hold("write", marker)?;
    let mut writer = DbWriter::start_with_identity(
        url,
        table,
        Write::default(),
        "recoverable output",
        Some((marker.to_owned(), identity.clone())),
    );
    if writer.begin(&info.schema).is_err() {
        return Err(writer.failure());
    }
    let mut write_failed = false;
    let rows = read_durable_rows(path, |row| {
        writer.write(row).map_err(|error| {
            write_failed = true;
            std::io::Error::other(error)
        })
    });
    #[cfg(feature = "fault-injection")]
    if rows.as_ref().is_ok_and(|current| current == &info)
        && marker.contains(":reject:")
        && let Some(path) = std::env::var_os("HOPPIN_TEST_REJECT_PREPARED")
    {
        if writer.prepare().is_err() {
            return Err(writer.failure());
        }
        std::fs::write(path, b"prepared").map_err(|error| error.to_string())?;
        loop {
            std::thread::park();
        }
    }
    #[cfg(feature = "fault-injection")]
    if rows.as_ref().is_ok_and(|current| current == &info) && writer.prepare().is_ok() {
        hold("transaction", marker)?;
    }
    match rows {
        Ok(current) if current == info => match writer.commit() {
            Ok(rows) => {
                #[cfg(feature = "fault-injection")]
                if marker.contains(":reject:")
                    && let Some(path) = std::env::var_os("HOPPIN_TEST_REJECT_COMMITTED")
                {
                    std::fs::write(path, b"committed").map_err(|error| error.to_string())?;
                    loop {
                        std::thread::park();
                    }
                }
                Ok(rows)
            }
            Err(error) => match committed_identity(url, marker) {
                Ok(Some(existing)) if existing == identity => Ok(info.rows),
                Ok(Some(_)) => Err("recovery marker belongs to a different output".into()),
                _ => Err(error),
            },
        },
        Ok(_) => {
            writer.abort();
            Err("captured output changed while reading".into())
        }
        // The database side stopped taking rows: its reason is the one to
        // report.
        Err(_) if write_failed => {
            let reason = writer.failure();
            match committed_identity(url, marker) {
                Ok(Some(existing)) if existing == identity => Ok(info.rows),
                Ok(Some(_)) => Err("recovery marker belongs to a different output".into()),
                _ => Err(reason),
            }
        }
        Err(error) => {
            writer.abort();
            Err(format!("cannot read captured output: {error}"))
        }
    }
}
