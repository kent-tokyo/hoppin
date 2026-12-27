//! Hoppin execution engine: a pipeline of one reader
//! ([`RecordSource`]), transforms ([`Transform`]) and one writer
//! ([`RecordSink`]), processed row by row in constant memory.
//!
//! Rows that a reader, a transform or the writer cannot accept are counted
//! and kept in the [`RunReport`] (and passed to an optional reject handler),
//! never silently dropped.

mod archive;
pub mod blocking;
pub mod cassandra;
pub mod checkpoint;
pub mod clickhouse;
pub mod compare;
pub mod copy_field;
pub mod db_query;
mod db_step;
pub mod debug;
pub mod definition;
pub mod design;
pub mod dimension;
pub mod download;
pub mod dynamodb;
pub mod elasticsearch;
pub mod expr;
pub mod firebird;
pub mod flatten;
pub mod flow;
pub mod formats;
mod ftp;
pub mod funcs;
mod graph;
pub mod hop_field_split;
mod hop_number_format;
mod http_service;
pub mod trino;
pub use hop_number_format::supports as supports_hop_number_mask;
pub mod hop_row_status;
pub mod hop_year_guard;
pub mod http;
pub mod if_null_type;
pub mod incremental;
pub mod join;
pub mod json;
pub mod json_group;
pub mod kafka;
pub mod ldap;
pub mod mask;
pub mod memory;
pub mod mongo;
pub mod multi;
pub mod neo4j;
pub mod parquet;
pub mod pivot;
mod private;
pub mod reconcile_snapshot;
pub mod recovery;
mod redirect;
pub mod remote;
pub mod repeat;
pub mod rest;
pub mod run_each;
pub mod runner;
pub mod set_constant;
pub mod sftp;
pub mod sftp_upload;
mod site;
pub mod snowflake_probe;
mod snowflake_pushdown;
pub mod snowflake_stage;
pub mod spill;
pub mod suggest;
#[cfg(any(feature = "ldap", feature = "mongodb"))]
mod tls;
pub mod transform;
pub mod unit_test;
pub mod validate;
pub mod window;
pub mod workflow;
pub mod xml;
pub mod xml_out;
pub mod zones;

use std::time::{Duration, Instant};

use hoppin_core::data::{
    DataError, Item, Location, RecordSink, RecordSource, Rejected, Row, Schema, Value,
};

pub use transform::{Outcome, Transform};

/// Counts and samples from a pipeline run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunReport {
    /// Rows read from the source (good and rejected).
    pub read: u64,
    pub written: u64,
    /// Rows a transform chose to skip (filters).
    pub skipped: u64,
    pub rejected: u64,
    /// The first rejected rows (at most [`Pipeline::keep_rejects`]).
    pub rejects: Vec<Rejected>,
    pub elapsed: Duration,
    /// Schema written to the sink.
    pub schema: Schema,
}

impl RunReport {
    /// Every row read is accounted for.
    pub fn is_balanced(&self) -> bool {
        self.read == self.written + self.skipped + self.rejected
    }
}

/// The error for a column name that the input does not have.
fn missing_column(name: &str, schema: &Schema) -> DataError {
    DataError::new(Location::default(), suggest::unknown_column(name, schema))
}

/// A value as text; `None` for NULL.
fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Text(t) => Some(t.clone()),
        other => Some(other.to_string()),
    }
}

/// Called for every rejected row.
pub type RejectHandler<'a> = Box<dyn FnMut(&Rejected) -> Result<(), DataError> + 'a>;

/// Reader → transforms → writer.
pub struct Pipeline<'a> {
    source: Box<dyn RecordSource + 'a>,
    transforms: Vec<Box<dyn Transform + 'a>>,
    on_reject: Option<RejectHandler<'a>>,
    keep_rejects: usize,
}

impl<'a> Pipeline<'a> {
    pub fn new(source: impl RecordSource + 'a) -> Pipeline<'a> {
        Pipeline {
            source: Box::new(source),
            transforms: Vec::new(),
            on_reject: None,
            keep_rejects: 100,
        }
    }

    /// Appends a transform.
    pub fn transform(mut self, t: impl Transform + 'a) -> Pipeline<'a> {
        self.transforms.push(Box::new(t));
        self
    }

    /// Appends a boxed transform.
    pub fn boxed_transform(mut self, t: Box<dyn Transform + 'a>) -> Pipeline<'a> {
        self.transforms.push(t);
        self
    }

    /// Called for every rejected row (e.g. to write a reject file).
    pub fn on_reject(
        mut self,
        f: impl FnMut(&Rejected) -> Result<(), DataError> + 'a,
    ) -> Pipeline<'a> {
        self.on_reject = Some(Box::new(f));
        self
    }

    /// How many rejected rows to keep in the report (default 100).
    pub fn keep_rejects(mut self, n: usize) -> Pipeline<'a> {
        self.keep_rejects = n;
        self
    }

    /// Schema after all transforms, without reading any row.
    pub fn output_schema(&mut self) -> Result<Schema, DataError> {
        let mut schema = self.source.schema().clone();
        for t in &mut self.transforms {
            schema = t.output_schema(&schema)?;
        }
        Ok(schema)
    }

    /// Runs to the end of the source. A [`DataError`] (I/O, broken file,
    /// writer failure) stops the run; the sink is not finished then, so a
    /// transactional sink can roll back.
    pub fn run(mut self, sink: &mut dyn RecordSink) -> Result<RunReport, DataError> {
        let started = Instant::now();
        let schema = self.output_schema()?;
        sink.begin(&schema)?;
        let name = self.source.name();
        let mut report = RunReport {
            schema,
            ..RunReport::default()
        };
        let keep = self.keep_rejects;
        let mut on_reject = self.on_reject.take();
        let mut out = Out {
            sink,
            report: &mut report,
            on_reject: &mut on_reject,
            keep,
            name: &name,
        };
        while let Some(item) = self.source.next_item()? {
            out.report.read += 1;
            match item {
                Item::Row(row) => out.through(&mut self.transforms, row)?,
                Item::Rejected(r) => out.reject(r)?,
            }
        }
        // Rows held back by sorts and aggregates, step by step.
        for k in 0..self.transforms.len() {
            let (head, tail) = self.transforms.split_at_mut(k + 1);
            for row in head[k].finish()? {
                out.through(tail, row?)?;
            }
        }
        let sink = out.sink;
        sink.finish()?;
        report.elapsed = started.elapsed();
        Ok(report)
    }
}

/// Where [`Pipeline::run`] sends rows and rejects.
struct Out<'s, 'f> {
    sink: &'s mut dyn RecordSink,
    report: &'s mut RunReport,
    on_reject: &'s mut Option<RejectHandler<'f>>,
    keep: usize,
    name: &'s str,
}

impl Out<'_, '_> {
    fn reject(&mut self, r: Rejected) -> Result<(), DataError> {
        self.report.rejected += 1;
        if let Some(f) = self.on_reject.as_mut() {
            f(&r)?;
        }
        if self.report.rejects.len() < self.keep {
            self.report.rejects.push(r);
        }
        Ok(())
    }

    /// Runs a row through `transforms` and writes what comes out.
    fn through<T: Transform + ?Sized>(
        &mut self,
        transforms: &mut [Box<T>],
        mut row: Row,
    ) -> Result<(), DataError> {
        for k in 0..transforms.len() {
            match transforms[k].apply(row)? {
                Outcome::Keep(r) => row = r,
                Outcome::Hold => return Ok(()),
                Outcome::Many(rows) => {
                    for r in rows {
                        self.through(&mut transforms[k + 1..], r)?;
                    }
                    return Ok(());
                }
                Outcome::Clones {
                    row,
                    count,
                    flag,
                    number,
                } => {
                    for r in transform::clone_rows(row, count, flag, number) {
                        self.through(&mut transforms[k + 1..], r)?;
                    }
                    return Ok(());
                }
                Outcome::Skip => {
                    self.report.skipped += 1;
                    return Ok(());
                }
                Outcome::Reject {
                    row: r,
                    reason,
                    column,
                } => {
                    let rej = rejected(self.name, &r, reason, column);
                    return self.reject(rej);
                }
            }
        }
        match self.sink.write(&row)? {
            None => self.report.written += 1,
            Some(reason) => {
                let rej = rejected(self.name, &row, reason, None);
                self.reject(rej)?;
            }
        }
        Ok(())
    }
}

fn rejected(source: &str, row: &Row, reason: String, column: Option<String>) -> Rejected {
    let mut location = Location::file(source).with_row(row.row);
    location.column = column;
    Rejected {
        location,
        reason,
        raw: row.values.iter().map(ToString::to_string).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{MemorySink, MemorySource};
    use crate::transform::{AddConstant, Cast, Filter, Select};
    use hoppin_core::data::{DataType, Field, Value};

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn source() -> MemorySource {
        let schema = Schema::new(vec![
            Field::new("店舗", DataType::String),
            Field::new("売上日", DataType::String),
            Field::new("金額", DataType::String),
        ]);
        MemorySource::new(
            "売上_202611.csv",
            schema,
            vec![
                Item::Row(Row {
                    row: 2,
                    values: vec![text("東京"), text("令和8年11月1日"), text("1200")],
                }),
                Item::Row(Row {
                    row: 3,
                    values: vec![text("大阪"), text("2026/11/02"), text("abc")],
                }),
                Item::Rejected(Rejected {
                    location: Location::file("売上_202611.csv").with_row(4),
                    reason: "expected 3 fields, found 1".into(),
                    raw: vec!["名古屋".into()],
                }),
                Item::Row(Row {
                    row: 5,
                    values: vec![text("福岡"), text("2026-11-03"), text("-350.50")],
                }),
                Item::Row(Row {
                    row: 6,
                    values: vec![text("札幌"), text("2026-11-04"), Value::Null],
                }),
            ],
        )
    }

    #[test]
    fn end_to_end() {
        let mut sink = MemorySink::default();
        let report = Pipeline::new(source())
            .transform(Cast::new([
                ("売上日", DataType::Date),
                (
                    "金額",
                    DataType::Decimal {
                        precision: 12,
                        scale: 2,
                    },
                ),
            ]))
            .transform(AddConstant::new("年月", text("202611")))
            .transform(Filter::new(|row: &Row| row.values[0] != text("札幌")))
            .transform(Select::new(["年月", "店舗", "売上日", "金額"]))
            .run(&mut sink)
            .unwrap();

        assert_eq!(
            (report.read, report.written, report.skipped, report.rejected),
            (5, 2, 1, 2)
        );
        assert!(report.is_balanced());
        assert_eq!(
            report.schema.names().collect::<Vec<_>>(),
            ["年月", "店舗", "売上日", "金額"]
        );
        let out: Vec<Vec<String>> = sink
            .rows
            .iter()
            .map(|r| r.values.iter().map(ToString::to_string).collect())
            .collect();
        assert_eq!(
            out,
            [
                ["202611", "東京", "2026-11-01", "1200"],
                ["202611", "福岡", "2026-11-03", "-350.50"],
            ]
        );
        assert_eq!(
            report.rejects[0].location.to_string(),
            "売上_202611.csv, row 3, column 金額"
        );
        assert!(
            report.rejects[0].reason.contains("abc"),
            "{}",
            report.rejects[0].reason
        );
        assert_eq!(report.rejects[1].location.row, Some(4));
    }

    #[test]
    fn reject_handler_sees_every_reject() {
        let mut seen = Vec::new();
        let mut sink = MemorySink::default();
        let report = Pipeline::new(source())
            .transform(Cast::new([("金額", DataType::Integer)]))
            .on_reject(|r| {
                seen.push(r.location.row);
                Ok(())
            })
            .keep_rejects(1)
            .run(&mut sink)
            .unwrap();
        // "abc" and "-350.50" are not integers; row 4 was rejected by the reader.
        assert_eq!(seen, [Some(3), Some(4), Some(5)]);
        assert_eq!(report.rejects.len(), 1);
        assert_eq!(report.rejected, 3);
    }

    #[test]
    fn unknown_column_fails_before_reading() {
        let mut sink = MemorySink::default();
        let err = Pipeline::new(source())
            .transform(Select::new(["年月"]))
            .run(&mut sink)
            .unwrap_err();
        assert!(err.to_string().contains("年月"), "{err}");
        assert!(!sink.begun);
    }
}
