//! Industry-neutral dataset checks, contracts and reports.
mod clustering;
mod config;
mod contract;
mod fuzzy_lookup;
mod gate;
mod hierarchy;
mod json_block;
mod profile;
mod reconcile;
mod review;
pub mod schema_drift;
mod text_chunk;
pub mod units;
pub use review::{QualityReview, ReviewProof, ReviewRequest, ReviewRule};
mod native;
mod udf;
mod wasm;
use crate::spill::{DEFAULT_MEMORY, Run, row_size};
use crate::transform::{Rows, Transform};
pub use config::*;
use hoppin_core::data::{DataError, Location, Row, Schema, Value};
pub use json_block::BlockFile;
pub(crate) use json_block::java_double;
pub use profile::{ColumnProfile, Frequency, HistogramBin, ProfileReport, Profiler};

pub fn build(def: &Definition) -> Result<Box<dyn Transform + Send>, String> {
    def.validate()?;
    Ok(match def {
        Definition::ExternalUdf(c) => Box::new(udf::Udf::new(c.clone())),
        Definition::Profile(c) => Box::new(profile::Profile::new(c.clone())),
        Definition::QualityGate(c) => Box::new(gate::Gate::new(c.clone())),
        Definition::SchemaContract(c) => Box::new(contract::Contract::new(c.clone())),
        Definition::Reconcile(c) => Box::new(reconcile::Reconcile::new(c.clone())),
        Definition::UnitConvert(c) => Box::new(units::Units::new(c.clone())),
        Definition::FuzzyCluster(c) => Box::new(clustering::Cluster::new(c.clone())),
        Definition::FuzzyLookup(c) => Box::new(fuzzy_lookup::FuzzyLookup::new(c.clone())),
        Definition::TextChunk(c) => Box::new(text_chunk::TextChunk::new(c.clone())),
        Definition::JsonBlock(c) => Box::new(json_block::JsonBlock::new(c.clone())),
        Definition::Hierarchy(c) => Box::new(hierarchy::Hierarchy::new(c.clone())),
    })
}
fn err(message: impl Into<String>) -> DataError {
    DataError::new(Location::default(), message)
}
fn column(s: &Schema, name: &str) -> Result<usize, DataError> {
    s.index_of(name)
        .ok_or_else(|| err(crate::suggest::unknown_column(name, s)))
}
fn numeric(v: &Value) -> Result<rust_decimal::Decimal, DataError> {
    rust_decimal::Decimal::from_str_exact(&v.to_string()).map_err(|_| err("expected a finite decimal within 28-digit precision; cast or normalize the column first"))
}
fn add(s: &mut Schema, name: &str, ty: hoppin_core::data::DataType) -> Result<(), DataError> {
    if name.is_empty() || s.index_of(name).is_some() {
        return Err(err(format!(
            "output column `{name}` is empty or already exists"
        )));
    }
    s.fields.push(hoppin_core::data::Field::new(name, ty));
    Ok(())
}
/// Holds rows until a dataset-level decision; memory is bounded and spills
/// are deleted by Run's existing lifecycle, including errors/cancellation.
struct Buffer {
    rows: Vec<Row>,
    runs: Vec<Run>,
    size: usize,
    budget: usize,
}
impl Buffer {
    fn new(memory: Option<&str>) -> Self {
        Self {
            rows: vec![],
            runs: vec![],
            size: 0,
            budget: memory
                .map(|s| crate::spill::parse_memory(s).expect("validated memory"))
                .unwrap_or(DEFAULT_MEMORY),
        }
    }
    fn push(&mut self, row: Row) -> Result<(), DataError> {
        self.size += row_size(&row);
        self.rows.push(row);
        if self.size > self.budget {
            self.runs.push(Run::write(
                &std::env::temp_dir(),
                "quality",
                self.rows.drain(..),
            )?);
            self.size = 0;
        }
        Ok(())
    }
    fn take(&mut self) -> Rows<'static> {
        crate::join::replay(
            std::mem::take(&mut self.runs),
            std::mem::take(&mut self.rows),
            |r| r,
        )
    }
}

fn dataset_key(values: &[&Value]) -> String {
    serde_json::to_string(
        &values
            .iter()
            .map(|v| crate::blocking::key_text(&[v]))
            .collect::<Vec<_>>(),
    )
    .unwrap()
}
