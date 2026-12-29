//! Finds the closest rows of a second input, as Hop's Fuzzy match does.
use super::{FuzzyAlgorithm, FuzzyLookupOptions, FuzzyMode, add, column, err};
use crate::edit_distance::Pattern;
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use std::collections::HashMap;

/// The most matches `all` and `concat` keep, as in Hop.
const MAX_MATCHES: usize = 100;

struct Entry {
    key: String,
    /// The key as compared: lowercased, or its phonetic code.
    compared: Vec<u16>,
    values: Vec<Value>,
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
    /// Soundex: the entries of each code, in the order read.
    codes: HashMap<Vec<u16>, Vec<usize>>,
    held: Vec<Row>,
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
            codes: HashMap::new(),
            held: Vec::new(),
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
            for (i, entry) in self.entries.iter().enumerate() {
                // Only a smaller distance than the worst kept one gets in.
                let max = match heap.0.first() {
                    Some(worst) if heap.0.len() >= keep => self.options.max.min(worst.rank() - 1),
                    _ => self.options.max,
                };
                // The lengths alone differ by this many edits.
                if entry.compared.len().abs_diff(wanted.len()) as i64 > max {
                    continue;
                }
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

    fn all(&self, rows: Vec<Row>) -> Result<Vec<Row>, DataError> {
        let mut out = Vec::new();
        for row in rows {
            out.extend(self.matched(row)?);
        }
        Ok(out)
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
        let held = std::mem::take(&mut self.held);
        Ok(Box::new(self.all(held)?.into_iter().map(Ok)))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if !self.complete {
            self.held.push(row);
            return Ok(Outcome::Hold);
        }
        let mut rows = self.matched(row)?;
        Ok(match rows.len() {
            1 => Outcome::Keep(rows.pop().expect("one row")),
            _ => Outcome::Many(rows),
        })
    }
}
