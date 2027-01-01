//! Layouts that are not plain delimited text: escaped quotes, spaces after
//! the delimiter, and columns lined up with spaces.

use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use hoppin_encoding::{DecodeReader, ErrorMode, TextEncoding};

use crate::BadReason;
use crate::structure::{Record, open_plain};

/// Lines looked at to find the columns.
const SAMPLE_LINES: usize = 1000;

fn rows_of_one_width(text: &str, delimiter: u8, quote: u8, escape: Option<u8>) -> usize {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .quote(quote)
        .escape(escape)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut counts = std::collections::BTreeMap::<usize, usize>::new();
    for r in reader.records().take(200).filter_map(Result::ok) {
        *counts.entry(r.len()).or_default() += 1;
    }
    counts.into_values().max().unwrap_or(0)
}

/// `\` or NUL, if reading it as an escape inside quotes gives more rows of
/// one width.
pub(crate) fn escape(text: &str, delimiter: u8, quote: u8) -> Option<u8> {
    if quote == 0 {
        return None;
    }
    let plain = rows_of_one_width(text, delimiter, quote, None);
    [b'\\', 0].into_iter().find(|&e| {
        let pair = [char::from(e), char::from(quote)]
            .iter()
            .collect::<String>();
        if !text.contains(&pair) {
            return false;
        }
        // An escaped quote right before the closing one cannot be read as
        // doubled quotes, so an equal count is enough then.
        let closing = format!("{pair}{}", char::from(quote));
        let ends_value = [char::from(delimiter), '\r', '\n']
            .iter()
            .any(|end| text.contains(&format!("{closing}{end}")));
        let escaped = rows_of_one_width(text, delimiter, quote, Some(e));
        escaped > plain || (ends_value && escaped >= plain)
    })
}

/// Whether nearly every value after a delimiter starts with a space.
pub(crate) fn spaces_follow(text: &str, delimiter: u8, quote: u8) -> bool {
    if delimiter == b' ' || delimiter == b'\t' {
        return false;
    }
    let (mut after, mut spaced) = (0usize, 0usize);
    for row in crate::sniff::parse(text, delimiter, quote, 50) {
        for v in row.iter().skip(1).filter(|v| !v.is_empty()) {
            after += 1;
            spaced += usize::from(v.starts_with(' '));
        }
    }
    after >= 4 && spaced * 10 >= after * 9
}

/// Columns a character takes in a fixed-pitch printout.
fn width(c: char) -> usize {
    match u32::from(c) {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x2_0000..=0x3_FFFD => 2,
        _ => 1,
    }
}

/// Each character of `line` with the column it starts at.
fn cells(line: &str) -> Vec<(usize, char)> {
    let mut at = 0;
    line.chars()
        .map(|c| {
            let here = at;
            at += width(c);
            (here, c)
        })
        .collect()
}

/// Where the words of a line start, as columns.
fn word_starts(cells: &[(usize, char)]) -> Vec<usize> {
    let mut before = ' ';
    let mut starts = Vec::new();
    for &(at, c) in cells {
        if c != ' ' && before == ' ' {
            starts.push(at);
        }
        before = c;
    }
    starts
}

/// The columns of a text lined up with spaces: the word starts of the line
/// (the header) with the most words that have a space before them in nearly
/// every line. Empty when the text is not laid out that way.
pub(crate) fn column_starts(text: &str) -> Vec<usize> {
    let lines: Vec<Vec<(usize, char)>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(SAMPLE_LINES)
        .map(cells)
        .collect();
    if lines.len() < 3 {
        return Vec::new();
    }
    // Lines up to this share may cross a column: titles, notes, headings.
    let allowed = (lines.len() / 50).max(1);
    let mut crossing = std::collections::HashMap::<usize, usize>::new();
    // Titles and notes have no run of spaces, and may cross any column.
    let gapped = |l: &[(usize, char)]| l.windows(2).any(|w| w[0].1 == ' ' && w[1].1 == ' ');
    for line in lines.iter().filter(|l| gapped(l)) {
        let mut taken = std::collections::HashSet::new();
        for &(at, c) in line {
            if c != ' ' {
                // A column starting right after this cell would cut it.
                for next in at + 1..=at + width(c) {
                    taken.insert(next);
                }
            }
        }
        for at in taken {
            *crossing.entry(at).or_default() += 1;
        }
    }
    let clear = |at: &usize| *at == 0 || crossing.get(at).copied().unwrap_or(0) <= allowed;
    let candidates: Vec<Vec<usize>> = lines
        .iter()
        .take(50)
        .map(|line| word_starts(line).into_iter().filter(clear).collect())
        .collect();
    // The header is the first line with at least as many words as most lines
    // have: a value of two words, as a person's name, does not add a column,
    // and an empty column does not remove one.
    let mut counts = std::collections::BTreeMap::<usize, usize>::new();
    for c in candidates.iter().filter(|c| c.len() >= 2) {
        *counts.entry(c.len()).or_default() += 1;
    }
    let Some((&usual, _)) = counts.iter().max_by_key(|&(w, n)| (n, w)) else {
        return Vec::new();
    };
    let best = candidates
        .into_iter()
        .find(|c| c.len() >= usual)
        .unwrap_or_default();
    // Ordinary prose lines up by chance only in its first words.
    let wide_gaps = lines.iter().filter(|l| gapped(l)).count();
    if wide_gaps * 2 < lines.len() {
        return Vec::new();
    }
    best
}

/// Records of a file whose columns start at fixed places.
pub(crate) struct FixedLines {
    inner: BufReader<DecodeReader<Box<dyn Read>>>,
    starts: Vec<usize>,
    quote: char,
    line: u64,
    /// Lines up to here may be titles or headings that cross columns.
    free_lines: u64,
}

impl FixedLines {
    pub(crate) fn open(
        path: &Path,
        encoding: TextEncoding,
        starts: Vec<usize>,
        quote: u8,
        free_lines: u64,
    ) -> io::Result<FixedLines> {
        let decoder = DecodeReader::new(open_plain(path)?, encoding, ErrorMode::Replace);
        Ok(FixedLines {
            inner: BufReader::new(decoder),
            starts,
            quote: char::from(quote),
            line: 0,
            free_lines,
        })
    }

    pub(crate) fn next_record(&mut self) -> Option<io::Result<Record>> {
        let mut text = String::new();
        loop {
            text.clear();
            match self.inner.read_line(&mut text) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) => return Some(Err(e)),
            }
            self.line += 1;
            let line = text.trim_end_matches(['\r', '\n']);
            let line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
            if !line.trim().is_empty() {
                return Some(Ok(self.split(line)));
            }
        }
    }

    fn split(&self, line: &str) -> Record {
        let cells = cells(line);
        let mut fields = vec![String::new(); self.starts.len()];
        let column = |at: usize| self.starts.partition_point(|&s| s <= at).saturating_sub(1);
        // A value that runs into the next column.
        let crosses = cells
            .windows(2)
            .any(|w| w[0].1 != ' ' && w[1].1 != ' ' && column(w[0].0) != column(w[1].0));
        let mut bad = None;
        if crosses {
            // Each run of words goes to the column it starts in.
            let mut runs = 0;
            let mut into = None;
            let mut spaces = 2;
            for &(at, c) in &cells {
                if c == ' ' {
                    spaces += 1;
                    continue;
                }
                if spaces >= 2 {
                    into = Some(column(at));
                    runs += 1;
                } else if spaces == 1 {
                    if let Some(i) = into {
                        fields[i].push(' ');
                    }
                }
                if let Some(i) = into {
                    fields[i].push(c);
                }
                spaces = 0;
            }
            if self.line > self.free_lines {
                bad = Some(BadReason::FieldCount {
                    expected: self.starts.len(),
                    found: runs,
                });
            }
        } else {
            for &(at, c) in &cells {
                fields[column(at)].push(c);
            }
        }
        for f in &mut fields {
            *f = self.unquote(f.trim());
        }
        Record {
            line: self.line,
            fields,
            bad,
        }
    }

    fn unquote(&self, v: &str) -> String {
        match v
            .strip_prefix(self.quote)
            .and_then(|v| v.strip_suffix(self.quote))
        {
            Some(inner) => inner.replace(
                &format!("{0}{0}", self.quote),
                &self.quote.to_string(),
            ),
            None => v.to_string(),
        }
    }
}
