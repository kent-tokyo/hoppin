//! A CSV output written on its own thread, so that reading and transforming
//! do not wait for the encoding.
//!
//! Only for outputs whose rows cannot be rejected (see [`never_rejects`]): a
//! reject has to be reported while its row is at hand.

use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread::JoinHandle;

use super::*;

const BATCH_ROWS: usize = 2048;
/// Batches that may wait for the writer.
const QUEUE: usize = 2;

enum Message {
    Rows(Vec<Row>),
    Finish,
}

type Written = Result<Option<CsvTarget>, DataError>;

pub(super) struct ThreadedCsvOut {
    batch: Vec<Row>,
    to_writer: Option<SyncSender<Message>>,
    writer: Option<JoinHandle<Written>>,
    finished: Option<CsvTarget>,
    /// Written batches, so their rows are freed by the thread that made them.
    used: Receiver<Vec<Row>>,
}

impl ThreadedCsvOut {
    /// Starts the writer, which makes its sink and writes the header.
    pub(super) fn start(
        make: impl FnOnce() -> CsvSink<CsvTarget> + Send + 'static,
        schema: &Schema,
    ) -> Result<ThreadedCsvOut, DataError> {
        let schema = schema.clone();
        let (to_writer, rows) = sync_channel::<Message>(QUEUE);
        let (used_tx, used) = channel::<Vec<Row>>();
        let (begun_tx, begun) = sync_channel::<Result<(), DataError>>(1);
        let writer = std::thread::spawn(move || -> Written {
            let mut out = CsvOut(Some(make()));
            let result = out.begin(&schema);
            let ok = result.is_ok();
            let _ = begun_tx.send(result);
            if !ok {
                return Ok(None);
            }
            for message in rows {
                match message {
                    Message::Rows(batch) => {
                        for row in &batch {
                            if let Some(reason) = out.write(row)? {
                                return Err(DataError::new(Location::default(), reason));
                            }
                        }
                        let _ = used_tx.send(batch);
                    }
                    Message::Finish => {
                        out.finish()?;
                        return Ok(out.0.take().map(CsvSink::into_inner));
                    }
                }
            }
            // Dropped without finishing: the run failed, nothing is kept.
            Ok(None)
        });
        let out = ThreadedCsvOut {
            batch: Vec::with_capacity(BATCH_ROWS),
            to_writer: Some(to_writer),
            writer: Some(writer),
            finished: None,
            used,
        };
        begun.recv().unwrap_or_else(|_| Err(stopped()))?;
        Ok(out)
    }

    /// Ends the writer and returns what it made.
    fn join(&mut self) -> Written {
        self.to_writer = None;
        match self.writer.take() {
            Some(writer) => writer.join().unwrap_or_else(|_| Err(stopped())),
            None => Err(stopped()),
        }
    }

    fn send(&mut self, message: Message) -> Result<(), DataError> {
        let sent = self
            .to_writer
            .as_ref()
            .is_some_and(|tx| tx.send(message).is_ok());
        if sent {
            return Ok(());
        }
        // The writer stops early only on an error; report that one.
        Err(self.join().err().unwrap_or_else(stopped))
    }

    fn flush(&mut self) -> Result<(), DataError> {
        let mut next = self.used.try_recv().unwrap_or_default();
        next.clear();
        next.reserve(BATCH_ROWS);
        let batch = std::mem::replace(&mut self.batch, next);
        self.send(Message::Rows(batch))
    }
}

fn stopped() -> DataError {
    DataError::new(Location::default(), "the output writer stopped".to_string())
}

impl FileOut for ThreadedCsvOut {
    fn begin(&mut self, _: &Schema) -> Result<(), DataError> {
        Ok(())
    }

    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.write_owned(row.clone()).map(|_| None)
    }

    fn write_owned(&mut self, row: Row) -> Result<Option<(Row, String)>, DataError> {
        self.batch.push(row);
        if self.batch.len() == BATCH_ROWS {
            self.flush()?;
        }
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DataError> {
        self.flush()?;
        self.send(Message::Finish)?;
        self.finished = self.join()?;
        Ok(())
    }

    fn pending(&mut self) -> Option<Pending> {
        self.finished.take().map(Pending::csv)
    }
}

impl Drop for ThreadedCsvOut {
    fn drop(&mut self) {
        // Wait, so an unfinished file is removed before the run returns.
        if self.writer.is_some() {
            let _ = self.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use hoppin_core::data::{Field, Value};

    use super::*;

    const ROWS: u64 = 3 * (QUEUE * BATCH_ROWS) as u64 + 7;

    fn start(path: &std::path::Path) -> ThreadedCsvOut {
        let file = OutputFile::create(path).unwrap();
        let name = path.display().to_string();
        let schema = Schema {
            fields: vec![Field {
                name: "n".into(),
                ty: hoppin_core::data::DataType::Integer,
                nullable: true,
            }],
        };
        ThreadedCsvOut::start(
            move || CsvSink::new(CsvTarget::new(file), &ConvertOptions::default(), name),
            &schema,
        )
        .unwrap()
    }

    fn write_rows(out: &mut ThreadedCsvOut) {
        for n in 0..ROWS {
            let row = Row {
                row: n + 1,
                values: vec![Value::Int(n as i64)],
            };
            assert_eq!(out.write_owned(row).unwrap(), None);
        }
    }

    #[test]
    fn writes_every_row_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let mut out = start(&path);
        write_rows(&mut out);
        out.finish().unwrap();
        let Some(Pending::File(file)) = out.pending() else {
            panic!("no finished file");
        };
        file.commit().unwrap();
        let expected: String = std::iter::once("n\n".to_string())
            .chain((0..ROWS).map(|n| format!("{n}\n")))
            .collect();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    }

    #[test]
    fn an_unfinished_output_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut out = start(&dir.path().join("out.csv"));
        write_rows(&mut out);
        drop(out);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
