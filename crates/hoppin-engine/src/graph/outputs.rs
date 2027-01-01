//! The outputs at the end of a segment.

use super::*;

/// A file output that hands back what is left to commit.
pub(super) trait FileOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError>;
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError>;
    fn finish(&mut self) -> Result<(), DataError>;
    fn pending(&mut self) -> Option<Pending>;

    /// A function that turns rows into this output's bytes, for another
    /// thread; [`FileOut::append`] writes them. `None` when encoding and
    /// writing are one.
    fn encoder(&self) -> Option<super::threaded::MakeEncode> {
        None
    }

    /// Writes the bytes of at least one row from [`FileOut::encoder`].
    fn append(&mut self, _bytes: &[u8]) -> Result<(), DataError> {
        unreachable!("an output without an encoder")
    }

    /// Reports a write that failed after [`FileOut::write`] had returned,
    /// when the run is failing for another reason.
    fn settle(&mut self) -> Result<(), DataError> {
        Ok(())
    }

    /// [`FileOut::write`] for a row that is no longer needed: a rejected one
    /// comes back with the reason.
    fn write_owned(&mut self, row: Row) -> Result<Option<(Row, String)>, DataError> {
        Ok(self.write(&row)?.map(|reason| (row, reason)))
    }
}

/// An error writing `path`, so a full disk says which file it was.
fn named(path: &std::path::Path, e: impl std::fmt::Display) -> DataError {
    DataError::new(Location::default(), format!("{}: {e}", path.display()))
}

pub(super) struct CsvOut(pub(super) Option<CsvSink<CsvTarget>>);

/// A CSV file; names ending in `.gz` are written with gzip.
pub(super) enum CsvTarget {
    Plain(OutputFile),
    Gzip(Box<flate2::write::GzEncoder<OutputFile>>),
}

impl CsvTarget {
    pub(super) fn new(file: OutputFile) -> Self {
        let gzip = file
            .target()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"));
        if gzip {
            CsvTarget::Gzip(Box::new(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::default(),
            )))
        } else {
            CsvTarget::Plain(file)
        }
    }
}

impl std::io::Write for CsvTarget {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            CsvTarget::Plain(f) => f.write(buf),
            CsvTarget::Gzip(f) => f.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            CsvTarget::Plain(f) => f.flush(),
            CsvTarget::Gzip(f) => f.flush(),
        }
    }
}

impl FileOut for CsvOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        RecordSink::begin(self.0.as_mut().expect("open"), schema)
    }
    fn encoder(&self) -> Option<super::threaded::MakeEncode> {
        let lines = self.0.as_ref().expect("open").lines();
        Some(Box::new(move || {
            let mut lines = lines.sink();
            Box::new(move |rows| {
                for row in rows {
                    if let Some(reason) = RecordSink::write(&mut lines, row)? {
                        return Err(DataError::new(Location::default(), reason));
                    }
                }
                Ok(lines.take_lines())
            })
        }))
    }
    fn append(&mut self, bytes: &[u8]) -> Result<(), DataError> {
        self.0.as_mut().expect("open").append(bytes)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        RecordSink::write(self.0.as_mut().expect("open"), row)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        let sink = self.0.as_mut().expect("open");
        RecordSink::finish(sink)?;
        // Write the gzip trailer while an error can still be reported.
        match sink.get_mut() {
            CsvTarget::Plain(_) => Ok(()),
            CsvTarget::Gzip(f) => f
                .try_finish()
                .map_err(|e| DataError::new(Location::default(), e.to_string())),
        }
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.take().map(|s| {
            Pending::File(match s.into_inner() {
                CsvTarget::Plain(f) => f,
                CsvTarget::Gzip(f) => f.finish().expect("finished already"),
            })
        })
    }
}

pub(super) struct JsonOut(pub(super) crate::json::JsonWriter, pub(super) PathBuf);

impl FileOut for JsonOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema).map_err(|e| named(&self.1, e))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| named(&self.1, e))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish().map_err(|e| named(&self.1, e))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

pub(super) struct JsonBlockFileOut(pub(super) crate::reliability::BlockFile);

impl FileOut for JsonBlockFileOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|_| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish()
    }
    fn pending(&mut self) -> Option<Pending> {
        let files = self.0.take_files();
        (!files.is_empty()).then(|| Pending::Files(files))
    }
}

pub(super) struct JsonGroupFileOut(pub(super) crate::json_group::JsonFile);

impl FileOut for JsonGroupFileOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|_| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish()
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

/// The writer and the step name (for template errors).
pub(super) struct XmlOut(pub(super) crate::xml_out::XmlWriter, pub(super) String);

impl FileOut for XmlOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .begin(schema)
            .map_err(|e| DataError::new(Location::default(), format!("step `{}`: {e}", self.1)))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
            .finish()
            .map_err(|e| DataError::new(Location::default(), e.to_string()))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

/// Rows kept in memory (`RunOptions::capture`); nothing to commit.
pub(super) struct DurableOut {
    pub(super) capture: Arc<crate::runner::Capture>,
    pub(super) writer: Option<crate::spill::DurableRowsWriter>,
}

impl FileOut for DurableOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        *self.capture.schema.lock().expect("capture") = Some(schema.clone());
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.writer
            .as_mut()
            .expect("open")
            .write_row(row)
            .map_err(|error| DataError::new(Location::default(), error.to_string()))?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.writer
            .take()
            .expect("open")
            .finish()
            .map_err(|error| DataError::new(Location::default(), error.to_string()))
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

pub(super) struct MemOut(
    pub(super) Arc<crate::runner::Capture>,
    pub(super) Vec<Vec<Value>>,
);

impl MemOut {
    /// Sends the rows so far to a streaming capture's reader.
    pub(super) fn send(&mut self) -> Result<(), DataError> {
        let Some((to, _)) = &self.0.stream else {
            return Ok(());
        };
        if self.1.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.1);
        to.send(crate::runner::Captured::Rows(rows))
            .map_err(|_| DataError::new(Location::default(), "the reader stopped reading rows"))
    }
}

impl FileOut for MemOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        if let Some((to, _)) = &self.0.stream {
            return to
                .send(crate::runner::Captured::Schema(schema.clone()))
                .map_err(|_| {
                    DataError::new(Location::default(), "the reader stopped reading rows")
                });
        }
        *self.0.schema.lock().expect("capture") = Some(schema.clone());
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        match &self.0.stream {
            Some((_, chunk)) => {
                self.1.push(row.values.clone());
                if self.1.len() >= *chunk {
                    self.send()?;
                }
            }
            None => self
                .0
                .rows
                .lock()
                .expect("capture")
                .push(row.values.clone()),
        }
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.send()
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

/// A size-limited typed capture; no output file is committed.
pub(super) struct BoundedOut(pub(super) Arc<crate::runner::BoundedCapture>);

impl FileOut for BoundedOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema);
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.keep(row)?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        None
    }
}

pub(super) struct ParquetOut(pub(super) crate::parquet::ParquetWriter, pub(super) PathBuf);

impl FileOut for ParquetOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema).map_err(|e| named(&self.1, e))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| named(&self.1, e))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish().map_err(|e| named(&self.1, e))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.into_file().map(Pending::File)
    }
}

/// Parquet files numbered `0001`, `0002`, ... in place of `{split}`, a new
/// one after `rows` rows.
pub(super) struct SplitParquetOut {
    template: PathBuf,
    compression: crate::parquet::ParquetCompression,
    rows: Option<u64>,
    schema: Schema,
    current: Option<(crate::parquet::ParquetWriter, PathBuf)>,
    written: u64,
    files: Vec<OutputFile>,
}

/// Each finished file stays open until the run commits.
const MOST_SPLITS: usize = 500;

impl SplitParquetOut {
    pub(super) fn new(
        template: PathBuf,
        compression: crate::parquet::ParquetCompression,
        rows: Option<u64>,
    ) -> Self {
        SplitParquetOut {
            template,
            compression,
            rows,
            schema: Schema::default(),
            current: None,
            written: 0,
            files: Vec::new(),
        }
    }

    fn open(&mut self) -> Result<(), DataError> {
        if self.files.len() >= MOST_SPLITS {
            return Err(named(
                &self.template,
                format!("more than {MOST_SPLITS} files; raise `rows-per-file`"),
            ));
        }
        let number = format!("{:04}", self.files.len() + 1);
        let path = PathBuf::from(self.template.to_string_lossy().replace("{split}", &number));
        let file = OutputFile::create(&path).map_err(|e| named(&path, e.to_string()))?;
        let mut writer = crate::parquet::ParquetWriter::new(file, self.compression);
        writer.begin(&self.schema).map_err(|e| named(&path, e))?;
        self.current = Some((writer, path));
        self.written = 0;
        Ok(())
    }

    fn close(&mut self) -> Result<(), DataError> {
        if let Some((mut writer, path)) = self.current.take() {
            writer.finish().map_err(|e| named(&path, e))?;
            self.files.extend(writer.into_file());
        }
        Ok(())
    }
}

impl FileOut for SplitParquetOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.schema = schema.clone();
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if self.rows.is_some_and(|rows| self.written >= rows) {
            self.close()?;
        }
        if self.current.is_none() {
            self.open()?;
        }
        let (writer, path) = self.current.as_mut().expect("just opened");
        writer.write(row).map_err(|e| named(path, e))?;
        self.written += 1;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        // No rows still leave one empty file, like an unsplit output.
        if self.current.is_none() && self.files.is_empty() {
            self.open()?;
        }
        self.close()
    }
    fn pending(&mut self) -> Option<Pending> {
        let files = std::mem::take(&mut self.files);
        (!files.is_empty()).then_some(Pending::Files(files))
    }
}

pub(super) struct FormatOut(
    pub(super) Box<dyn crate::formats::Writer>,
    pub(super) PathBuf,
);

impl FileOut for FormatOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema).map_err(|e| named(&self.1, e))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write(row)
            .map(|_| None)
            .map_err(|e| named(&self.1, e))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0.finish().map_err(|e| named(&self.1, e))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.take_file().map(Pending::File)
    }
}

pub(super) struct ClickHouseOut(pub(super) crate::clickhouse::Output);

impl FileOut for ClickHouseOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|()| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.pending().map(Pending::Step)
    }
}

pub(super) struct FirebirdOut(pub(super) crate::firebird::Output);

impl FileOut for FirebirdOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|()| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.pending().map(Pending::Step)
    }
}

pub(super) struct CassandraOut(pub(super) crate::cassandra::Output);

impl FileOut for CassandraOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|()| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.pending().map(Pending::Step)
    }
}

pub(super) struct DynamoOut(pub(super) crate::dynamodb::Output);

impl FileOut for DynamoOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|()| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.pending().map(Pending::Step)
    }
}

pub(super) struct ElasticOut(pub(super) crate::elasticsearch::Output);

impl FileOut for ElasticOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.begin(schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.write(row).map(|()| None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0.pending().map(Pending::Step)
    }
}

pub(super) struct XlsxOut {
    pub(super) sink: XlsxSink,
    pub(super) temp: PathBuf,
    pub(super) target: PathBuf,
    pub(super) done: bool,
    /// The temporary file is removed on drop (not handed to a commit).
    pub(super) temp_owned: bool,
}

impl FileOut for XlsxOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        RecordSink::begin(&mut self.sink, schema)
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        RecordSink::write(&mut self.sink, row)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        RecordSink::finish(&mut self.sink)?;
        self.done = true;
        Ok(())
    }
    fn pending(&mut self) -> Option<Pending> {
        // From here the pending rename owns the temporary file.
        let handed = std::mem::replace(&mut self.done, false);
        handed.then(|| {
            self.temp_owned = false;
            Pending::Rename {
                temp: self.temp.clone(),
                target: self.target.clone(),
            }
        })
    }
}

impl Drop for XlsxOut {
    fn drop(&mut self) {
        if self.temp_owned {
            let _ = std::fs::remove_file(&self.temp);
        }
    }
}

/// A temporary name next to `target`, for a file renamed into place at the
/// end.
pub(super) fn temp_name(target: &std::path::Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = target
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.hoppin-{}{ext}", std::process::id()))
}

pub(super) fn encoding(name: &Option<String>, step: &StepDef) -> Result<TextEncoding, String> {
    match name.as_deref() {
        None | Some("" | "auto") => Ok(TextEncoding::Utf8),
        Some(e) => e.parse::<TextEncoding>().map_err(|_| {
            format!(
                "step `{}`: unknown encoding `{e}` (for example UTF-8, Shift_JIS, CP932, EUC-JP, GB18030, Big5, EUC-KR)",
                step.name
            )
        }),
    }
}

pub(super) fn delimiter(d: &Option<String>, step: &StepDef) -> Result<u8, String> {
    match d.as_deref() {
        None | Some("" | "auto") => Ok(b','),
        Some("\\t" | "tab" | "\t") => Ok(b'\t'),
        Some(s) if s.len() == 1 && s.is_ascii() => Ok(s.as_bytes()[0]),
        Some(s) => Err(format!(
            "step `{}`: the delimiter must be one character (`,`, `;`, `|` or tab), not `{s}`",
            step.name
        )),
    }
}

/// An atomic typed snapshot; a failed or unfinished writer cannot publish.
pub(super) struct ReferenceOut(pub(super) Option<crate::reference::SnapshotWriter<OutputFile>>);
impl FileOut for ReferenceOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .as_mut()
            .expect("open")
            .begin(schema)
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .as_mut()
            .expect("open")
            .write(row)
            .map(|()| None)
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
            .as_mut()
            .expect("open")
            .finish()
            .map_err(|e| DataError::new(Location::default(), e))
    }
    fn pending(&mut self) -> Option<Pending> {
        self.0
            .take()
            .map(|s| Pending::File(s.into_inner().expect("finished snapshot")))
    }
}

/// The most files one `file-column` output may write in a run.
const MAX_SPLIT_FILES: usize = 500;

type BuildCsv = Box<dyn Fn(OutputFile) -> CsvSink<CsvTarget>>;

/// A CSV output whose file name comes from a column: one file for each
/// value, all of them put in place together when the run succeeds.
pub(super) struct SplitCsvOut {
    column: String,
    template: String,
    base: PathBuf,
    build: BuildCsv,
    at: usize,
    schema: Schema,
    files: std::collections::HashMap<PathBuf, usize>,
    sinks: Vec<CsvOut>,
    row: Row,
}

impl SplitCsvOut {
    pub(super) fn new(column: String, template: String, base: PathBuf, build: BuildCsv) -> Self {
        SplitCsvOut {
            column,
            template,
            base,
            build,
            at: 0,
            schema: Schema::default(),
            files: Default::default(),
            sinks: Vec::new(),
            row: Row {
                row: 0,
                values: Vec::new(),
            },
        }
    }

    fn path(&self, row: &Row) -> Result<PathBuf, String> {
        let value = row.values.get(self.at).map(Value::to_string);
        let value = match value {
            Some(v) if !matches!(row.values[self.at], Value::Null) && !v.is_empty() => v,
            _ => {
                return Err(format!(
                    "row {}: `{}` is empty, so the row has no file",
                    row.row, self.column
                ));
            }
        };
        // The data chooses the name, so it may not climb out of the folder
        // the pipeline names, or point at a remote store.
        if value.contains('\0')
            || value.contains("://")
            || value.contains("${")
            || value.split(['/', '\\']).any(|part| part == "..")
        {
            return Err(format!(
                "row {}: `{}` is not accepted as a file name (`..`, a web address, a variable or a NUL)",
                row.row, self.column
            ));
        }
        let name = self.template.replace("{value}", &value);
        Ok(crate::definition::resolve_path(&name, &self.base))
    }

    fn open(&mut self, path: PathBuf) -> Result<usize, DataError> {
        let failed =
            |e: String| DataError::new(Location::default(), format!("{}: {e}", path.display()));
        if self.sinks.len() == MAX_SPLIT_FILES {
            return Err(failed(format!(
                "`{}` names more than {MAX_SPLIT_FILES} files",
                self.column
            )));
        }
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir).map_err(|e| failed(e.to_string()))?;
        }
        let file = OutputFile::create(&path).map_err(|e| failed(e.to_string()))?;
        let mut sink = CsvOut(Some((self.build)(file)));
        sink.begin(&self.schema)?;
        self.sinks.push(sink);
        self.files.insert(path, self.sinks.len() - 1);
        Ok(self.sinks.len() - 1)
    }
}

impl FileOut for SplitCsvOut {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.at = schema.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                format!(
                    "file-column: {}",
                    crate::suggest::unknown_column(&self.column, schema)
                ),
            )
        })?;
        self.schema = schema.clone();
        self.schema.fields.remove(self.at);
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        let path = match self.path(row) {
            Ok(path) => path,
            Err(reason) => return Err(DataError::new(Location::default(), reason)),
        };
        let i = match self.files.get(&path) {
            Some(&i) => i,
            None => self.open(path)?,
        };
        self.row.row = row.row;
        self.row.values.clone_from(&row.values);
        self.row.values.remove(self.at);
        self.sinks[i].write(&self.row)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.sinks.iter_mut().try_for_each(FileOut::finish)
    }
    fn pending(&mut self) -> Option<Pending> {
        let files: Vec<OutputFile> = self
            .sinks
            .iter_mut()
            .filter_map(|s| match s.pending() {
                Some(Pending::File(f)) => Some(f),
                _ => None,
            })
            .collect();
        (!files.is_empty()).then(|| Pending::Files(files))
    }
}
