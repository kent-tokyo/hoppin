//! A faster scan of the worksheet XML for [`Layout`], for the plain XML that
//! spreadsheet writers produce.
//!
//! It only answers when it is sure to agree with the full parser in
//! `layout.rs`: anything unusual (comments, CDATA, entities where they
//! matter, mismatched tags, invalid UTF-8, ...) returns `None`, and the
//! caller parses the part again with quick-xml.

use std::io::Read;

use crate::layout::{Layout, parse_range};

const CHUNK: usize = 64 * 1024;

#[derive(Default)]
struct Scan {
    layout: Layout,
    hidden_cols: Vec<u32>,
    row_index: u32,
    in_cell: bool,
    has_f: bool,
    has_v: bool,
    in_v: bool,
    /// Names of the open elements, concatenated, and where each starts.
    names: String,
    open: Vec<usize>,
    /// Whether anything but the XML declaration may come now.
    started: bool,
}

/// The layout of the worksheet XML read from `reader`, or `None` when the
/// full parser has to decide.
pub(crate) fn scan<R: Read>(mut reader: R) -> Option<Layout> {
    let mut chunk = vec![0u8; CHUNK];
    // Bytes of a character cut off at the end of the last read.
    let mut carried = 0;
    let mut pending = String::new();
    let mut scan = Scan::default();
    let mut first = true;
    loop {
        let n = match reader.read(&mut chunk[carried..]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        let len = carried + n;
        let valid = match std::str::from_utf8(&chunk[..len]) {
            Ok(s) => s,
            Err(e) if e.error_len().is_none() && n > 0 => {
                std::str::from_utf8(&chunk[..e.valid_up_to()]).ok()?
            }
            Err(_) => return None,
        };
        pending.push_str(valid);
        let used = valid.len();
        chunk.copy_within(used..len, 0);
        carried = len - used;
        // The byte order mark is skipped, as the full parser does.
        if first && !pending.is_empty() {
            if pending.starts_with('\u{feff}') {
                pending.drain(..'\u{feff}'.len_utf8());
            }
            first = false;
        }
        let done = scan.tokens(&pending)?;
        pending.drain(..done);
        if n == 0 {
            break;
        }
    }
    // Only text may be left, and every element closed.
    if pending.contains('<') || !scan.open.is_empty() {
        return None;
    }
    scan.text(&pending)?;
    scan.hidden_cols.sort_unstable();
    scan.hidden_cols.dedup();
    scan.layout.hidden_cols = scan.hidden_cols;
    Some(scan.layout)
}

impl Scan {
    /// Handles the complete tokens at the start of `s`; returns their length.
    fn tokens(&mut self, s: &str) -> Option<usize> {
        let mut pos = 0;
        while let Some(lt) = find(&s[pos..], b'<') {
            let lt = pos + lt;
            let Some(end) = tag_end(&s.as_bytes()[lt + 1..])? else {
                break;
            };
            let inner = &s[lt + 1..lt + 1 + end];
            self.text(&s[pos..lt])?;
            self.tag(inner)?;
            pos = lt + end + 2;
        }
        Some(pos)
    }

    fn text(&mut self, t: &str) -> Option<()> {
        if t.is_empty() {
            return Some(());
        }
        self.started = true;
        let mut rest = t;
        while let Some(amp) = find(rest, b'&') {
            // In a value, a reference is its own event for the full parser.
            if self.in_v {
                return None;
            }
            // Elsewhere it is ignored, when it is complete.
            let after = &rest[amp + 1..];
            let semi = find(after, b';')?;
            let name = &after.as_bytes()[..semi];
            if name.is_empty() || !name.iter().all(|&b| b == b'#' || b.is_ascii_alphanumeric()) {
                return None;
            }
            rest = &after[semi + 1..];
        }
        if self.in_v {
            self.has_v = true;
        }
        Some(())
    }

    /// `inner` is what is between `<` and `>`.
    fn tag(&mut self, inner: &str) -> Option<()> {
        if let Some(decl) = inner.strip_prefix('?') {
            // Only an XML declaration for UTF-8, at the very start.
            let attrs = decl.strip_suffix('?')?.strip_prefix("xml ")?;
            let utf8 = match attrs.split_once("encoding=") {
                None => true,
                Some((_, v)) => v.get(1..6).is_some_and(|v| v.eq_ignore_ascii_case("utf-8")),
            };
            if self.started || !utf8 || attrs.contains('<') {
                return None;
            }
            self.started = true;
            return Some(());
        }
        self.started = true;
        if let Some(name) = inner.strip_prefix('/') {
            let name = name.trim_end_matches([' ', '\t', '\r', '\n']);
            let start = self.open.pop()?;
            if &self.names[start..] != name {
                return None;
            }
            self.names.truncate(start);
            self.end(local(name));
            return Some(());
        }
        let (body, empty) = match inner.strip_suffix('/') {
            Some(body) => (body, true),
            None => (inner, false),
        };
        let name_len = body
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')))
            .unwrap_or(body.len());
        let (name, attrs) = body.split_at(name_len);
        if name.is_empty() || !(attrs.is_empty() || attrs.starts_with(is_space)) {
            return None;
        }
        if !empty {
            self.open.push(self.names.len());
            self.names.push_str(name);
        }
        self.start(local(name), attrs, empty)
    }

    fn start(&mut self, name: &str, attrs: &str, empty: bool) -> Option<()> {
        match name {
            "row" => {
                let [r, hidden] = attributes(attrs, ["r", "hidden"])?;
                self.row_index = r
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(self.row_index.checked_add(1)?);
                if matches!(hidden, Some("1" | "true")) {
                    self.layout
                        .hidden_rows
                        .insert(self.row_index.saturating_sub(1));
                }
            }
            "col" => {
                let [hidden, min, max] = attributes(attrs, ["hidden", "min", "max"])?;
                if matches!(hidden, Some("1" | "true")) {
                    let min = min.and_then(|v| v.parse::<u32>().ok());
                    let max = max.and_then(|v| v.parse::<u32>().ok());
                    if let (Some(min), Some(max)) = (min, max) {
                        // A <col> can cover every column up to 16384.
                        self.hidden_cols.extend((min.max(1) - 1)..max.min(16_384));
                    }
                }
            }
            "c" if !empty => (self.in_cell, self.has_f, self.has_v) = (true, false, false),
            "f" if self.in_cell => self.has_f = true,
            "v" if self.in_cell && !empty => self.in_v = true,
            "mergeCell" => {
                let [r] = attributes(attrs, ["ref"])?;
                if let Some(m) = r.and_then(parse_range) {
                    self.layout.merged.push(m);
                }
            }
            _ => {}
        }
        Some(())
    }

    fn end(&mut self, name: &str) {
        match name {
            "v" => self.in_v = false,
            "c" => {
                if self.has_f && !self.has_v {
                    self.layout.formulas_without_value += 1;
                }
                self.in_cell = false;
            }
            _ => {}
        }
    }
}

/// `s.find` for an ASCII byte. A plain loop: the pieces searched here are
/// mostly a few bytes, where `str::find` costs more to set up than to run.
fn find(s: &str, byte: u8) -> Option<usize> {
    s.bytes().position(|b| b == byte)
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The name without its namespace prefix.
fn local(name: &str) -> &str {
    find(name, b':').map_or(name, |i| &name[i + 1..])
}

/// Where the tag that starts after a `<` ends (the offset of its `>`), or
/// `Some(None)` when more input is needed. `None` for comments, CDATA,
/// doctypes and a `<` inside a tag.
fn tag_end(b: &[u8]) -> Option<Option<usize>> {
    if b.first() == Some(&b'!') {
        return None;
    }
    let mut quote = 0u8;
    for (i, &c) in b.iter().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else {
            match c {
                b'>' => return Some(Some(i)),
                b'"' | b'\'' => quote = c,
                b'<' => return None,
                _ => {}
            }
        }
    }
    Some(None)
}

/// The values of the `wanted` attributes (matched by local name). `None`
/// unless every attribute is plainly written, so there is nothing to
/// decode or normalize.
fn attributes<'a, const N: usize>(
    mut s: &'a str,
    wanted: [&str; N],
) -> Option<[Option<&'a str>; N]> {
    let mut out = [None; N];
    loop {
        s = s.trim_start_matches(is_space);
        if s.is_empty() {
            return Some(out);
        }
        let eq = find(s, b'=')?;
        let key = &s[..eq];
        if key.is_empty() || key.contains(|c: char| is_space(c) || c == '"' || c == '\'') {
            return None;
        }
        let rest = &s[eq + 1..];
        let quote = rest.chars().next().filter(|&c| c == '"' || c == '\'')?;
        let quoted = &rest[1..];
        let close = find(quoted, quote as u8)?;
        let (value, after) = (&quoted[..close], &quoted[close + 1..]);
        if value.bytes().any(|b| b == b'&' || b == b'<' || b < 0x20) {
            return None;
        }
        if !(after.is_empty() || after.starts_with(is_space)) {
            return None;
        }
        if let Some(i) = wanted.iter().position(|w| *w == local(key)) {
            // Two of the same name: the full parser decides which counts.
            if out[i].replace(value).is_some() {
                return None;
            }
        }
        s = after;
    }
}
