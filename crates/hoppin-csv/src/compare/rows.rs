//! Rows in the order of their keys, held in memory up to a limit and sorted
//! through a temporary file past it.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::collections::binary_heap::PeekMut;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

/// What one file may hold in memory before its rows go to the disk.
pub(super) const MEMORY: usize = 16 << 20;
const LARGEST_READ: usize = 64 << 10;
const SMALLEST_READ: usize = 4 << 10;
/// Row number, length of the key, length of the row.
const LENGTHS: usize = 24;

/// A row and the key it is sorted by.
#[derive(Default)]
pub(super) struct Entry {
    pub(super) key: Vec<u8>,
    pub(super) number: u64,
    /// The fields, each after its length.
    pub(super) row: Vec<u8>,
}

/// Where a row is in memory. `start` holds the first bytes of its key, which
/// settle most comparisons without a look at the row itself.
pub(super) struct Place {
    start: u64,
    at: usize,
}

/// Takes the rows of one file in their order.
pub(super) struct Sorter {
    limit: usize,
    path: PathBuf,
    rows: Vec<u8>,
    places: Vec<Place>,
    file: Option<BufWriter<File>>,
    /// Where each sorted run ends in the file.
    ends: Vec<u64>,
    written: u64,
}

impl Sorter {
    /// `path` is the temporary file, made only when it is needed.
    pub(super) fn new(path: PathBuf, limit: usize) -> Self {
        Self {
            limit,
            path,
            rows: Vec::new(),
            places: Vec::new(),
            file: None,
            ends: Vec::new(),
            written: 0,
        }
    }

    pub(super) fn push(
        &mut self,
        key: &[u8],
        number: u64,
        row: &csv::StringRecord,
    ) -> io::Result<()> {
        let at = self.rows.len();
        self.rows.extend_from_slice(&number.to_le_bytes());
        self.rows
            .extend_from_slice(&(key.len() as u64).to_le_bytes());
        self.rows.extend_from_slice(&[0; 8]);
        self.rows.extend_from_slice(key);
        let fields = self.rows.len();
        for field in row {
            put_length(&mut self.rows, field.len());
            self.rows.extend_from_slice(field.as_bytes());
        }
        let length = (self.rows.len() - fields) as u64;
        self.rows[at + 16..at + LENGTHS].copy_from_slice(&length.to_le_bytes());
        self.places.push(Place {
            start: start_of(key),
            at,
        });
        if self.rows.len() + self.places.len() * size_of::<Place>() >= self.limit {
            self.spill()?;
        }
        Ok(())
    }

    fn sort(&mut self) {
        let rows = &self.rows;
        // The place breaks a tie, so that equal keys stay in file order.
        self.places.sort_unstable_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then_with(|| key_at(rows, a.at).cmp(key_at(rows, b.at)))
                .then(a.at.cmp(&b.at))
        });
    }

    fn spill(&mut self) -> io::Result<()> {
        self.sort();
        let file = match &mut self.file {
            Some(file) => file,
            None => {
                let file = File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&self.path)?;
                self.file
                    .insert(BufWriter::with_capacity(LARGEST_READ, file))
            }
        };
        for place in &self.places {
            let (key, row) = lengths_at(&self.rows, place.at);
            let bytes = &self.rows[place.at..place.at + LENGTHS + key + row];
            file.write_all(bytes)?;
            self.written += bytes.len() as u64;
        }
        self.ends.push(self.written);
        self.rows.clear();
        self.places.clear();
        Ok(())
    }

    /// The rows by key, and those of equal keys in file order.
    pub(super) fn finish(mut self) -> io::Result<Sorted> {
        if self.file.is_none() {
            self.sort();
            return Ok(Sorted::Memory {
                rows: self.rows,
                places: self.places.into_iter(),
            });
        }
        if !self.places.is_empty() {
            self.spill()?;
        }
        // Free the memory of this file before the other one is read.
        self.rows = Vec::new();
        self.places = Vec::new();
        let file = self.file.take().expect("a spilled file");
        let mut file = file.into_inner().map_err(|e| e.into_error())?;
        let size = (self.limit / self.ends.len()).clamp(SMALLEST_READ, LARGEST_READ);
        let mut runs = Vec::with_capacity(self.ends.len());
        let mut heads = BinaryHeap::with_capacity(self.ends.len());
        let mut next = 0;
        for end in self.ends {
            let mut run = Run {
                next,
                end,
                size,
                buffer: Vec::new(),
                at: 0,
            };
            let mut entry = Entry::default();
            if run.read(&mut file, &mut entry)? {
                heads.push(Head {
                    entry,
                    run: runs.len(),
                });
            }
            runs.push(run);
            next = end;
        }
        Ok(Sorted::File { file, runs, heads })
    }
}

pub(super) enum Sorted {
    Memory {
        rows: Vec<u8>,
        places: std::vec::IntoIter<Place>,
    },
    File {
        file: File,
        runs: Vec<Run>,
        heads: BinaryHeap<Head>,
    },
}

impl Sorted {
    /// Puts the next row into `entry`, or returns `false` at the end.
    pub(super) fn next(&mut self, entry: &mut Entry) -> io::Result<bool> {
        match self {
            Sorted::Memory { rows, places } => {
                let Some(Place { at, .. }) = places.next() else {
                    return Ok(false);
                };
                let (key, row) = lengths_at(rows, at);
                let bytes = &rows[at + LENGTHS..at + LENGTHS + key + row];
                entry.number = number_at(rows, at);
                entry.key.clear();
                entry.key.extend_from_slice(&bytes[..key]);
                entry.row.clear();
                entry.row.extend_from_slice(&bytes[key..]);
                Ok(true)
            }
            Sorted::File { file, runs, heads } => {
                let Some(mut head) = heads.peek_mut() else {
                    return Ok(false);
                };
                std::mem::swap(&mut head.entry, entry);
                let run = head.run;
                if !runs[run].read(file, &mut head.entry)? {
                    PeekMut::pop(head);
                }
                Ok(true)
            }
        }
    }
}

/// The first row not yet taken from a run; the smallest is the greatest, as
/// the heap gives the greatest first.
pub(super) struct Head {
    entry: Entry,
    run: usize,
}

impl Ord for Head {
    fn cmp(&self, other: &Self) -> Ordering {
        // Earlier runs hold earlier rows.
        (&other.entry.key, other.run).cmp(&(&self.entry.key, self.run))
    }
}

impl PartialOrd for Head {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Head {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Head {}

/// A sorted part of the file, read a piece at a time.
pub(super) struct Run {
    next: u64,
    end: u64,
    size: usize,
    buffer: Vec<u8>,
    at: usize,
}

impl Run {
    fn read(&mut self, file: &mut File, entry: &mut Entry) -> io::Result<bool> {
        if self.at == self.buffer.len() && self.next == self.end {
            return Ok(false);
        }
        let mut lengths = Vec::with_capacity(LENGTHS);
        self.take(file, LENGTHS, &mut lengths)?;
        entry.number = number_at(&lengths, 0);
        let (key, row) = lengths_at(&lengths, 0);
        entry.key.clear();
        self.take(file, key, &mut entry.key)?;
        entry.row.clear();
        self.take(file, row, &mut entry.row)?;
        Ok(true)
    }

    fn take(&mut self, file: &mut File, mut wanted: usize, out: &mut Vec<u8>) -> io::Result<()> {
        while wanted > 0 {
            if self.at == self.buffer.len() {
                let size = (self.end - self.next).min(self.size as u64) as usize;
                if size == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.buffer.resize(size, 0);
                file.seek(SeekFrom::Start(self.next))?;
                file.read_exact(&mut self.buffer)?;
                self.next += size as u64;
                self.at = 0;
            }
            let n = wanted.min(self.buffer.len() - self.at);
            out.extend_from_slice(&self.buffer[self.at..self.at + n]);
            self.at += n;
            wanted -= n;
        }
        Ok(())
    }
}

/// Seven bits a byte, the lowest first.
fn put_length(out: &mut Vec<u8>, mut length: usize) {
    while length >= 0x80 {
        out.push(length as u8 | 0x80);
        length >>= 7;
    }
    out.push(length as u8);
}

/// The fields of a row that [`Sorter::push`] took.
pub(super) fn fields(mut row: &[u8]) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (mut length, mut shift) = (0, 0);
        loop {
            let (&byte, rest) = row.split_first()?;
            row = rest;
            length |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte < 0x80 {
                break;
            }
        }
        let (field, rest) = row.split_at(length);
        row = rest;
        Some(std::str::from_utf8(field).expect("a field was text when it was stored"))
    })
}

fn u64_at(rows: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(rows[at..at + 8].try_into().expect("eight bytes"))
}

fn number_at(rows: &[u8], at: usize) -> u64 {
    u64_at(rows, at)
}

fn lengths_at(rows: &[u8], at: usize) -> (usize, usize) {
    (
        u64_at(rows, at + 8) as usize,
        u64_at(rows, at + 16) as usize,
    )
}

fn key_at(rows: &[u8], at: usize) -> &[u8] {
    let (key, _) = lengths_at(rows, at);
    &rows[at + LENGTHS..at + LENGTHS + key]
}

/// Bytes 2 to 9 of a key, as every key is a JSON list of texts and starts
/// with `["`. JSON has no zero byte, so a short key still sorts first.
fn start_of(key: &[u8]) -> u64 {
    let mut start = [0; 8];
    for (to, from) in start.iter_mut().zip(key.iter().skip(2)) {
        *to = *from;
    }
    u64::from_be_bytes(start)
}
