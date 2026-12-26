//! `hoppin inspect`: read a whole file once and report what Hoppin sees.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{Scope, ScopedJoinHandle};
use std::time::Instant;

use hoppin_core::Period;
use hoppin_encoding::mojibake::{self, Mojibake};
use serde::Serialize;

use crate::infer::{ColumnInference, ColumnStats, ColumnType};
use crate::{CsvOptions, CsvReader, delimiter_name};

const KEEP_EXAMPLES: usize = 20;
/// Rows and bytes per chunk handed to the column threads.
const CHUNK_ROWS: usize = 1024;
const CHUNK_BYTES: usize = 128 * 1024;
/// Chunks in flight before the reader waits for the column threads.
const CHUNKS_AHEAD: usize = 4;

/// One isolated row, for the report.
#[derive(Debug, Clone, Serialize)]
pub struct BadRowReport {
    pub line: u64,
    pub reason: String,
}

/// A value that looks like mojibake.
#[derive(Debug, Clone, Serialize)]
pub struct MojibakeReport {
    pub line: u64,
    pub column: String,
    pub kind: String,
}

/// Result of [`inspect`].
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub file: String,
    pub bytes: u64,
    pub encoding: String,
    pub encoding_reason: String,
    /// `high`, `medium` or `low`.
    pub encoding_confidence: String,
    /// Other encodings that would also read the file without errors.
    pub encoding_alternatives: Vec<String>,
    pub delimiter: String,
    pub header: bool,
    /// Rows with the expected number of fields (header excluded).
    pub rows: u64,
    pub invalid_rows: u64,
    pub invalid_examples: Vec<BadRowReport>,
    pub mojibake_rows: u64,
    pub mojibake_examples: Vec<MojibakeReport>,
    /// Month or year found in the file name (`売上_202611.csv` → `202611`).
    pub period: Option<String>,
    pub columns: Vec<ColumnStats>,
    /// Things to check: renamed duplicate / empty column names, values
    /// that do not fit a given type, uncertain encoding.
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
}

/// Reads the file at `path` and reports encoding, layout, row counts,
/// isolated rows, suspected mojibake and column types.
pub fn inspect(path: &Path, options: CsvOptions) -> io::Result<Inspection> {
    inspect_with_types(path, options, &[])
}

/// [`inspect`] with column types given instead of inferred (`--type`).
pub fn inspect_with_types(
    path: &Path,
    options: CsvOptions,
    types: &[(String, ColumnType)],
) -> io::Result<Inspection> {
    inspect_on(path, options, types, None)
}

/// [`inspect_with_types`] with `threads` column threads (tests).
fn inspect_on(
    path: &Path,
    options: CsvOptions,
    types: &[(String, ColumnType)],
    threads: Option<usize>,
) -> io::Result<Inspection> {
    let started = Instant::now();
    let mut reader = CsvReader::open(path, options)?;
    let mut inference = ColumnInference::new(reader.headers());
    for (name, ty) in types {
        inference
            .set_type(name, *ty)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    }
    let (mut rows, mut invalid) = (0u64, 0u64);
    let mut invalid_examples = Vec::new();
    let options = reader.options().clone();
    let headers = reader.headers().to_vec();
    // Good rows are copied into chunks and their columns inferred on
    // threads, round-robin by column, so each column still sees its values
    // in file order and the report is the same as one thread's.
    let threads = threads.unwrap_or_else(|| column_threads(headers.len()));
    let (inference, moji_rows, mojibake_examples) = std::thread::scope(|s| {
        let mut fanout = Fanout::spawn(s, inference, threads, &options, &headers);
        // Borrowed rows: no allocation per field.
        let read = reader.for_each_borrowed(|row| {
            match &row.bad {
                None => {
                    rows += 1;
                    fanout.push(row.line, row.fields)?;
                }
                Some(reason) => {
                    invalid += 1;
                    if invalid_examples.len() < KEEP_EXAMPLES {
                        invalid_examples.push(BadRowReport {
                            line: row.line,
                            reason: reason.to_string(),
                        });
                    }
                }
            }
            Ok(())
        });
        read.and_then(|()| fanout.finish())
    })?;
    let d = reader.detection();
    let file = path.to_string_lossy().into_owned();
    let mut warnings: Vec<String> = reader
        .renamed_headers()
        .iter()
        .map(|(from, to)| {
            if from.trim().is_empty() {
                format!("empty column name renamed to `{to}`")
            } else {
                format!("duplicate column name `{from}` renamed to `{to}`")
            }
        })
        .collect();
    if d.confidence() == hoppin_encoding::Confidence::Low {
        warnings.push(format!(
            "encoding guess `{}` is uncertain; pass --encoding (or --lang) to be sure",
            d.encoding
        ));
    }
    for c in inference.columns() {
        if c.type_errors > 0 {
            warnings.push(format!(
                "column `{}`: {} values are not {} (first at line {})",
                c.name,
                c.type_errors,
                c.ty,
                c.first_type_error_line.unwrap_or(0)
            ));
        }
    }
    Ok(Inspection {
        period: Period::from_file_name(&file).map(Period::key),
        file,
        bytes: reader.bytes_read(),
        encoding: d.encoding.to_string(),
        encoding_reason: d.reason.to_string(),
        encoding_confidence: d.confidence().to_string(),
        encoding_alternatives: d.alternatives.iter().map(ToString::to_string).collect(),
        delimiter: delimiter_name(reader.delimiter()),
        header: reader.has_header(),
        rows,
        invalid_rows: invalid,
        invalid_examples,
        mojibake_rows: moji_rows,
        mojibake_examples,
        columns: inference.columns().to_vec(),
        warnings,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// Threads for column inference: what is left after the decode and parse
/// threads, at most 4, at most one per column.
fn column_threads(columns: usize) -> usize {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    cpus.saturating_sub(2).clamp(1, 4).min(columns.max(1))
}

/// Good rows, copied out of the reader's buffers.
struct Chunk {
    text: String,
    /// End of every field in `text`.
    ends: Vec<usize>,
    /// Index in `ends` of every row's first field, and the end.
    rows: Vec<usize>,
    lines: Vec<u64>,
}

impl Chunk {
    fn new() -> Chunk {
        Chunk {
            text: String::new(),
            ends: Vec::new(),
            rows: vec![0],
            lines: Vec::new(),
        }
    }

    fn push(&mut self, line: u64, fields: &[&str]) {
        for f in fields {
            self.text.push_str(f);
            self.ends.push(self.text.len());
        }
        self.rows.push(self.ends.len());
        self.lines.push(line);
    }

    fn len(&self) -> usize {
        self.lines.len()
    }

    fn field(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.text[start..self.ends[i]]
    }
}

/// First suspected mojibake of a row: row in the chunk, column, kind.
type Hit = (usize, usize, Mojibake);

/// Infers the columns `cols` (every `step`-th from `first`) of each chunk,
/// and finds the row's first mojibake among the fields `first`,
/// `first + step`, ...
fn infer_part(
    first: usize,
    step: usize,
    cols: &[usize],
    mut inference: ColumnInference,
    options: &CsvOptions,
    jobs: Receiver<Arc<Chunk>>,
    results: Sender<Vec<Hit>>,
) -> ColumnInference {
    for chunk in jobs {
        let mut hits = Vec::new();
        let mut fields: Vec<&str> = Vec::with_capacity(cols.len());
        for r in 0..chunk.len() {
            let (start, end) = (chunk.rows[r], chunk.rows[r + 1]);
            let n = end - start;
            fields.clear();
            fields.extend(
                cols.iter()
                    .take_while(|&&c| c < n)
                    .map(|&c| chunk.field(start + c)),
            );
            inference.add_at(chunk.lines[r], &fields, options);
            for c in (first..n).step_by(step) {
                let f = chunk.field(start + c);
                if !f.is_ascii()
                    && let Some(kind) = mojibake::check(f)
                {
                    hits.push((r, c, kind));
                    break;
                }
            }
        }
        if results.send(hits).is_err() {
            break;
        }
    }
    inference
}

type Part = (Vec<usize>, ColumnInference);

/// Hands chunks of good rows to the column threads and collects their
/// mojibake findings in file order.
struct Fanout<'scope, 'h> {
    chunk: Chunk,
    jobs: Vec<Sender<Arc<Chunk>>>,
    results: Vec<Receiver<Vec<Hit>>>,
    workers: Vec<ScopedJoinHandle<'scope, Part>>,
    in_flight: VecDeque<Arc<Chunk>>,
    headers: &'h [String],
    moji_rows: u64,
    examples: Vec<MojibakeReport>,
}

fn worker_died() -> io::Error {
    io::Error::other("column inference thread panicked")
}

impl<'scope, 'h> Fanout<'scope, 'h> {
    fn spawn<'env>(
        s: &'scope Scope<'scope, 'env>,
        inference: ColumnInference,
        threads: usize,
        options: &'env CsvOptions,
        headers: &'h [String],
    ) -> Fanout<'scope, 'h> {
        let (mut jobs, mut results, mut workers) = (Vec::new(), Vec::new(), Vec::new());
        for (first, (cols, part)) in inference.split(threads).into_iter().enumerate() {
            let (job_tx, job_rx) = mpsc::channel();
            let (result_tx, result_rx) = mpsc::channel();
            workers.push(s.spawn(move || {
                let part = infer_part(first, threads, &cols, part, options, job_rx, result_tx);
                (cols, part)
            }));
            jobs.push(job_tx);
            results.push(result_rx);
        }
        Fanout {
            chunk: Chunk::new(),
            jobs,
            results,
            workers,
            in_flight: VecDeque::new(),
            headers,
            moji_rows: 0,
            examples: Vec::new(),
        }
    }

    fn push(&mut self, line: u64, fields: &[&str]) -> io::Result<()> {
        self.chunk.push(line, fields);
        if self.chunk.len() >= CHUNK_ROWS || self.chunk.text.len() >= CHUNK_BYTES {
            self.send()?;
        }
        Ok(())
    }

    fn send(&mut self) -> io::Result<()> {
        let chunk = Arc::new(std::mem::replace(&mut self.chunk, Chunk::new()));
        for job in &self.jobs {
            job.send(Arc::clone(&chunk)).map_err(|_| worker_died())?;
        }
        self.in_flight.push_back(chunk);
        if self.in_flight.len() > CHUNKS_AHEAD {
            self.collect()?;
        }
        Ok(())
    }

    /// Takes the oldest chunk's findings from every thread.
    fn collect(&mut self) -> io::Result<()> {
        let Some(chunk) = self.in_flight.pop_front() else {
            return Ok(());
        };
        let mut hits = Vec::new();
        for result in &self.results {
            hits.extend(result.recv().map_err(|_| worker_died())?);
        }
        hits.sort_unstable_by_key(|&(r, c, _)| (r, c));
        let mut last = None;
        for (r, c, kind) in hits {
            if last == Some(r) {
                continue;
            }
            last = Some(r);
            self.moji_rows += 1;
            if self.examples.len() < KEEP_EXAMPLES {
                self.examples.push(MojibakeReport {
                    line: chunk.lines[r],
                    column: self.headers.get(c).cloned().unwrap_or_default(),
                    kind: kind.to_string(),
                });
            }
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<(ColumnInference, u64, Vec<MojibakeReport>)> {
        if self.chunk.len() > 0 {
            self.send()?;
        }
        while !self.in_flight.is_empty() {
            self.collect()?;
        }
        self.jobs.clear();
        let mut parts = Vec::new();
        for worker in self.workers {
            parts.push(worker.join().map_err(|_| worker_died())?);
        }
        Ok((ColumnInference::join(parts), self.moji_rows, self.examples))
    }
}

/// `1284512` → `1,284,512`.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[doc(hidden)]
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

impl Inspection {
    /// Plain-text report.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let mut kv = |k: &str, v: String| {
            let _ = writeln!(s, "{k:<14} {v}");
        };
        kv(
            "File",
            format!("{} ({})", self.file, human_bytes(self.bytes)),
        );
        let mut enc = format!(
            "{} (confidence {}: {})",
            self.encoding, self.encoding_confidence, self.encoding_reason
        );
        if !self.encoding_alternatives.is_empty() {
            let _ = write!(
                enc,
                "; also readable as {}, pass --encoding if unsure",
                self.encoding_alternatives.join(", ")
            );
        }
        kv("Encoding", enc);
        kv("Delimiter", self.delimiter.clone());
        kv("Header", if self.header { "yes" } else { "no" }.into());
        kv("Rows", thousands(self.rows));
        kv("Columns", self.columns.len().to_string());
        kv("Invalid rows", thousands(self.invalid_rows));
        kv("Mojibake rows", thousands(self.mojibake_rows));
        kv(
            "Period",
            self.period
                .clone()
                .unwrap_or_else(|| "(not in file name)".into()),
        );
        kv("Time", format!("{} ms", self.elapsed_ms));

        s.push_str("\nColumns:\n");
        let width = self
            .columns
            .iter()
            .map(|c| display_width(&c.name))
            .max()
            .unwrap_or(0)
            .max(4);
        let _ = writeln!(
            s,
            "  {}  {:<14}  {:>10}  {:>9}  notes",
            pad("name", width),
            "type",
            "nulls",
            "max chars"
        );
        for c in &self.columns {
            let ty = match c.ty {
                ColumnType::Decimal => format!("decimal({},{})", c.max_precision, c.max_scale),
                t => t.to_string(),
            };
            let mut notes = Vec::new();
            if c.overridden {
                notes.push("type given".to_string());
            }
            if c.formatted_numbers > 0 {
                notes.push(format!(
                    "{} formatted numbers",
                    thousands(c.formatted_numbers)
                ));
            }
            if c.type_errors > 0 {
                notes.push(format!("{} not {}", thousands(c.type_errors), c.ty));
            }
            let line = format!(
                "  {}  {:<14}  {:>10}  {:>9}  {}",
                pad(&c.name, width),
                ty,
                thousands(c.nulls),
                c.max_chars,
                notes.join(", ")
            );
            s.push_str(line.trim_end());
            s.push('\n');
        }
        if !self.warnings.is_empty() {
            s.push_str("\nWarnings:\n");
            for w in &self.warnings {
                let _ = writeln!(s, "  {w}");
            }
        }
        if !self.invalid_examples.is_empty() {
            s.push_str("\nInvalid rows:\n");
            for b in &self.invalid_examples {
                let _ = writeln!(s, "  line {}: {}", b.line, b.reason);
            }
            if self.invalid_rows > self.invalid_examples.len() as u64 {
                let _ = writeln!(
                    s,
                    "  ... and {} more",
                    thousands(self.invalid_rows - self.invalid_examples.len() as u64)
                );
            }
        }
        if !self.mojibake_examples.is_empty() {
            s.push_str("\nSuspected mojibake:\n");
            for m in &self.mojibake_examples {
                let _ = writeln!(s, "  line {}, column {}: {}", m.line, m.column, m.kind);
            }
        }
        s
    }
}

/// Terminal width: CJK and full-width characters take two columns.
#[doc(hidden)]
pub fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let u = c as u32;
            let wide = (0x1100..=0x115F).contains(&u)
                || (0x2E80..=0xA4CF).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0xF900..=0xFAFF).contains(&u)
                || (0xFE30..=0xFE4F).contains(&u)
                || (0xFF00..=0xFF60).contains(&u)
                || (0xFFE0..=0xFFE6).contains(&u)
                || (0x20000..=0x3FFFD).contains(&u);
            if wide { 2 } else { 1 }
        })
        .sum()
}

#[doc(hidden)]
pub fn pad(s: &str, width: usize) -> String {
    let w = display_width(s);
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_284_512), "1,284,512");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
    }

    /// The report does not depend on the number of column threads.
    #[test]
    fn same_report_on_any_number_of_threads() {
        let mut csv = String::from("code,date,amount,note,flag\n");
        for i in 0..5000 {
            let date = if i == 4321 {
                "not a date".to_string()
            } else {
                format!("2026/11/{:02}", i % 28 + 1)
            };
            let amount = match i % 7 {
                0 => format!("{},{:03}", i / 1000 + 1, i % 1000),
                1 => format!("▲{i}"),
                2 => format!("-{i}.25"),
                _ => i.to_string(),
            };
            let note = match i % 997 {
                0 => "縺ゅ≠縺".to_string(),
                1 => "Ã©t\u{e9}".to_string(),
                2 => "\u{FFFD}x".to_string(),
                _ => format!("備考{i}"),
            };
            let flag = if i % 1300 == 5 {
                "縺繧"
            } else if i % 2 == 0 {
                "true"
            } else {
                "FALSE"
            };
            if i % 1111 == 3 {
                csv.push_str("short,row\n");
            }
            csv.push_str(&format!("{i:05},{date},\"{amount}\",{note},{flag}\n"));
        }
        let dir =
            std::env::temp_dir().join(format!("hoppin-inspect-threads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.csv");
        std::fs::write(&path, csv).unwrap();
        let types = [("amount".to_string(), ColumnType::Integer)];
        let report = |threads| {
            let mut r = inspect_on(&path, CsvOptions::default(), &types, Some(threads)).unwrap();
            r.elapsed_ms = 0;
            serde_json::to_string(&r).unwrap()
        };
        let one = report(1);
        assert!(!one.contains("\"mojibake_rows\":0,"), "{one}");
        assert!(!one.contains("\"invalid_rows\":0,"), "{one}");
        for threads in 2..=6 {
            assert_eq!(report(threads), one, "{threads} threads");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn widths() {
        assert_eq!(display_width("金額"), 4);
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("매출"), 4);
        assert_eq!(pad("金額", 6), "金額  ");
    }
}
