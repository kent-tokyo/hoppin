//! File formats beyond CSV, Excel, JSON, XML and Parquet: fixed-width text,
//! DBF, Avro, Access, Arrow, SAS and text read with a regular expression.

use std::path::Path;

use hoppin_core::data::{RecordSource, Schema};
use hoppin_core::output::OutputFile;

pub(crate) mod access;
pub(crate) mod arrow;
pub(crate) mod avro;
pub(crate) mod copybook;
pub(crate) mod dbf;
pub(crate) mod dbf_write;
pub(crate) mod ebcdic;
pub(crate) mod fixed;
pub(crate) mod geo;
pub(crate) mod ltsv;
pub(crate) mod ods;
mod records;
pub(crate) mod regex;
pub(crate) mod sas;
pub(crate) mod shapefile;
pub(crate) mod spss;
pub(crate) mod stata;
mod stats;

/// A file read by one of these formats.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatInput {
    pub file: String,
    /// Request headers when `file` is an https:// URL.
    pub headers: Vec<(String, String)>,
    pub format: InputFormat,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputFormat {
    FixedWidth(fixed::ReadOptions),
    Dbf(dbf::ReadOptions),
    /// Columns to read, in this order (empty: all).
    Avro {
        columns: Vec<String>,
    },
    Access(access::ReadOptions),
    /// An Arrow or Feather file. Columns to read (empty: all).
    Arrow {
        columns: Vec<String>,
    },
    Regex(regex::ReadOptions),
    Sas(sas::ReadOptions),
    Spss(spss::ReadOptions),
    Stata(stata::ReadOptions),
    Shapefile(shapefile::ReadOptions),
    GeoJson(geo::GeoJsonOptions),
    GeoPackage(geo::GeoPackageOptions),
    Ltsv(ltsv::ReadOptions),
}

/// A file written by one of these formats.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatOutput {
    pub file: String,
    pub format: OutputFormat,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OutputFormat {
    FixedWidth(fixed::WriteOptions),
    /// `null` (default), `deflate`, `snappy` or `zstd`.
    Avro {
        compression: Option<String>,
    },
    /// `none` (default), `lz4` or `zstd`.
    Arrow {
        compression: Option<String>,
    },
    Ltsv(ltsv::WriteOptions),
    Dbf(dbf_write::WriteOptions),
    Ods(ods::WriteOptions),
}

impl InputFormat {
    pub fn type_name(&self) -> &'static str {
        match self {
            InputFormat::FixedWidth(_) => "fixed-width-input",
            InputFormat::Dbf(_) => "dbf-input",
            InputFormat::Avro { .. } => "avro-input",
            InputFormat::Access(_) => "access-input",
            InputFormat::Arrow { .. } => "arrow-input",
            InputFormat::Regex(_) => "regex-input",
            InputFormat::Sas(_) => "sas-input",
            InputFormat::Spss(_) => "spss-input",
            InputFormat::Stata(_) => "stata-input",
            InputFormat::Shapefile(_) => "shapefile-input",
            InputFormat::GeoJson(_) => "geojson-input",
            InputFormat::GeoPackage(_) => "geopackage-input",
            InputFormat::Ltsv(_) => "ltsv-input",
        }
    }

    pub(crate) fn open(&self, path: &Path) -> Result<Box<dyn RecordSource>, String> {
        Ok(match self {
            InputFormat::FixedWidth(o) => Box::new(fixed::Source::open(path, o)?),
            InputFormat::Dbf(o) => Box::new(dbf::Source::open(path, o)?),
            InputFormat::Avro { columns } => Box::new(avro::Source::open(path, columns)?),
            InputFormat::Access(o) => Box::new(access::Source::open(path, o)?),
            InputFormat::Arrow { columns } => Box::new(arrow::Source::open(path, columns)?),
            InputFormat::Regex(o) => Box::new(regex::Source::open(path, o)?),
            InputFormat::Sas(o) => Box::new(sas::Source::open(path, o)?),
            InputFormat::Spss(o) => Box::new(spss::Source::open(path, o)?),
            InputFormat::Stata(o) => Box::new(stata::Source::open(path, o)?),
            InputFormat::Shapefile(o) => Box::new(shapefile::Source::open(path, o)?),
            InputFormat::GeoJson(o) => Box::new(geo::GeoJsonSource::open(path, o)?),
            InputFormat::GeoPackage(o) => Box::new(geo::GeoPackageSource::open(path, o)?),
            InputFormat::Ltsv(o) => Box::new(ltsv::Source::open(path, o)?),
        })
    }
}

impl OutputFormat {
    pub fn type_name(&self) -> &'static str {
        match self {
            OutputFormat::FixedWidth(_) => "fixed-width-output",
            OutputFormat::Avro { .. } => "avro-output",
            OutputFormat::Arrow { .. } => "arrow-output",
            OutputFormat::Ltsv(_) => "ltsv-output",
            OutputFormat::Dbf(_) => "dbf-output",
            OutputFormat::Ods(_) => "ods-output",
        }
    }

    pub(crate) fn writer(&self, file: OutputFile) -> Result<Box<dyn Writer>, String> {
        Ok(match self {
            OutputFormat::FixedWidth(o) => Box::new(fixed::Writer::new(file, o.clone())?),
            OutputFormat::Avro { compression } => {
                Box::new(avro::Writer::new(file, compression.as_deref())?)
            }
            OutputFormat::Arrow { compression } => {
                Box::new(arrow::Writer::new(file, compression.as_deref())?)
            }
            OutputFormat::Ltsv(o) => Box::new(ltsv::Writer::new(file, o)?),
            OutputFormat::Dbf(o) => Box::new(dbf_write::Writer::new(file, o)?),
            OutputFormat::Ods(o) => Box::new(ods::Writer::new(file, o)?),
        })
    }
}

/// What an output format does with the rows.
pub(crate) trait Writer: Send {
    fn begin(&mut self, schema: &Schema) -> Result<(), String>;
    fn write(&mut self, row: &hoppin_core::data::Row) -> Result<(), String>;
    fn finish(&mut self) -> Result<(), String>;
    /// The finished file, to commit with the other outputs.
    fn take_file(&mut self) -> Option<OutputFile>;
}

/// The last part of a path, for messages.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Picks `wanted` (in that order) out of `all`; empty: every column.
fn pick(all: &[String], wanted: &[String]) -> Result<Vec<usize>, String> {
    if wanted.is_empty() {
        return Ok((0..all.len()).collect());
    }
    wanted
        .iter()
        .map(|c| {
            all.iter().position(|n| n == c).ok_or_else(|| {
                format!(
                    "column `{c}` is not in the file{}; its columns are: {}",
                    crate::suggest::closest(c, all.iter().map(String::as_str))
                        .map(|s| format!(" (did you mean `{s}`?)"))
                        .unwrap_or_default(),
                    all.join(", ")
                )
            })
        })
        .collect()
}
