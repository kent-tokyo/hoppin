//! Splits a text into chunks, as Hop's Text Chunker does: by characters at
//! whitespace, by paragraphs, or by Markdown sections. Positions and sizes
//! count UTF-16 units, as in Hop.
use super::{ChunkStrategy, TextChunkOptions, add, column, err};
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};
use regex::Regex;

#[derive(Debug, PartialEq)]
struct Chunk {
    text: String,
    start: usize,
}

/// Java's `Character.isWhitespace`.
fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | '\u{1c}'..='\u{1f}')
        || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Chunks of at most `size`, ending at whitespace where there is some.
fn by_characters(text: &str, size: usize, overlap: i64) -> Vec<Chunk> {
    let text: Vec<u16> = text.encode_utf16().collect();
    let chunk = |start: usize, end: usize| Chunk {
        // Half a surrogate pair is written as `?`, as Java writes it.
        text: char::decode_utf16(text[start..end].iter().copied())
            .map(|c| c.unwrap_or('?'))
            .collect(),
        start,
    };
    let mut chunks = Vec::new();
    if text.is_empty() || size == 0 {
        return chunks;
    }
    if overlap < 0 {
        return vec![chunk(0, text.len())];
    }
    let overlap = (overlap as usize).min(size - 1);
    let mut start = 0;
    while start < text.len() {
        let end = start.saturating_add(size).min(text.len());
        if end == text.len() {
            chunks.push(chunk(start, end));
            break;
        }
        let cut = (start..end)
            .rev()
            .find(|&i| char::from_u32(u32::from(text[i])).is_some_and(is_space))
            .map_or(end, |i| i + 1);
        chunks.push(chunk(start, cut));
        start = if overlap > 0 {
            (start + 1).max(cut.saturating_sub(overlap))
        } else {
            cut
        };
    }
    chunks
}

/// Whole paragraphs together while they fit; a longer one is split.
fn by_paragraphs(text: &str, separator: &Regex, size: usize, overlap: i64) -> Vec<Chunk> {
    if text.is_empty() {
        return Vec::new();
    }
    let whole = || {
        vec![Chunk {
            text: text.into(),
            start: 0,
        }]
    };
    if size == 0 {
        return whole();
    }
    // Byte ranges.
    let mut paragraphs = Vec::new();
    let mut from = 0;
    for m in separator.find_iter(text) {
        if m.start() > from {
            paragraphs.push((from, m.start()));
        }
        from = m.end();
    }
    if text.len() > from {
        paragraphs.push((from, text.len()));
    }
    if paragraphs.is_empty() {
        return whole();
    }
    let slice = |(a, b): (usize, usize)| Chunk {
        text: text[a..b].into(),
        start: units(&text[..a]),
    };
    let mut chunks = Vec::new();
    let mut held: Option<(usize, usize)> = None;
    for (a, b) in paragraphs {
        if units(&text[a..b]) > size {
            chunks.extend(held.take().map(slice));
            let at = units(&text[..a]);
            chunks.extend(
                by_characters(&text[a..b], size, overlap)
                    .into_iter()
                    .map(|c| Chunk {
                        start: at + c.start,
                        ..c
                    }),
            );
            continue;
        }
        held = Some(match held {
            Some((first, _)) if units(&text[first..b]) <= size => (first, b),
            Some(range) => {
                chunks.push(slice(range));
                (a, b)
            }
            None => (a, b),
        });
    }
    chunks.extend(held.map(slice));
    chunks
}

/// Markdown sections under their heading paths; a longer one is split.
fn by_sections(text: &str, heading: &Regex, size: usize, overlap: i64) -> Vec<Chunk> {
    if text.is_empty() || size == 0 {
        return Vec::new();
    }
    let headings: Vec<_> = heading
        .captures_iter(text)
        .map(|c| {
            let all = c.get(0).expect("match");
            let title = c[2].trim_matches(|x: char| x <= ' ').to_string();
            (c[1].len(), title, all.start(), all.end())
        })
        .collect();
    // (heading path, body, start)
    let mut sections: Vec<(String, &str, usize)> = Vec::new();
    let before = headings.first().map_or(text.len(), |h| h.2);
    if !strip(&text[..before]).is_empty() {
        sections.push((String::new(), strip(&text[..before]), 0));
    }
    let mut path: Vec<(usize, String)> = Vec::new();
    for (i, (level, title, start, end)) in headings.iter().enumerate() {
        path.retain(|(l, _)| l < level);
        path.push((*level, title.clone()));
        let until = headings.get(i + 1).map_or(text.len(), |h| h.2);
        let body = strip(&text[*end..until]);
        if !body.is_empty() {
            let names: Vec<&str> = path
                .iter()
                .map(|(_, t)| t.as_str())
                .filter(|t| !t.is_empty())
                .collect();
            sections.push((names.join(" > "), body, units(&text[..*start])));
        }
    }
    let unblank = |chunks: Vec<Chunk>| -> Vec<Chunk> {
        chunks
            .into_iter()
            .filter(|c| !strip(&c.text).is_empty())
            .collect()
    };
    if sections.is_empty() {
        return unblank(by_characters(text, size, overlap));
    }
    let mut chunks = Vec::new();
    for (crumbs, body, start) in sections {
        let prefix = if crumbs.is_empty() {
            String::new()
        } else {
            format!("{crumbs}\n\n")
        };
        let whole = format!("{prefix}{body}");
        if units(&whole) <= size {
            chunks.push(Chunk { text: whole, start });
            continue;
        }
        let room = size.saturating_sub(units(&prefix)).max(1);
        chunks.extend(
            unblank(by_characters(body, room, overlap))
                .into_iter()
                .map(|c| Chunk {
                    text: format!("{prefix}{}", c.text),
                    start: start + c.start,
                }),
        );
    }
    if chunks.is_empty() {
        return unblank(by_characters(text, size, overlap));
    }
    chunks
}

pub struct TextChunk {
    options: TextChunkOptions,
    separator: Regex,
    text: usize,
    id: Option<usize>,
    /// The number the next row without an id column gets.
    next: u64,
}

impl TextChunk {
    pub fn new(options: TextChunkOptions) -> Self {
        const BREAK: &str = r"(?:\r\n|[\n\x0B\x0C\r\x{85}\x{2028}\x{2029}])";
        let separator = match options.strategy {
            ChunkStrategy::Markdown => {
                r"(?mR)^(#{1,6})[ \t\n\x0B\x0C\r]+([^\r\n\x{85}\x{2028}\x{2029}]+)$".to_string()
            }
            _ if !options.separator.is_empty() => regex::escape(&options.separator),
            _ => format!(r"{BREAK}[ \t\n\x0B\x0C\r]*{BREAK}"),
        };
        Self {
            separator: Regex::new(&separator).expect("an escaped or fixed expression"),
            options,
            text: 0,
            id: None,
            next: 0,
        }
    }

    fn chunks(&self, text: &str) -> Vec<Chunk> {
        let o = &self.options;
        match o.strategy {
            ChunkStrategy::Character => by_characters(text, o.size, o.overlap),
            ChunkStrategy::Paragraph => by_paragraphs(text, &self.separator, o.size, o.overlap),
            ChunkStrategy::Markdown => by_sections(text, &self.separator, o.size, o.overlap),
        }
    }
}

impl Transform for TextChunk {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let o = &self.options;
        self.text = column(input, &o.column)?;
        self.id = o
            .source_id_column
            .as_deref()
            .map(|c| column(input, c))
            .transpose()?;
        let mut out = input.clone();
        add(&mut out, &o.chunk_column, DataType::String)?;
        for (name, ty) in [
            (&o.index_column, DataType::Integer),
            (&o.position_column, DataType::Integer),
            (&o.id_column, DataType::String),
            (&o.count_column, DataType::Integer),
        ] {
            if let Some(name) = name {
                add(&mut out, name, ty)?;
            }
        }
        if o.size > 1 << 30 {
            return Err(err("text-chunk size is too large"));
        }
        Ok(out)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let value = &row.values[self.text];
        let chunks = if value.is_null() {
            Vec::new()
        } else {
            self.chunks(&value.to_string())
        };
        let id = match self.id {
            Some(i) => row.values[i].clone(),
            None => {
                self.next += 1;
                Value::Text(format!("0_{}", self.next - 1))
            }
        };
        let total = chunks.len();
        let o = &self.options;
        let made = |index: usize, chunk: Chunk| {
            let mut out = row.clone();
            out.values.push(Value::Text(chunk.text));
            if o.index_column.is_some() {
                out.values.push(Value::Int(index as i64));
            }
            if o.position_column.is_some() {
                out.values.push(Value::Int(chunk.start as i64));
            }
            if o.id_column.is_some() {
                out.values.push(id.clone());
            }
            if o.count_column.is_some() {
                out.values.push(Value::Int(total as i64));
            }
            out
        };
        // A text without chunks still gives a row.
        if chunks.is_empty() {
            let empty = Chunk {
                text: String::new(),
                start: 0,
            };
            return Ok(Outcome::Keep(made(0, empty)));
        }
        Ok(Outcome::Many(
            chunks
                .into_iter()
                .enumerate()
                .map(|(i, c)| made(i, c))
                .collect(),
        ))
    }
}
