//! A file output written on its own thread, so that reading and transforming
//! do not wait for the encoding.
//!
//! Only for outputs whose rows cannot be rejected: a reject has to be
//! reported while its row is at hand.

use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread::JoinHandle;

use super::*;

const BATCH_ROWS: usize = 2048;
/// Batches that may wait for the writer.
const QUEUE: usize = 2;

enum Message {
    Rows(Vec<Row>),
    Finish,
}

type Written = Result<Option<Pending>, DataError>;

/// Makes the output on the thread that writes it (a CSV sink can't move).
pub(super) type MakeOut = Box<dyn FnOnce() -> Box<dyn FileOut> + Send>;

/// Turns rows into the bytes of the output, away from the writer.
type Encode = Box<dyn FnMut(&[Row]) -> Result<Vec<u8>, DataError>>;
/// Makes an [`Encode`] on the thread that uses it.
pub(super) type MakeEncode = Box<dyn FnOnce() -> Encode + Send>;

/// More than this many wait for the writer or for rows.
const MOST_ENCODERS: usize = 3;

type Encoded = (Result<Vec<u8>, DataError>, Vec<Row>);

/// Threads that encode batches in turn; the writer takes the bytes back in
/// the order it gave the batches out.
struct Encoders {
    to: Vec<SyncSender<Vec<Row>>>,
    from: Vec<Receiver<Encoded>>,
    /// Batches given out and taken back.
    given: usize,
    taken: usize,
}

impl Encoders {
    /// `None` when the output cannot encode apart from writing, or there is
    /// no CPU for it beside the rows' and the writer's.
    fn start(out: &dyn FileOut) -> Option<Encoders> {
        let beside = hoppin_core::limits::threads().saturating_sub(1);
        let n = match hoppin_core::limits::asked_threads() {
            Some(_) => beside,
            None => beside.min(MOST_ENCODERS),
        };
        if n < 2 {
            return None;
        }
        let mut to = Vec::new();
        let mut from = Vec::new();
        for _ in 0..n {
            let make = out.encoder()?;
            let (batch_in, batches) = sync_channel::<Vec<Row>>(1);
            let (encoded, result) = sync_channel::<Encoded>(1);
            std::thread::spawn(move || {
                let mut encode = make();
                for batch in batches {
                    let bytes = encode(&batch);
                    if encoded.send((bytes, batch)).is_err() {
                        return;
                    }
                }
            });
            to.push(batch_in);
            from.push(result);
        }
        Some(Encoders {
            to,
            from,
            given: 0,
            taken: 0,
        })
    }

    fn take(
        &mut self,
        batch: Vec<Row>,
        out: &mut dyn FileOut,
        used: &Sender<Vec<Row>>,
    ) -> Result<(), DataError> {
        if batch.is_empty() {
            return Ok(());
        }
        if self.given - self.taken == self.to.len() {
            self.write_next(out, used)?;
        }
        self.to[self.given % self.to.len()]
            .send(batch)
            .map_err(|_| stopped())?;
        self.given += 1;
        Ok(())
    }

    fn drain(&mut self, out: &mut dyn FileOut, used: &Sender<Vec<Row>>) -> Result<(), DataError> {
        while self.taken < self.given {
            self.write_next(out, used)?;
        }
        Ok(())
    }

    fn write_next(
        &mut self,
        out: &mut dyn FileOut,
        used: &Sender<Vec<Row>>,
    ) -> Result<(), DataError> {
        let (bytes, batch) = self.from[self.taken % self.from.len()]
            .recv()
            .map_err(|_| stopped())?;
        self.taken += 1;
        out.append(&bytes?)?;
        let _ = used.send(batch);
        Ok(())
    }
}

pub(super) struct ThreadedOut {
    batch: Vec<Row>,
    to_writer: Option<SyncSender<Message>>,
    writer: Option<JoinHandle<Written>>,
    finished: Option<Pending>,
    /// Written batches, so their rows are freed by the thread that made them.
    used: Receiver<Vec<Row>>,
}

impl ThreadedOut {
    /// Starts the writer, which makes its sink and writes the header.
    pub(super) fn start(make: MakeOut, schema: &Schema) -> Result<ThreadedOut, DataError> {
        let schema = schema.clone();
        let (to_writer, rows) = sync_channel::<Message>(QUEUE);
        let (used_tx, used) = channel::<Vec<Row>>();
        let (begun_tx, begun) = sync_channel::<Result<(), DataError>>(1);
        let writer = std::thread::spawn(move || -> Written {
            let mut out = make();
            let result = out.begin(&schema);
            let ok = result.is_ok();
            let _ = begun_tx.send(result);
            if !ok {
                return Ok(None);
            }
            let mut encoders = Encoders::start(&*out);
            for message in rows {
                match message {
                    Message::Rows(batch) => match &mut encoders {
                        Some(encoders) => encoders.take(batch, &mut *out, &used_tx)?,
                        None => {
                            for row in &batch {
                                if let Some(reason) = out.write(row)? {
                                    return Err(DataError::new(Location::default(), reason));
                                }
                            }
                            let _ = used_tx.send(batch);
                        }
                    },
                    Message::Finish => {
                        if let Some(encoders) = &mut encoders {
                            encoders.drain(&mut *out, &used_tx)?;
                        }
                        out.finish()?;
                        return Ok(out.pending());
                    }
                }
            }
            // Dropped without finishing: the run failed, nothing is kept.
            Ok(None)
        });
        let out = ThreadedOut {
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

impl FileOut for ThreadedOut {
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
        self.finished.take()
    }

    fn settle(&mut self) -> Result<(), DataError> {
        if self.writer.is_none() {
            return Ok(());
        }
        // Without `Finish` the writer keeps nothing.
        self.flush()?;
        self.join().map(|_| ())
    }
}

impl Drop for ThreadedOut {
    fn drop(&mut self) {
        // Wait, so an unfinished file is removed before the run returns.
        if self.writer.is_some() {
            let _ = self.join();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/graph_threaded_tests.rs"]
mod tests;
