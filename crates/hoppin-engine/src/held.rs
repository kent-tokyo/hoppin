//! The rows a sort holds, packed: each row as the bytes it would have in a
//! temporary file, behind its keys written so that comparing bytes compares
//! values. This takes far less memory than [`Row`]s, and sorting does not
//! follow a pointer to every value.

use std::sync::Arc;
use std::sync::mpsc::sync_channel;

use hoppin_core::data::{DataError, Location, Row, Value};
use hoppin_core::date::Timestamp;

use crate::spill::{Key, decode, encode, sort_in_parts, sort_threads};

/// Bytes allocated at a time.
const CHUNK: usize = 4 << 20;
/// Rows a thread turns back into [`Row`]s at a time.
const BATCH: usize = 1024;
/// The most such threads.
const MOST_DECODERS: usize = 3;

/// One held row: where it is, and the start of its key.
struct Entry {
    prefix: (u64, u64),
    chunk: u32,
    start: u32,
    key: u32,
    len: u32,
}

#[derive(Default)]
pub(crate) struct Held {
    chunks: Vec<Vec<u8>>,
    entries: Vec<Entry>,
    bytes: usize,
    scratch: Vec<u8>,
}

/// Appends a key that orders as [`crate::spill::cmp_values`] orders values,
/// and that no other key starts with. False for a value that cannot be
/// written that way.
fn order_bytes(v: &Value, out: &mut Vec<u8>) -> bool {
    let when = |t: Timestamp, time: u8, out: &mut Vec<u8>| {
        out.push(3);
        out.extend_from_slice(&t.date.year.to_be_bytes());
        out.extend_from_slice(&[t.date.month, t.date.day, t.hour, t.minute, t.second]);
        out.extend_from_slice(&t.nanos.to_be_bytes());
        // A date comes before midnight of its day.
        out.push(time);
    };
    match v {
        Value::Null => out.push(0),
        Value::Bool(b) => out.extend_from_slice(&[1, u8::from(*b)]),
        // A whole number among decimals or floats is not ordered by bytes,
        // but those are turned down, so that only whole numbers meet here.
        Value::Int(i) => {
            out.push(2);
            out.extend_from_slice(&(*i as u64 ^ (1 << 63)).to_be_bytes());
        }
        Value::Date(d) => when(crate::funcs::midnight(*d), 0, out),
        Value::Timestamp(t) => when(*t, 1, out),
        Value::Text(s) if !s.contains('\0') => {
            out.push(4);
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }
        Value::Text(_) | Value::Decimal(_) | Value::Float(_) => return false,
    }
    true
}

impl Held {
    /// Whether rows sorted by `keys` can be held this way at all.
    pub(crate) fn suits(keys: &[Key]) -> bool {
        keys.iter().all(|k| !k.ignore_case)
    }

    /// Takes a copy of `row`. False, taking nothing, if a key of it cannot be
    /// compared as bytes.
    pub(crate) fn push(&mut self, keys: &[Key], row: &Row) -> bool {
        self.scratch.clear();
        for k in keys {
            let from = self.scratch.len();
            if !order_bytes(&row.values[k.index], &mut self.scratch) {
                return false;
            }
            if k.desc {
                self.scratch[from..].iter_mut().for_each(|b| *b = !*b);
            }
        }
        let key = self.scratch.len();
        let mut start = [0u8; 16];
        let n = key.min(16);
        start[..n].copy_from_slice(&self.scratch[..n]);
        let start_of_key = u128::from_be_bytes(start);
        encode(row, &mut self.scratch);
        let len = self.scratch.len();
        if self
            .chunks
            .last()
            .is_none_or(|c| c.capacity() - c.len() < len)
        {
            self.chunks.push(Vec::with_capacity(CHUNK.max(len)));
        }
        let at = self.chunks.len() - 1;
        let chunk = &mut self.chunks[at];
        self.entries.push(Entry {
            prefix: ((start_of_key >> 64) as u64, start_of_key as u64),
            chunk: at as u32,
            start: chunk.len() as u32,
            key: key as u32,
            len: len as u32,
        });
        chunk.extend_from_slice(&self.scratch);
        self.bytes += len + std::mem::size_of::<Entry>();
        true
    }

    /// Bytes the held rows take.
    pub(crate) fn size(&self) -> usize {
        self.bytes
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The rows in the order they were taken.
    pub(crate) fn into_rows(self) -> Result<Vec<Row>, DataError> {
        self.entries.iter().map(|e| row(&self.chunks, e)).collect()
    }

    fn sort(&mut self) {
        let chunks = &self.chunks;
        let key = |e: &Entry| &chunks[e.chunk as usize][e.start as usize..][..e.key as usize];
        let threads = sort_threads(self.entries.len());
        // Equal keys keep the order the rows came in.
        sort_in_parts(&mut self.entries, threads, |a, b| {
            a.prefix
                .cmp(&b.prefix)
                .then_with(|| key(a).cmp(key(b)))
                .then_with(|| (a.chunk, a.start).cmp(&(b.chunk, b.start)))
        });
    }

    /// The rows in key order, each as it is written to a temporary file.
    pub(crate) fn sorted_bytes(&mut self) -> impl Iterator<Item = &[u8]> {
        self.sort();
        let chunks = &self.chunks;
        self.entries.iter().map(move |e| bytes(chunks, e))
    }

    /// The rows in key order. With threads to spare, they are turned back
    /// into rows beside the caller.
    pub(crate) fn into_sorted(mut self) -> impl Iterator<Item = Result<Row, DataError>> {
        self.sort();
        let held = Arc::new(self);
        let batches = held.entries.len().div_ceil(BATCH);
        let threads = hoppin_core::limits::threads()
            .saturating_sub(1)
            .min(MOST_DECODERS);
        let workers: Vec<_> = if threads >= 2 && batches > threads {
            (0..threads)
                .map(|first| {
                    let (tx, rx) = sync_channel(1);
                    let held = Arc::clone(&held);
                    let thread = std::thread::spawn(move || {
                        for n in (first..batches).step_by(threads) {
                            if tx.send(held.batch(n)).is_err() {
                                break;
                            }
                        }
                    });
                    (rx, Some(thread))
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut workers = workers;
        (0..batches).flat_map(move |n| {
            if workers.is_empty() {
                return held.batch(n);
            }
            let at = n % workers.len();
            match workers[at].0.recv() {
                Ok(batch) => batch,
                // Only a panic ends a thread before its last batch.
                Err(_) => match workers[at].1.take().map(std::thread::JoinHandle::join) {
                    Some(Err(panic)) => std::panic::resume_unwind(panic),
                    _ => Vec::new(),
                },
            }
        })
    }

    fn batch(&self, n: usize) -> Vec<Result<Row, DataError>> {
        self.entries[n * BATCH..self.entries.len().min((n + 1) * BATCH)]
            .iter()
            .map(|e| row(&self.chunks, e))
            .collect()
    }
}

fn bytes<'a>(chunks: &'a [Vec<u8>], e: &Entry) -> &'a [u8] {
    &chunks[e.chunk as usize][e.start as usize..][..e.len as usize][e.key as usize..]
}

fn row(chunks: &[Vec<u8>], e: &Entry) -> Result<Row, DataError> {
    decode(bytes(chunks, e))
        .ok_or_else(|| DataError::new(Location::default(), "unreadable held row".to_string()))
}

#[cfg(test)]
#[path = "../tests/unit/held_tests.rs"]
mod tests;
