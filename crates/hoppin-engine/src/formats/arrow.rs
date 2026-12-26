//! Arrow IPC files, also known as Feather (version 2), and Arrow streams.
//! Types map as they do for Parquet.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use arrow_array::RecordBatch;
use arrow_ipc::CompressionType;
use arrow_ipc::reader::{FileReader, StreamReader};
use arrow_ipc::writer::{FileWriter, IpcWriteOptions};
use hoppin_core::data::{
    DataError, Field, Item, Location, RecordSource, Row, Schema, Value,
};
use hoppin_core::output::OutputFile;

use crate::parquet::{BATCH, arrow_schema, find_scales, hoppin_type, record_batch, scale_unknown};

type Batches = Box<dyn Iterator<Item = Result<RecordBatch, arrow_schema::ArrowError>> + Send>;

pub struct Source {
    name: String,
    schema: Schema,
    /// For each column: its position in a batch.
    from: Vec<usize>,
    batches: Batches,
    batch: Option<RecordBatch>,
    at: usize,
    n: u64,
}

impl Source {
    pub fn open(path: &Path, columns: &[String]) -> Result<Source, String> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let mut magic = [0; 6];
        let is_file = file.read_exact(&mut magic).is_ok() && &magic == b"ARROW1";
        if magic.starts_with(b"FEA1") {
            return Err(
                "this is a Feather version 1 file; save it again as version 2 (the default of pandas and pyarrow)"
                    .into(),
            );
        }
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let bad = |e| format!("not an Arrow or Feather file: {e}");
        let file = BufReader::new(file);
        let (schema, batches): (_, Batches) = if is_file {
            let r = FileReader::try_new(file, None).map_err(bad)?;
            (r.schema(), Box::new(r))
        } else {
            let r = StreamReader::try_new(file, None).map_err(bad)?;
            (r.schema(), Box::new(r))
        };
        let names: Vec<String> = schema.fields().iter().map(|f| f.name().clone()).collect();
        let from = super::pick(&names, columns)?;
        let fields = from
            .iter()
            .map(|&i| Field::new(names[i].clone(), hoppin_type(schema.field(i).data_type())))
            .collect();
        Ok(Source {
            name: super::file_name(path),
            schema: Schema::new(fields),
            from,
            batches,
            batch: None,
            at: 0,
            n: 0,
        })
    }
}

impl RecordSource for Source {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        loop {
            if self.batch.as_ref().is_some_and(|b| self.at < b.num_rows()) {
                break;
            }
            match self.batches.next() {
                None => return Ok(None),
                Some(Err(e)) => {
                    return Err(DataError::new(
                        Location::file(&self.name).with_row(self.n + 1),
                        e.to_string(),
                    ));
                }
                Some(Ok(b)) => {
                    self.batch = Some(b);
                    self.at = 0;
                }
            }
        }
        let b = self.batch.as_ref().expect("a batch");
        let i = self.at;
        self.at += 1;
        self.n += 1;
        let mut values = Vec::with_capacity(self.from.len());
        for (&c, f) in self.from.iter().zip(&self.schema.fields) {
            let v = crate::parquet::value(b.column(c).as_ref(), i).map_err(|e| {
                DataError::new(
                    Location::file(&self.name)
                        .with_row(self.n)
                        .with_column(&f.name),
                    e,
                )
            })?;
            values.push(v);
        }
        Ok(Some(Item::Row(Row {
            row: self.n,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `compression` of `arrow-output`.
pub(crate) fn codec(name: Option<&str>) -> Result<Option<CompressionType>, String> {
    Ok(
        match name.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("none") => None,
            Some("lz4") => Some(CompressionType::LZ4_FRAME),
            Some("zstd") => Some(CompressionType::ZSTD),
            Some(other) => {
                return Err(format!(
                    "`compression` must be \"none\", \"lz4\" or \"zstd\", not \"{other}\""
                ));
            }
        },
    )
}

pub struct Writer {
    file: Option<OutputFile>,
    compression: Option<CompressionType>,
    writer: Option<FileWriter<OutputFile>>,
    fields: Vec<Field>,
    rows: Vec<Vec<Value>>,
    n: u64,
}

impl Writer {
    pub fn new(file: OutputFile, compression: Option<&str>) -> Result<Writer, String> {
        Ok(Writer {
            file: Some(file),
            compression: codec(compression)?,
            writer: None,
            fields: Vec::new(),
            rows: Vec::new(),
            n: 0,
        })
    }

    fn start(&mut self) -> Result<(), String> {
        let options = IpcWriteOptions::default()
            .try_with_compression(self.compression)
            .map_err(|e| e.to_string())?;
        let file = self.file.take().expect("begin once");
        self.writer = Some(
            FileWriter::try_new_with_options(file, &arrow_schema(&self.fields), options)
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn flush_rows(&mut self) -> Result<(), String> {
        if self.rows.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.rows);
        if self.writer.is_none() {
            find_scales(&mut self.fields, &rows);
            self.start()?;
        }
        let batch = record_batch(arrow_schema(&self.fields), &self.fields, &rows, self.n + 1)?;
        self.writer
            .as_mut()
            .expect("begun")
            .write(&batch)
            .map_err(|e| e.to_string())?;
        self.n += rows.len() as u64;
        Ok(())
    }
}

impl super::Writer for Writer {
    fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.fields = schema.fields.clone();
        // A decimal of unknown scale takes it from the first rows.
        if !self.fields.iter().any(|f| scale_unknown(f.ty)) {
            self.start()?;
        }
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<(), String> {
        self.rows.push(row.values.clone());
        if self.rows.len() >= BATCH {
            self.flush_rows()?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.flush_rows()?;
        if self.writer.is_none() {
            self.start()?;
        }
        let writer = self.writer.take().expect("begun");
        self.file = Some(writer.into_inner().map_err(|e| e.to_string())?);
        Ok(())
    }

    fn take_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}
