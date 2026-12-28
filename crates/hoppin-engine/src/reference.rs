//! Portable, typed immutable reference snapshots. No catalog service is needed
//! to execute a pipeline pinned to a snapshot file and its SHA-256 digest.
use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, SourceVersion, Value,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeSet,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
const HEADER_BYTES: usize = 1024 * 1024;
const ROW_BYTES: usize = 16 * 1024 * 1024;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub format: u32,
    pub reference: String,
    pub version: String,
    pub columns: Vec<Column>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Input {
    pub file: String,
    pub reference: String,
    pub version: String,
    pub sha256: String,
    #[serde(default)]
    pub columns: Vec<Column>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Output {
    pub file: String,
    pub reference: String,
    pub version: String,
}
fn problem(s: impl Into<String>) -> DataError {
    DataError::new(Location::default(), s)
}
pub fn identity(reference: &str, version: &str) -> Result<(), String> {
    if reference.trim().is_empty()
        || reference.len() > 256
        || version.trim().is_empty()
        || version.len() > 128
        || reference
            .chars()
            .chain(version.chars())
            .any(char::is_control)
    {
        return Err(
            "reference name/version must be nonempty bounded text without control characters"
                .into(),
        );
    }
    Ok(())
}
impl Input {
    pub fn validate(&self) -> Result<(), String> {
        identity(&self.reference, &self.version)?;
        if self.file.trim().is_empty() {
            return Err("reference-input needs a local file".into());
        }
        if !self.sha256.contains("${") {
            digest_bytes(&self.sha256)?;
        }
        if !self.columns.is_empty() {
            Header {
                format: 1,
                reference: self.reference.clone(),
                version: self.version.clone(),
                columns: self.columns.clone(),
            }
            .schema()?;
        }
        Ok(())
    }
}
impl Output {
    pub fn validate(&self) -> Result<(), String> {
        identity(&self.reference, &self.version)?;
        if self.file.trim().is_empty() {
            return Err("reference-output needs a local file".into());
        }
        Ok(())
    }
}
pub fn digest_bytes(text: &str) -> Result<[u8; 32], String> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("reference sha256 must contain 64 hexadecimal digits".into());
    }
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}
impl Header {
    pub fn schema(&self) -> Result<Schema, String> {
        identity(&self.reference, &self.version)?;
        if self.format != 1 || self.columns.is_empty() || self.columns.len() > 2048 {
            return Err("reference format must be 1 with 1..2048 columns".into());
        }
        let mut seen = BTreeSet::new();
        let mut fields = Vec::new();
        for c in &self.columns {
            if c.name.is_empty()
                || c.name.chars().count() > 512
                || c.name.chars().any(char::is_control)
                || !seen.insert(&c.name)
                || c.data_type.len() > 64
            {
                return Err("reference column names must be bounded, nonempty and unique".into());
            }
            fields.push(Field::new(
                &c.name,
                crate::definition::parse_type(&c.data_type)?,
            ));
        }
        Ok(Schema::new(fields))
    }
}
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum Frame<'a> {
    Row {
        row: u64,
        values: Vec<Option<Cow<'a, str>>>,
    },
    End {
        rows: u64,
    },
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum OwnedFrame {
    Row {
        row: u64,
        values: Vec<Option<String>>,
    },
    End {
        rows: u64,
    },
}
struct Limited<'a, W> {
    inner: &'a mut W,
    remaining: usize,
}
impl<W: Write> Write for Limited<'_, W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.len() > self.remaining {
            return Err(io::Error::other(
                "reference JSON frame exceeds its byte limit",
            ));
        }
        self.inner.write_all(b)?;
        self.remaining -= b.len();
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
fn line<W: Write, T: Serialize>(writer: &mut W, value: &T, limit: usize) -> Result<(), String> {
    serde_json::to_writer(
        &mut Limited {
            inner: writer,
            remaining: limit.saturating_sub(1),
        },
        value,
    )
    .map_err(|e| e.to_string())?;
    writer.write_all(b"\n").map_err(|e| e.to_string())
}
/// Writes a header, typed records and a required terminal count. The enclosing
/// file output is staged and cannot be published after a writer error.
pub struct SnapshotWriter<W> {
    inner: W,
    reference: String,
    version: String,
    schema: Option<Schema>,
    rows: u64,
    finished: bool,
    failed: bool,
}
impl<W: Write> SnapshotWriter<W> {
    pub fn new(inner: W, reference: String, version: String) -> Result<Self, String> {
        identity(&reference, &version)?;
        Ok(Self {
            inner,
            reference,
            version,
            schema: None,
            rows: 0,
            finished: false,
            failed: false,
        })
    }
    pub fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        if self.schema.is_some() || self.failed || self.finished {
            self.failed = true;
            return Err("reference writer already started or failed".into());
        }
        let header = Header {
            format: 1,
            reference: self.reference.clone(),
            version: self.version.clone(),
            columns: schema
                .fields
                .iter()
                .map(|f| Column {
                    name: f.name.clone(),
                    data_type: f.ty.to_string(),
                })
                .collect(),
        };
        if let Err(e) = header.schema() {
            self.failed = true;
            return Err(e);
        }
        let result = line(&mut self.inner, &header, HEADER_BYTES);
        if result.is_err() {
            self.failed = true;
        } else {
            self.schema = Some(schema.clone());
        }
        result
    }
    fn write_row(&mut self, row: &Row) -> Result<(), String> {
        let schema = self
            .schema
            .as_ref()
            .ok_or("reference writer has no schema")?;
        if self.failed || self.finished {
            return Err("reference writer failed or finished".into());
        }
        if row.values.len() != schema.len() {
            return Err("reference row width differs from its declared schema".into());
        }
        let mut values = Vec::with_capacity(row.values.len());
        for (value, field) in row.values.iter().zip(&schema.fields) {
            if value.is_null() {
                values.push(None);
                continue;
            }
            let text = match value {
                Value::Text(s) | Value::Decimal(s) => Cow::Borrowed(s.as_str()),
                _ => Cow::Owned(value.to_string()),
            };
            let valid = match (value, field.ty) {
                (Value::Text(_), DataType::String) => true,
                (Value::Bool(_), DataType::Boolean) | (Value::Int(_), DataType::Integer) => true,
                (Value::Float(f), DataType::Float) => f.is_finite(),
                (Value::Decimal(_), DataType::Decimal { .. })
                | (Value::Date(_), DataType::Date)
                | (Value::Timestamp(_), DataType::Timestamp) => {
                    crate::transform::cast(&Value::Text(text.to_string()), field.ty)
                        .is_ok_and(|v| v == *value)
                }
                _ => false,
            };
            if !valid {
                return Err(format!(
                    "reference row {}, column {} does not fit its declared type {}",
                    row.row, field.name, field.ty
                ));
            }
            values.push(Some(text));
        }
        line(
            &mut self.inner,
            &Frame::Row {
                row: row.row,
                values,
            },
            ROW_BYTES,
        )?;
        self.rows = self
            .rows
            .checked_add(1)
            .ok_or("reference row count overflow")?;
        Ok(())
    }
    pub fn write(&mut self, row: &Row) -> Result<(), String> {
        let result = self.write_row(row);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    pub fn finish(&mut self) -> Result<(), String> {
        if self.failed || self.finished || self.schema.is_none() {
            self.failed = true;
            return Err("reference writer failed, finished or has no schema".into());
        }
        let result = line(&mut self.inner, &Frame::End { rows: self.rows }, ROW_BYTES)
            .and_then(|()| self.inner.flush().map_err(|e| e.to_string()));
        if result.is_err() {
            self.failed = true;
        } else {
            self.finished = true;
        }
        result
    }
    pub fn into_inner(self) -> Result<W, String> {
        if !self.finished || self.failed {
            return Err("unfinished reference cannot be published".into());
        }
        Ok(self.inner)
    }
}
struct HashingFile {
    file: File,
    hash: Sha256,
    bytes: u64,
}
impl Read for HashingFile {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(b)?;
        self.hash.update(&b[..n]);
        self.bytes = self.bytes.saturating_add(n as u64);
        Ok(n)
    }
}
fn file_hash(file: &mut File) -> Result<([u8; 32], u64), String> {
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut bytes = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        bytes = bytes
            .checked_add(n as u64)
            .ok_or("reference file length overflow")?;
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    Ok((hash.finalize().into(), bytes))
}
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let (digest, bytes) = file_hash(&mut f)?;
    Ok((digest.iter().map(|v| format!("{v:02x}")).collect(), bytes))
}
fn read_line<R: BufRead>(input: &mut R, buf: &mut Vec<u8>, limit: usize) -> Result<bool, String> {
    buf.clear();
    let n = input
        .take(limit as u64 + 1)
        .read_until(b'\n', buf)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(false);
    }
    if n > limit || buf.last() != Some(&b'\n') {
        return Err("reference frame is oversized or truncated".into());
    }
    Ok(true)
}
pub struct Source {
    input: BufReader<HashingFile>,
    schema: Schema,
    header: Header,
    expected: [u8; 32],
    digest: String,
    bytes: u64,
    rows: u64,
    done: bool,
    verified: bool,
    path: PathBuf,
    line: Vec<u8>,
}
impl Source {
    pub fn open(path: &Path, options: &Input) -> Result<Self, String> {
        options.validate()?;
        let expected = digest_bytes(&options.sha256)?;
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (actual, bytes) = file_hash(&mut file)?;
        if actual != expected {
            return Err(
                "reference content checksum differs from its pinned sha256; output withheld".into(),
            );
        }
        let mut input = BufReader::new(HashingFile {
            file,
            hash: Sha256::new(),
            bytes: 0,
        });
        let mut line = Vec::new();
        if !read_line(&mut input, &mut line, HEADER_BYTES)? {
            return Err("reference snapshot has no header".into());
        }
        let header: Header =
            serde_json::from_slice(&line).map_err(|e| format!("invalid reference header: {e}"))?;
        let schema = header.schema()?;
        if header.reference != options.reference || header.version != options.version {
            return Err("reference identity/version differs from the pinned input".into());
        }
        if !options.columns.is_empty() {
            let expected = Header {
                columns: options.columns.clone(),
                ..header.clone()
            }
            .schema()?;
            if expected != schema {
                return Err("reference columns differ from the declared input schema".into());
            }
        }
        Ok(Self {
            input,
            schema,
            header,
            expected,
            digest: options.sha256.to_ascii_lowercase(),
            bytes,
            rows: 0,
            done: false,
            verified: true,
            path: path.into(),
            line,
        })
    }
    pub fn header(&self) -> &Header {
        &self.header
    }
    fn next_row(&mut self) -> Result<Option<Item>, String> {
        if !self.verified {
            return Err("reference read has already failed".into());
        }
        if self.done {
            return Ok(None);
        }
        if !read_line(&mut self.input, &mut self.line, ROW_BYTES)? {
            return Err("reference snapshot is missing its terminal row count".into());
        }
        let frame: OwnedFrame = serde_json::from_slice(&self.line)
            .map_err(|e| format!("invalid reference record: {e}"))?;
        match frame {
            OwnedFrame::Row { row, values } => {
                if values.len() != self.schema.len() {
                    return Err("reference row width differs from its schema".into());
                }
                let values=values.into_iter().zip(&self.schema.fields).map(|(v,f)|match v {None=>Ok(Value::Null),Some(s)=>{
                    let value=crate::transform::cast(&Value::Text(s),f.ty).map_err(|_|format!("reference row {row}, column {} violates its declared type {}",f.name,f.ty))?;
                    if matches!(value,Value::Float(n) if !n.is_finite()){return Err("reference floats must be finite".into());}Ok(value)
                }}).collect::<Result<Vec<_>,String>>()?;
                self.rows = self
                    .rows
                    .checked_add(1)
                    .ok_or("reference row count overflow")?;
                Ok(Some(Item::Row(Row { row, values })))
            }
            OwnedFrame::End { rows } => {
                if rows != self.rows {
                    return Err("reference terminal row count differs from the records read".into());
                }
                let mut byte = [0u8; 1];
                if self.input.read(&mut byte).map_err(|e| e.to_string())? != 0 {
                    return Err("reference snapshot has trailing data".into());
                }
                let actual: [u8; 32] = self.input.get_ref().hash.clone().finalize().into();
                if actual != self.expected || self.input.get_ref().bytes != self.bytes {
                    self.verified = false;
                    return Err("reference changed while reading; output withheld".into());
                }
                self.done = true;
                Ok(None)
            }
        }
    }
}
impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }
    fn name(&self) -> String {
        self.path.display().to_string()
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let result = self.next_row();
        if result.is_err() {
            self.verified = false;
        }
        result.map_err(problem)
    }
    fn reference_version(&self) -> Option<SourceVersion> {
        Some(SourceVersion {
            reference: self.header.reference.clone(),
            version: self.header.version.clone(),
            sha256: self.digest.clone(),
            bytes: self.bytes,
            rows: self.rows,
            complete: self.done,
            verified: self.verified,
            columns: self
                .header
                .columns
                .iter()
                .map(|c| (c.name.clone(), c.data_type.clone()))
                .collect(),
        })
    }
}
/// One use of a pinned snapshot, scoped to a workflow path and pipeline step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceUse {
    pub scope: Vec<String>,
    pub pipeline: String,
    pub step: String,
    #[serde(flatten)]
    pub data: SourceVersion,
}
#[derive(Debug, Default)]
struct TraceEntries {
    uses: Vec<ReferenceUse>,
    bytes: usize,
}
#[derive(Debug)]
pub struct ReferenceTrace {
    entries: Arc<Mutex<TraceEntries>>,
    scope: Vec<String>,
    groups: Vec<Arc<Mutex<Vec<usize>>>>,
}
impl Default for ReferenceTrace {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
            scope: Vec::new(),
            groups: vec![Arc::default()],
        }
    }
}
impl ReferenceTrace {
    /// A new run group sharing the parent trace without changing its path.
    pub fn fork(&self) -> Self {
        let mut groups = self.groups.clone();
        groups.push(Arc::default());
        Self {
            entries: Arc::clone(&self.entries),
            scope: self.scope.clone(),
            groups,
        }
    }
    pub fn child(&self, name: &str) -> Self {
        let mut scope = self.scope.clone();
        scope.push(name.into());
        let mut groups = self.groups.clone();
        groups.push(Arc::default());
        Self {
            groups,
            entries: Arc::clone(&self.entries),
            scope,
        }
    }
    pub fn snapshot(&self) -> Vec<ReferenceUse> {
        let mut ids = self
            .groups
            .last()
            .expect("reference group")
            .lock()
            .unwrap()
            .clone();
        ids.sort_unstable();
        self.selected(&ids)
    }
    pub(crate) fn begin(
        &self,
        pipeline: &str,
        step: &str,
        data: SourceVersion,
    ) -> Result<usize, String> {
        let estimate = 1024usize
            .saturating_add(data.reference.len())
            .saturating_add(data.version.len())
            .saturating_add(pipeline.len())
            .saturating_add(step.len())
            .saturating_add(self.scope.iter().map(String::len).sum::<usize>())
            .saturating_add(
                data.columns
                    .iter()
                    .map(|(a, b)| a.len().saturating_add(b.len()).saturating_add(64))
                    .sum::<usize>(),
            )
            .saturating_mul(2)
            .saturating_add(self.groups.len() * 8);
        let mut entries = self.entries.lock().unwrap();
        if entries.uses.len() >= 10000 || entries.bytes.saturating_add(estimate) > 16 * 1024 * 1024
        {
            return Err("reference provenance exceeds 10000 uses or its estimated 16 MiB budget; output withheld".into());
        }
        let id = entries.uses.len();
        entries.bytes += estimate;
        entries.uses.push(ReferenceUse {
            scope: self.scope.clone(),
            pipeline: pipeline.into(),
            step: step.into(),
            data,
        });
        drop(entries);
        for group in &self.groups {
            group.lock().unwrap().push(id);
        }
        Ok(id)
    }
    pub(crate) fn update(&self, id: usize, data: SourceVersion) {
        if let Some(entry) = self.entries.lock().unwrap().uses.get_mut(id) {
            entry.data = data;
        }
    }
    pub(crate) fn selected(&self, ids: &[usize]) -> Vec<ReferenceUse> {
        let entries = self.entries.lock().unwrap();
        ids.iter()
            .filter_map(|&i| entries.uses.get(i).cloned())
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_budget_fails_explicitly_without_recording_an_unbounded_entry() {
        let trace = ReferenceTrace::default();
        let data = SourceVersion {
            reference: "a".into(),
            version: "v1".into(),
            sha256: "0".repeat(64),
            bytes: 0,
            rows: 0,
            complete: false,
            verified: true,
            columns: vec![("id".into(), "string".into())],
        };
        let mut count = 0;
        loop {
            match trace.begin("p", "master", data.clone()) {
                Ok(_) => count += 1,
                Err(e) => {
                    assert!(e.contains("budget"));
                    break;
                }
            }
        }
        assert!(count > 100 && count < 10000);
        assert_eq!(trace.snapshot().len(), count);
    }
}
