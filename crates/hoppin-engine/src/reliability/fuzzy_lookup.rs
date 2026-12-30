//! Finds the closest rows of a second input, as Hop's Fuzzy match does.
use super::{FuzzyAlgorithm, FuzzyLookupOptions, FuzzyMode, add, column, err};
use crate::edit_distance::Pattern;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use std::collections::HashMap;

/// The most matches `all` and `concat` keep, as in Hop.
const MAX_MATCHES: usize = 100;

/// With this many entries, comparing a row costs enough to share rows out
/// among threads.
const MANY_ENTRIES: usize = 5_000;
/// Rows held back to be compared together, for each thread.
const ROWS_PER_THREAD: usize = 256;
const MOST_THREADS: usize = 8;

struct Entry {
    key: String,
    /// The key as compared: lowercased, or its phonetic code.
    compared: Vec<u16>,
    values: Vec<Value>,
}

/// Which characters a text holds, one of 128 bits for each.
fn characters(text: &[u16]) -> u128 {
    text.iter().fold(0, |held, &c| {
        held | 1 << (u32::from(c).wrapping_mul(0x9E37_79B1) >> 25)
    })
}

/// Whether more than `n` bits are set, without counting them all.
fn more_than(mut bits: u128, n: i64) -> bool {
    for _ in 0..n.min(128) {
        bits &= bits.wrapping_sub(1);
    }
    bits != 0
}

#[derive(Clone)]
enum Score {
    Distance(i64),
    Code(String),
}

#[derive(Clone)]
struct Found {
    entry: usize,
    score: Score,
}

impl Found {
    fn rank(&self) -> i64 {
        match self.score {
            Score::Distance(d) => d,
            Score::Code(_) => 0,
        }
    }
}

/// The matches kept, worst first, in the order Java's `PriorityQueue` holds
/// them, which decides the order of equal matches.
#[derive(Default)]
struct Heap(Vec<Found>);

impl Heap {
    fn offer(&mut self, found: Found, keep: usize) {
        if self.0.len() >= keep {
            if found.rank() >= self.0[0].rank() {
                return;
            }
            self.pop();
        }
        let mut at = self.0.len();
        self.0.push(found);
        while at > 0 {
            let parent = (at - 1) / 2;
            if self.0[at].rank() <= self.0[parent].rank() {
                break;
            }
            self.0.swap(at, parent);
            at = parent;
        }
    }

    fn pop(&mut self) {
        self.0.swap_remove(0);
        let mut at = 0;
        loop {
            let mut child = 2 * at + 1;
            if child >= self.0.len() {
                break;
            }
            if child + 1 < self.0.len() && self.0[child].rank() < self.0[child + 1].rank() {
                child += 1;
            }
            if self.0[at].rank() >= self.0[child].rank() {
                break;
            }
            self.0.swap(at, child);
            at = child;
        }
    }
}

pub struct FuzzyLookup {
    options: FuzzyLookupOptions,
    reference: Option<Schema>,
    main: usize,
    key: usize,
    values: Vec<usize>,
    entries: Vec<Entry>,
    /// Levenshtein: the length and [`characters`] of each entry, side by
    /// side so that most entries are passed over without being read.
    held_by: Vec<(u128, usize)>,
    /// Soundex: the entries of each code, in the order read.
    codes: HashMap<Vec<u16>, Vec<usize>>,
    held: Vec<Row>,
    /// Above 1, rows are compared in groups on this many threads.
    threads: usize,
    complete: bool,
}

impl FuzzyLookup {
    pub fn new(options: FuzzyLookupOptions) -> Self {
        Self {
            options,
            reference: None,
            main: 0,
            key: 0,
            values: Vec::new(),
            entries: Vec::new(),
            held_by: Vec::new(),
            codes: HashMap::new(),
            held: Vec::new(),
            threads: 1,
            complete: false,
        }
    }

    fn compared(&self, text: &str) -> Result<Vec<u16>, DataError> {
        Ok(match self.options.algorithm {
            FuzzyAlgorithm::Soundex => soundex(text)?.encode_utf16().collect(),
            FuzzyAlgorithm::Levenshtein if self.options.case_sensitive => {
                text.encode_utf16().collect()
            }
            FuzzyAlgorithm::Levenshtein => text.to_lowercase().encode_utf16().collect(),
        })
    }

    /// The output rows of one main row: one, or one per match with `all`.
    fn matched(&self, row: Row) -> Result<Vec<Row>, DataError> {
        let concat = self.options.mode == FuzzyMode::Concat;
        let width = 1
            + usize::from(self.options.score_column.is_some())
            + if concat { 0 } else { self.values.len() };
        let empty = |mut row: Row| {
            row.values.extend(std::iter::repeat_n(Value::Null, width));
            vec![row]
        };
        let value = &row.values[self.main];
        if value.is_null() {
            return Ok(empty(row));
        }
        let wanted = self.compared(&value.to_string())?;
        let keep = match self.options.mode {
            FuzzyMode::Closest => 1,
            _ => self.options.max_matches.clamp(1, MAX_MATCHES),
        };
        let phonetic = self.options.algorithm == FuzzyAlgorithm::Soundex;
        let mut heap = Heap::default();
        // Hop takes the last of the equal phonetic matches as the closest.
        let mut last = None;
        if phonetic {
            for &i in self.codes.get(&wanted).map_or(&[][..], Vec::as_slice) {
                let code = String::from_utf16_lossy(&self.entries[i].compared);
                let found = Found {
                    entry: i,
                    score: Score::Code(code),
                };
                if self.options.mode == FuzzyMode::Closest {
                    last = Some(found);
                } else {
                    heap.offer(found, keep);
                }
            }
        } else {
            let pattern = Pattern::new(&wanted);
            let held = characters(&wanted);
            for (i, &(other, len)) in self.held_by.iter().enumerate() {
                // Only a smaller distance than the worst kept one gets in.
                let max = match heap.0.first() {
                    Some(worst) if heap.0.len() >= keep => self.options.max.min(worst.rank() - 1),
                    _ => self.options.max,
                };
                // The lengths alone differ by this many edits.
                if len.abs_diff(wanted.len()) as i64 > max {
                    continue;
                }
                // Each edit takes away, or brings in, one character at
                // most, so this many are needed as well.
                if more_than(held & !other, max) || more_than(other & !held, max) {
                    continue;
                }
                let entry = &self.entries[i];
                let d = pattern.distance_within(&entry.compared, max.max(0) as usize) as i64;
                if d < self.options.min || d > max {
                    continue;
                }
                heap.offer(
                    Found {
                        entry: i,
                        score: Score::Distance(d),
                    },
                    keep,
                );
            }
        }
        let mut found = match last {
            Some(found) => vec![found],
            None => heap.0,
        };
        found.sort_by_key(Found::rank);
        if found.is_empty() {
            return Ok(empty(row));
        }
        let measure = |f: &Found| match &f.score {
            Score::Distance(d) => Value::Int(*d),
            Score::Code(c) => Value::Text(c.clone()),
        };
        if concat {
            let sep = &self.options.separator;
            let mut row = row;
            let keys: Vec<&str> = found.iter().map(|f| &*self.entries[f.entry].key).collect();
            row.values.push(Value::Text(keys.join(sep)));
            if self.options.score_column.is_some() {
                let scores: Vec<String> = found.iter().map(|f| measure(f).to_string()).collect();
                row.values.push(Value::Text(scores.join(sep)));
            }
            return Ok(vec![row]);
        }
        Ok(found
            .iter()
            .map(|f| {
                let entry = &self.entries[f.entry];
                let mut out = row.clone();
                out.values.push(Value::Text(entry.key.clone()));
                if self.options.score_column.is_some() {
                    out.values.push(measure(f));
                }
                out.values.extend(entry.values.iter().cloned());
                out
            })
            .collect())
    }

    /// The output rows of `rows`, in their order.
    fn all(&self, mut rows: Vec<Row>) -> Result<Vec<Row>, DataError> {
        let each = |rows: Vec<Row>| {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                out.extend(self.matched(row)?);
            }
            Ok::<_, DataError>(out)
        };
        if self.threads < 2 || rows.len() < 2 {
            return each(rows);
        }
        let size = rows.len().div_ceil(self.threads);
        std::thread::scope(|scope| {
            let mut parts = Vec::with_capacity(self.threads);
            while rows.len() > size {
                let rest = rows.split_off(size);
                let part = std::mem::replace(&mut rows, rest);
                parts.push(scope.spawn(move || each(part)));
            }
            let last = each(rows);
            let mut out = Vec::new();
            for part in parts {
                out.extend(
                    part.join()
                        .unwrap_or_else(|p| std::panic::resume_unwind(p))?,
                );
            }
            out.extend(last?);
            Ok(out)
        })
    }
}

/// US English Soundex, as Apache Commons Codec computes it.
fn soundex(text: &str) -> Result<String, DataError> {
    const CODES: &[u8; 26] = b"01230120022455012623010202";
    let mut letters = Vec::new();
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        let c = c.to_uppercase().next().unwrap_or(c);
        if !c.is_ascii_uppercase() {
            return Err(err(format!("Soundex has no code for `{c}`")));
        }
        letters.push(c as u8);
    }
    let Some(&first) = letters.first() else {
        return Ok(String::new());
    };
    let code = |c: u8| CODES[usize::from(c - b'A')];
    let mut out = String::from(first as char);
    let mut previous = code(first);
    for &c in &letters[1..] {
        if out.len() == 4 {
            break;
        }
        // H and W do not separate two letters of the same code.
        if c == b'H' || c == b'W' {
            continue;
        }
        let d = code(c);
        if d != b'0' && d != previous {
            out.push(d as char);
        }
        previous = d;
    }
    while out.len() < 4 {
        out.push('0');
    }
    Ok(out)
}

impl Transform for FuzzyLookup {
    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.reference = Some(schema.clone());
        Ok(())
    }

    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let reference = self
            .reference
            .as_ref()
            .ok_or_else(|| err("fuzzy-lookup needs the step named by `from`"))?;
        self.main = column(input, &self.options.column)?;
        self.key = column(reference, &self.options.lookup_column)?;
        let mut out = input.clone();
        add(&mut out, &self.options.match_column, DataType::String)?;
        let concat = self.options.mode == FuzzyMode::Concat;
        if let Some(name) = &self.options.score_column {
            let ty = if concat || self.options.algorithm == FuzzyAlgorithm::Soundex {
                DataType::String
            } else {
                DataType::Integer
            };
            add(&mut out, name, ty)?;
        }
        self.values.clear();
        for super::FuzzyValue {
            column: from,
            name: to,
        } in &self.options.values
        {
            let at = column(reference, from)?;
            self.values.push(at);
            // Hop adds no lookup columns to a concatenated match.
            if !concat {
                add(&mut out, to, reference.fields[at].ty)?;
            }
        }
        Ok(out)
    }

    fn apply_second(&mut self, row: Row) -> Result<(), DataError> {
        let key = row.values[self.key].to_string();
        let compared = self.compared(&key)?;
        if self.options.algorithm == FuzzyAlgorithm::Soundex {
            let entry = self.entries.len();
            self.codes.entry(compared.clone()).or_default().push(entry);
        } else {
            self.held_by.push((characters(&compared), compared.len()));
        }
        self.entries.push(Entry {
            compared,
            values: self.values.iter().map(|&i| row.values[i].clone()).collect(),
            key,
        });
        Ok(())
    }

    fn second_done(&mut self) -> Result<Rows<'_>, DataError> {
        self.complete = true;
        // Soundex looks its code up, which one thread does at once.
        if self.options.algorithm == FuzzyAlgorithm::Levenshtein
            && self.entries.len() >= MANY_ENTRIES
        {
            let threads = hoppin_core::limits::threads();
            self.threads = match hoppin_core::limits::asked_threads() {
                Some(_) => threads,
                None => threads.min(MOST_THREADS),
            };
        }
        let held = std::mem::take(&mut self.held);
        Ok(Box::new(self.all(held)?.into_iter().map(Ok)))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if !self.complete {
            self.held.push(row);
            return Ok(Outcome::Hold);
        }
        if self.threads > 1 {
            self.held.push(row);
            if self.held.len() < self.threads * ROWS_PER_THREAD {
                return Ok(Outcome::Hold);
            }
            let held = std::mem::take(&mut self.held);
            return Ok(Outcome::Many(self.all(held)?));
        }
        let mut rows = self.matched(row)?;
        Ok(match rows.len() {
            1 => Outcome::Keep(rows.pop().expect("one row")),
            _ => Outcome::Many(rows),
        })
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let held = std::mem::take(&mut self.held);
        Ok(Box::new(self.all(held)?.into_iter().map(Ok)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names of a few characters, the same every run.
    fn name(i: usize) -> String {
        const CHARS: [char; 9] = ['a', 'b', 'c', 'd', 'あ', 'ア', '株', '式', '社'];
        let mut n = i.wrapping_mul(2_654_435_761);
        (0..3 + i % 5)
            .map(|_| {
                n /= 3;
                let c = CHARS[n % CHARS.len()];
                n = n.wrapping_mul(31).wrapping_add(i);
                c
            })
            .collect()
    }

    #[test]
    fn passes_over_no_entry_within_reach() {
        let units = |i| name(i).encode_utf16().collect::<Vec<u16>>();
        for a in 0..300 {
            let pattern = Pattern::new(&units(a));
            for b in 0..300 {
                let max = pattern.distance(&units(b)) as i64;
                let (x, y) = (characters(&units(a)), characters(&units(b)));
                assert!(!more_than(x & !y, max) && !more_than(y & !x, max));
            }
        }
        assert!(more_than(0b111, 2));
        assert!(!more_than(0b111, 3));
    }

    #[test]
    fn several_threads_give_the_rows_of_one() {
        let mut lookup = FuzzyLookup::new(FuzzyLookupOptions {
            from: "m".into(),
            column: "q".into(),
            lookup_column: "q".into(),
            algorithm: FuzzyAlgorithm::Levenshtein,
            mode: FuzzyMode::All,
            min: 0,
            max: 2,
            max_matches: 4,
            separator: ",".into(),
            case_sensitive: false,
            match_column: "match".into(),
            score_column: Some("score".into()),
            values: Vec::new(),
        });
        let row = |row, text: String| Row {
            row,
            values: vec![Value::Text(text)],
        };
        for i in 0..500 {
            lookup.apply_second(row(i as u64, name(i))).unwrap();
        }
        let asked = || (0..203).map(|i| row(i as u64, name(i * 7))).collect();
        let one = lookup.all(asked()).unwrap();
        lookup.threads = 4;
        assert_eq!(lookup.all(asked()).unwrap(), one);
        assert!(one.len() >= 203);
    }
}
