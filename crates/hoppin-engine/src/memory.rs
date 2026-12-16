//! In-memory source and sink, for tests and small previews.

use std::collections::VecDeque;

use hoppin_core::data::{DataError, Item, RecordSink, RecordSource, Row, Schema};

/// Yields the given items.
pub struct MemorySource {
    name: String,
    schema: Schema,
    items: VecDeque<Item>,
}

impl MemorySource {
    pub fn new(name: impl Into<String>, schema: Schema, items: Vec<Item>) -> MemorySource {
        MemorySource {
            name: name.into(),
            schema,
            items: items.into(),
        }
    }
}

impl RecordSource for MemorySource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        Ok(self.items.pop_front())
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Collects rows.
#[derive(Debug, Default)]
pub struct MemorySink {
    pub begun: bool,
    pub finished: bool,
    pub schema: Schema,
    pub rows: Vec<Row>,
}

impl RecordSink for MemorySink {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.begun = true;
        self.schema = schema.clone();
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.rows.push(row.clone());
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.finished = true;
        Ok(())
    }
}
