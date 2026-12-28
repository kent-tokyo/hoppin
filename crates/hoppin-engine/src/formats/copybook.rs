//! A record layout from a COBOL copybook.
//!
//! Read: levels, `PIC`, `USAGE` (display, `COMP` / `BINARY`, `COMP-3`),
//! `SIGN`, `OCCURS n`, `REDEFINES` (the first definition is used) and
//! `FILLER`. Anything whose size depends on the data or the compiler
//! (`OCCURS DEPENDING ON`, `SYNC`, floating point, native binary) is
//! refused rather than guessed.

use super::ebcdic;
use super::fixed::{Align, FixedField, Kind};

/// Copybooks are small text files; this stops a data file given by mistake.
const MAX_BYTES: u64 = 4 << 20;
const MAX_FIELDS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Usage {
    Display,
    Binary,
    Packed,
}

#[derive(Debug, Clone, Copy, Default)]
struct Sign {
    leading: bool,
    separate: bool,
}

#[derive(Debug, Default)]
struct Item {
    level: u8,
    /// `None`: FILLER.
    name: Option<String>,
    pic: Option<String>,
    usage: Option<Usage>,
    sign: Option<Sign>,
    occurs: Option<usize>,
    redefines: bool,
    line: usize,
    children: Vec<Item>,
}

/// Reads the copybook at `path` (UTF-8, or else Shift_JIS).
pub(crate) fn load(
    path: &str,
    record: Option<&str>,
    encoding: Option<&str>,
) -> Result<Vec<FixedField>, String> {
    let fail = |e: String| format!("copybook {path}: {e}");
    let size = std::fs::metadata(path)
        .map_err(|e| fail(e.to_string()))?
        .len();
    if size > MAX_BYTES {
        return Err(fail("larger than 4 MB; is this a copybook?".into()));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => {
            let sjis: hoppin_encoding::TextEncoding =
                "shift_jis".parse().map_err(|e| fail(format!("{e}")))?;
            hoppin_encoding::decode_strict(e.as_bytes(), sjis)
                .map_err(|_| fail("is neither UTF-8 nor Shift_JIS text".into()))?
        }
    };
    layout(&text, record, encoding).map_err(fail)
}

/// Whether the file uses the card layout: numbers or blanks in columns 1-6,
/// an indicator in column 7 and nothing after column 72.
fn is_card_layout(text: &str) -> bool {
    text.lines().filter(|l| !l.trim().is_empty()).all(|l| {
        let head: Vec<char> = l.chars().take(7).collect();
        head.iter().take(6).all(|c| c.is_ascii_digit() || *c == ' ')
            && head
                .get(6)
                .is_none_or(|c| matches!(c, ' ' | '*' | '/' | '-' | 'D' | 'd'))
    })
}

/// The entries, each the words up to a period, with its first line.
fn sentences(text: &str) -> Result<Vec<(usize, Vec<String>)>, String> {
    let cards = is_card_layout(text);
    let mut out = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut start = 0;
    for (n, line) in text.lines().enumerate() {
        let line = line.replace('\t', "        ");
        let code: String = if cards {
            match line.chars().nth(6) {
                Some('*' | '/' | 'D' | 'd') => continue,
                Some('-') => {
                    return Err(format!("line {}: continued lines are not supported", n + 1));
                }
                _ => line.chars().skip(7).take(65).collect(),
            }
        } else {
            line
        };
        let code = code.split("*>").next().unwrap_or_default();
        if code.trim_start().starts_with('*') {
            continue;
        }
        let mut word = String::new();
        let mut quote = None;
        let mut chars = code.chars().peekable();
        while let Some(c) = chars.next() {
            if words.is_empty() && word.is_empty() {
                start = n + 1;
            }
            match quote {
                Some(q) => {
                    word.push(c);
                    if c == q {
                        quote = None;
                    }
                }
                None if c == '\'' || c == '"' => {
                    quote = Some(c);
                    word.push(c);
                }
                // A period ends the entry only before a blank: it is also
                // part of pictures such as ZZ9.99.
                None if c == '.' && chars.peek().is_none_or(|n| n.is_whitespace()) => {
                    if !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                    if !words.is_empty() {
                        out.push((start, std::mem::take(&mut words)));
                    }
                }
                None if c.is_whitespace() || c == '\u{3000}' || c == ',' && word.is_empty() => {
                    if !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                }
                None => word.push(c),
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
    }
    if !words.is_empty() {
        return Err(format!(
            "line {start}: the entry does not end with a period"
        ));
    }
    Ok(out)
}

fn entry(line: usize, words: &[String]) -> Result<Option<Item>, String> {
    let at = |m: String| format!("line {line}: {m}");
    let up: Vec<String> = words.iter().map(|w| w.to_ascii_uppercase()).collect();
    if matches!(up[0].as_str(), "COPY" | "REPLACE") {
        return Err(at(format!(
            "{} is not supported; give the expanded copybook",
            up[0]
        )));
    }
    // Compiler listing controls.
    if matches!(up[0].as_str(), "EJECT" | "SKIP1" | "SKIP2" | "SKIP3") {
        return Ok(None);
    }
    let level: u8 = up[0]
        .parse()
        .ok()
        .filter(|l| (1..=49).contains(l) || matches!(l, 66 | 77 | 88))
        .ok_or_else(|| at(format!("`{}` is not a level number", words[0])))?;
    // Condition names and renames add no bytes.
    if matches!(level, 66 | 88) {
        return Ok(None);
    }
    let mut item = Item {
        level,
        line,
        ..Item::default()
    };
    let mut i = 1;
    const CLAUSES: &[&str] = &[
        "PIC",
        "PICTURE",
        "USAGE",
        "REDEFINES",
        "OCCURS",
        "SIGN",
        "LEADING",
        "TRAILING",
        "VALUE",
        "VALUES",
    ];
    if let Some(w) = up.get(1)
        && !CLAUSES.contains(&w.as_str())
        && matches!(usage(w), Ok(None))
    {
        if w != "FILLER" {
            item.name = Some(words[1].clone());
        }
        i = 2;
    }
    let skip = |i: &mut usize, word: &str| {
        if up.get(*i).map(String::as_str) == Some(word) {
            *i += 1;
        }
    };
    while i < up.len() {
        let w = up[i].as_str();
        i += 1;
        match w {
            "PIC" | "PICTURE" => {
                skip(&mut i, "IS");
                item.pic = Some(
                    up.get(i)
                        .ok_or_else(|| at("PIC has no picture".into()))?
                        .clone(),
                );
                i += 1;
            }
            "USAGE" => skip(&mut i, "IS"),
            "REDEFINES" => {
                item.redefines = true;
                i += 1;
            }
            "OCCURS" => {
                let n = up
                    .get(i)
                    .and_then(|n| n.parse().ok())
                    .filter(|n| (1..=MAX_FIELDS).contains(n))
                    .ok_or_else(|| at(format!("OCCURS needs a count from 1 to {MAX_FIELDS}")))?;
                item.occurs = Some(n);
                i += 1;
                skip(&mut i, "TIMES");
                while let Some(w) = up.get(i).map(String::as_str) {
                    match w {
                        "TO" | "DEPENDING" => {
                            return Err(at("OCCURS DEPENDING ON is not supported: the record \
                                 length would change from row to row"
                                .into()));
                        }
                        "ASCENDING" | "DESCENDING" | "INDEXED" => {
                            i += 1;
                            skip(&mut i, "KEY");
                            skip(&mut i, "BY");
                            skip(&mut i, "IS");
                            i += 1;
                        }
                        _ => break,
                    }
                }
            }
            "SIGN" | "LEADING" | "TRAILING" => {
                if w == "SIGN" {
                    skip(&mut i, "IS");
                }
                let position = if w == "SIGN" {
                    i += 1;
                    up.get(i - 1).map(String::as_str)
                } else {
                    Some(w)
                };
                let leading = match position {
                    Some("LEADING") => true,
                    Some("TRAILING") => false,
                    _ => return Err(at("SIGN is LEADING or TRAILING".into())),
                };
                let separate = up.get(i).map(String::as_str) == Some("SEPARATE");
                if separate {
                    i += 1;
                    skip(&mut i, "CHARACTER");
                }
                item.sign = Some(Sign { leading, separate });
            }
            // The initial value of a program variable, not of the data.
            "VALUE" | "VALUES" => break,
            "SYNC" | "SYNCHRONIZED" => {
                return Err(at(
                    "SYNC is not supported: its padding depends on the compiler".into(),
                ));
            }
            "JUSTIFIED" | "JUST" => skip(&mut i, "RIGHT"),
            "BLANK" => {
                skip(&mut i, "WHEN");
                i += 1;
            }
            "GLOBAL" | "EXTERNAL" | "IS" => {}
            other => match usage(other) {
                Ok(Some(u)) => item.usage = Some(u),
                Ok(None) => return Err(at(format!("`{}` is not understood", words[i - 1]))),
                Err(e) => return Err(at(e)),
            },
        }
    }
    Ok(Some(item))
}

/// `Ok(None)`: not a usage word.
fn usage(word: &str) -> Result<Option<Usage>, String> {
    Ok(Some(match word {
        "DISPLAY" | "DISPLAY-1" => Usage::Display,
        "COMP" | "COMPUTATIONAL" | "COMP-4" | "COMPUTATIONAL-4" | "BINARY" => Usage::Binary,
        "COMP-3" | "COMPUTATIONAL-3" | "PACKED-DECIMAL" => Usage::Packed,
        "COMP-1" | "COMPUTATIONAL-1" | "COMP-2" | "COMPUTATIONAL-2" => {
            return Err("floating-point fields are not supported".into());
        }
        "COMP-5" | "COMPUTATIONAL-5" | "NATIONAL" | "INDEX" | "POINTER" => {
            return Err(format!("USAGE {word} is not supported"));
        }
        _ => return Ok(None),
    }))
}

/// Puts the entries under their groups.
fn tree(entries: Vec<Item>) -> Vec<Item> {
    fn close(stack: &mut Vec<Item>, roots: &mut Vec<Item>, level: u8) {
        while stack.last().is_some_and(|top| top.level >= level) {
            let done = stack.pop().expect("checked");
            match stack.last_mut() {
                Some(parent) => parent.children.push(done),
                None => roots.push(done),
            }
        }
    }
    let mut roots = Vec::new();
    let mut stack = Vec::new();
    for mut item in entries {
        if item.level == 77 {
            item.level = 1;
        }
        close(&mut stack, &mut roots, item.level);
        stack.push(item);
    }
    close(&mut stack, &mut roots, 0);
    roots
}

/// The picture with `X(3)` written out as `XXX`.
fn expand(pic: &str) -> Result<Vec<char>, String> {
    let bad = || format!("`{pic}` is not a picture");
    let mut out = Vec::new();
    let mut chars = pic.chars();
    while let Some(c) = chars.next() {
        if c == '(' {
            let digits: String = chars.by_ref().take_while(|c| *c != ')').collect();
            let n: usize = digits
                .parse()
                .ok()
                .filter(|n| (1..=1_000_000).contains(n))
                .ok_or_else(bad)?;
            let last = *out.last().ok_or_else(bad)?;
            out.extend(std::iter::repeat_n(last, n - 1));
        } else {
            out.push(c);
        }
        if out.len() > 1_000_000 {
            return Err(bad());
        }
    }
    Ok(out)
}

struct Field {
    width: usize,
    kind: Kind,
    /// Edited numbers are padded on the left.
    align: Align,
}

fn field(
    pic: Option<&str>,
    usage: Usage,
    sign: Sign,
    encoding: Option<&str>,
) -> Result<Field, String> {
    let Some(pic) = pic else {
        return Err("has no PIC".into());
    };
    let symbols = expand(pic)?;
    let text = |width| Field {
        width,
        kind: Kind::Text,
        align: Align::Left,
    };
    if symbols.iter().all(|c| matches!(c, 'N' | 'G')) {
        let width = symbols.len() * 2;
        return Ok(match encoding.and_then(ebcdic::page) {
            Some(p) if !p.is_japanese() => {
                return Err("double-byte fields need `encoding = \"ibm930\"` or \"ibm939\"".into());
            }
            Some(_) => Field {
                kind: Kind::Dbcs,
                ..text(width)
            },
            None => text(width),
        });
    }
    let numeric = symbols.iter().all(|c| matches!(c, 'S' | '9' | 'V'));
    if !numeric {
        if symbols.contains(&'P') {
            return Err("scaling positions (P) are not supported".into());
        }
        if usage != Usage::Display {
            return Err("only numbers can be COMP or COMP-3".into());
        }
        let is_alphanumeric = symbols.iter().any(|c| matches!(c, 'X' | 'A'));
        let width = symbols.iter().filter(|c| **c != 'V').count();
        return Ok(Field {
            align: if is_alphanumeric {
                Align::Left
            } else {
                Align::Right
            },
            ..text(width)
        });
    }
    let signed = symbols.first() == Some(&'S');
    let digits = symbols.iter().filter(|c| **c == '9').count();
    let scale = symbols
        .iter()
        .position(|c| *c == 'V')
        .map_or(0, |v| symbols[v..].iter().filter(|c| **c == '9').count());
    if digits == 0 || digits > 38 {
        return Err("a number has 1 to 38 digits".into());
    }
    let number = |width, kind| Field {
        width,
        kind,
        align: Align::Left,
    };
    Ok(match usage {
        Usage::Packed => number(digits / 2 + 1, Kind::Packed { scale }),
        Usage::Binary => {
            let width = match digits {
                1..=4 => 2,
                5..=9 => 4,
                10..=18 => 8,
                _ => return Err("a binary number has at most 18 digits".into()),
            };
            number(width, Kind::Binary { scale, signed })
        }
        Usage::Display if sign.separate => number(
            digits + 1,
            Kind::Separate {
                scale,
                leading: sign.leading,
            },
        ),
        Usage::Display if signed && sign.leading => {
            return Err("SIGN LEADING is supported only with SEPARATE".into());
        }
        Usage::Display if signed || scale > 0 => number(digits, Kind::Zoned { scale }),
        // Codes and dates: leading zeros are kept.
        Usage::Display => text(digits),
    })
}

struct Walk<'a> {
    encoding: Option<&'a str>,
    fields: Vec<FixedField>,
    /// The groups around each field, for names that repeat.
    groups: Vec<Vec<String>>,
}

impl Walk<'_> {
    fn item(
        &mut self,
        item: &Item,
        usage: Usage,
        sign: Sign,
        suffix: &str,
        path: &[String],
    ) -> Result<(), String> {
        if item.redefines {
            return Ok(());
        }
        let usage = item.usage.unwrap_or(usage);
        let sign = item.sign.unwrap_or(sign);
        for n in 1..=item.occurs.unwrap_or(1) {
            let suffix = match item.occurs {
                Some(_) => format!("{suffix}_{n}"),
                None => suffix.to_string(),
            };
            if item.pic.is_none() && !item.children.is_empty() {
                let mut path = path.to_vec();
                path.extend(item.name.clone());
                for child in &item.children {
                    self.item(child, usage, sign, &suffix, &path)?;
                }
                continue;
            }
            if !item.children.is_empty() {
                return Err(format!(
                    "line {}: a field with a PIC cannot hold other fields",
                    item.line
                ));
            }
            let f = field(item.pic.as_deref(), usage, sign, self.encoding).map_err(|e| {
                let name = item.name.as_deref().unwrap_or("FILLER");
                format!("line {}: {name}: {e}", item.line)
            })?;
            if self.fields.len() >= MAX_FIELDS {
                return Err(format!("more than {MAX_FIELDS} fields"));
            }
            self.fields.push(FixedField {
                name: item.name.as_ref().map(|n| format!("{n}{suffix}")),
                width: f.width,
                align: f.align,
                pad: b' ',
                trim: true,
                kind: f.kind,
            });
            self.groups.push(path.to_vec());
        }
        Ok(())
    }
}

/// The fields of one record of a copybook.
pub(crate) fn layout(
    text: &str,
    record: Option<&str>,
    encoding: Option<&str>,
) -> Result<Vec<FixedField>, String> {
    let mut entries = Vec::new();
    for (line, words) in sentences(text)? {
        entries.extend(entry(line, &words)?);
    }
    let mut roots = tree(entries);
    if roots.is_empty() {
        return Err("no data items".into());
    }
    // A copybook may start below level 01: the whole file is one record.
    if roots.iter().any(|r| r.level != 1) {
        roots = vec![Item {
            level: 1,
            children: roots,
            ..Item::default()
        }];
    }
    let records: Vec<&Item> = roots.iter().filter(|r| !r.redefines).collect();
    let names = || {
        roots
            .iter()
            .filter_map(|r| r.name.as_deref())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let chosen = match record {
        Some(wanted) => roots
            .iter()
            .find(|r| {
                r.name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(wanted))
            })
            .ok_or_else(|| format!("no record `{wanted}`; it has: {}", names()))?,
        None if records.len() == 1 => records[0],
        None => {
            return Err(format!(
                "several records ({}); choose one with `record`",
                names()
            ));
        }
    };
    let mut walk = Walk {
        encoding,
        fields: Vec::new(),
        groups: Vec::new(),
    };
    // The chosen record may itself redefine another.
    let usage = chosen.usage.unwrap_or(Usage::Display);
    let sign = chosen.sign.unwrap_or_default();
    if chosen.children.is_empty() {
        let only = Item {
            name: chosen.name.clone(),
            pic: chosen.pic.clone(),
            occurs: chosen.occurs,
            line: chosen.line,
            ..Item::default()
        };
        walk.item(&only, usage, sign, "", &[])?;
    }
    for child in &chosen.children {
        walk.item(child, usage, sign, "", &[])?;
    }
    // Names used in several groups get the group in front.
    let Walk {
        mut fields, groups, ..
    } = walk;
    let mut seen = std::collections::HashMap::new();
    for f in &fields {
        if let Some(n) = &f.name {
            *seen.entry(n.to_ascii_uppercase()).or_insert(0) += 1;
        }
    }
    let mut taken = std::collections::HashSet::new();
    for (f, path) in fields.iter_mut().zip(&groups) {
        let Some(n) = &mut f.name else { continue };
        if seen[&n.to_ascii_uppercase()] > 1
            && let Some(group) = path.last()
        {
            *n = format!("{group}.{n}");
        }
        if !taken.insert(n.to_ascii_uppercase()) {
            return Err(format!("two fields are named `{n}`"));
        }
    }
    if fields.iter().all(|f| f.name.is_none()) {
        return Err("every field is FILLER".into());
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> Vec<(String, usize)> {
        layout(text, None, None)
            .unwrap()
            .into_iter()
            .map(|f| (f.name.unwrap_or_default(), f.width))
            .collect()
    }

    #[test]
    fn groups_occurs_redefines_and_sizes() {
        let got = summary(
            "000100 01  REC.                                                         IGNORED\n\
             000200*    a comment\n\
             000300     05  ID          PIC 9(4).\n\
             000400     05  NAME        PIC X(10) VALUE 'A. B'.\n\
             000500     05  RAW REDEFINES NAME PIC X(10).\n\
             000600     05  LINE OCCURS 2 TIMES.\n\
             000700         10  QTY     PIC S9(5) COMP-3.\n\
             000800         10  PRICE   PIC S9(7)V99 USAGE IS BINARY.\n\
             000900     05  FILLER      PIC XX.\n\
             001000     05  EDITED      PIC ZZ,ZZ9.99-.\n\
             001100         88  EMPTY-ONE  VALUE SPACES.\n",
        );
        let want = [
            ("ID", 4),
            ("NAME", 10),
            ("QTY_1", 3),
            ("PRICE_1", 4),
            ("QTY_2", 3),
            ("PRICE_2", 4),
            ("", 2),
            ("EDITED", 10),
        ];
        assert_eq!(got, want.map(|(n, w)| (n.to_string(), w)).to_vec());
    }

    #[test]
    fn free_layout_and_repeated_names() {
        let got = summary("05 A. 10 CODE PIC X. 05 B. 10 CODE PIC S9(3) SIGN LEADING SEPARATE.");
        assert_eq!(got, [("A.CODE".to_string(), 1), ("B.CODE".to_string(), 4)]);
    }

    #[test]
    fn refusals() {
        for (text, part) in [
            (
                "01 R. 05 A PIC X OCCURS 1 TO 9 DEPENDING ON N.",
                "DEPENDING",
            ),
            ("01 R. 05 A PIC S9(4) SYNC.", "SYNC"),
            ("01 R. 05 A COMP-1.", "floating"),
            ("01 A PIC X. 01 B PIC X.", "choose one"),
            ("01 R. 05 A PIC X", "period"),
        ] {
            let e = layout(text, None, None).unwrap_err();
            assert!(e.contains(part), "{text}: {e}");
        }
    }
}
