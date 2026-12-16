//! Tables in HTML files saved as `.xls` (a common "Excel export" of web and
//! business systems). Excel opens them with a warning; POI and Calamine
//! refuse them.

use hoppin_encoding::{LangHint, TextEncoding, detect};

use crate::cell::Cell;

/// Decodes HTML bytes: `<meta charset>` / `content="...; charset=..."` when
/// present and known, otherwise detection (CJK legacy encodings included).
pub fn decode_html(bytes: &[u8], lang: Option<LangHint>) -> (String, TextEncoding) {
    let enc = declared_charset(bytes)
        .unwrap_or_else(|| detect(&bytes[..bytes.len().min(1 << 20)], true, lang).encoding);
    let (text, _, _) = enc.codec().decode(bytes);
    (text.into_owned(), enc)
}

fn declared_charset(bytes: &[u8]) -> Option<TextEncoding> {
    let head: String = bytes[..bytes.len().min(4096)]
        .iter()
        .map(|&c| {
            if c.is_ascii() {
                c.to_ascii_lowercase() as char
            } else {
                ' '
            }
        })
        .collect();
    let i = head.find("charset=")? + "charset=".len();
    let rest = head[i..].trim_start_matches(['"', '\'', ' ']);
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    name.parse().ok()
}

/// Rows of the table with the most rows. Cells are text; `colspan` cells are
/// followed by empty cells so columns stay aligned. Each row is
/// `(0-based row index, cells)`.
pub fn parse_tables(html: &str) -> Vec<Vec<Vec<Cell>>> {
    let mut tables: Vec<Vec<Vec<Cell>>> = Vec::new();
    let mut depth = 0usize;
    let mut row: Option<Vec<Cell>> = None;
    let mut cell: Option<(String, usize)> = None;
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // Text before the tag.
        if let Some((buf, _)) = cell.as_mut() {
            buf.push_str(&html[text_start..i]);
        }
        // Comments.
        if html[i..].starts_with("<!--") {
            let end = html[i..].find("-->").map_or(bytes.len(), |e| i + e + 3);
            i = end;
            text_start = i;
            continue;
        }
        let end = match html[i..].find('>') {
            Some(e) => i + e,
            None => break,
        };
        let tag = &html[i + 1..end];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        // Skip script / style content.
        if !closing && (name == "script" || name == "style") {
            let close = format!("</{name}");
            let lower = html[end..].to_ascii_lowercase();
            i = lower.find(&close).map_or(bytes.len(), |e| end + e);
            text_start = i;
            continue;
        }
        let finish_cell = |row: &mut Option<Vec<Cell>>, cell: &mut Option<(String, usize)>| {
            if let Some((buf, span)) = cell.take() {
                let r = row.get_or_insert_with(Vec::new);
                let v = clean_text(&buf);
                r.push(if v.is_empty() {
                    Cell::Null
                } else {
                    Cell::Text(v)
                });
                for _ in 1..span {
                    r.push(Cell::Null);
                }
            }
        };
        match (name.as_str(), closing) {
            ("table", false) => {
                depth += 1;
                if depth == 1 {
                    tables.push(Vec::new());
                }
            }
            ("table", true) => {
                finish_cell(&mut row, &mut cell);
                if let (Some(r), Some(t)) = (row.take(), tables.last_mut()) {
                    t.push(r);
                }
                depth = depth.saturating_sub(1);
            }
            ("tr", false) if depth == 1 => {
                finish_cell(&mut row, &mut cell);
                if let (Some(r), Some(t)) = (row.take(), tables.last_mut()) {
                    t.push(r);
                }
                row = Some(Vec::new());
            }
            ("tr", true) if depth == 1 => {
                finish_cell(&mut row, &mut cell);
                if let (Some(r), Some(t)) = (row.take(), tables.last_mut()) {
                    t.push(r);
                }
            }
            ("td" | "th", false) if depth == 1 => {
                finish_cell(&mut row, &mut cell);
                cell = Some((String::new(), colspan(tag)));
            }
            ("td" | "th", true) if depth == 1 => finish_cell(&mut row, &mut cell),
            ("br", _) | ("p", true) | ("div", true) => {
                if let Some((buf, _)) = cell.as_mut() {
                    buf.push(LINE_BREAK);
                }
            }
            _ => {}
        }
        i = end + 1;
        text_start = i;
    }
    if let Some((buf, _)) = cell.as_mut() {
        buf.push_str(&html[text_start.min(html.len())..]);
    }
    if let Some((buf, _)) = cell.take() {
        row.get_or_insert_with(Vec::new)
            .push(Cell::Text(clean_text(&buf)));
    }
    if let (Some(r), Some(t)) = (row, tables.last_mut()) {
        t.push(r);
    }
    tables
}

/// The table with the most rows (the data table, not a layout table).
pub fn main_table(html: &str) -> Vec<Vec<Cell>> {
    parse_tables(html)
        .into_iter()
        .max_by_key(Vec::len)
        .unwrap_or_default()
}

fn colspan(tag: &str) -> usize {
    let lower = tag.to_ascii_lowercase();
    let Some(i) = lower.find("colspan") else {
        return 1;
    };
    let digits: String = lower[i + 7..]
        .trim_start_matches([' ', '=', '"', '\''])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or(1).clamp(1, 1000)
}

/// Marks a `<br>` inside a cell (source line breaks are just spaces).
const LINE_BREAK: char = '\u{2028}';

/// Decodes entities, collapses runs of whitespace (keeping line breaks from
/// `<br>`), trims.
fn clean_text(s: &str) -> String {
    let decoded = decode_entities(s);
    let mut out = String::with_capacity(decoded.len());
    let mut space = false;
    for c in decoded.chars() {
        if c == LINE_BREAK {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            space = false;
        } else if c.is_whitespace() && c != '\u{3000}' {
            space = true;
        } else {
            if space && !out.is_empty() && !out.ends_with('\n') {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out.trim_matches(|c: char| c.is_whitespace() && c != '\u{3000}')
        .to_string()
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.replace(['\r', '\n'], " ");
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i].replace(['\r', '\n'], " "));
        rest = &rest[i..];
        let end = rest[1..].find(';').map(|e| e + 1).filter(|&e| e <= 10);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "yen" => Some('¥'),
            "copy" => Some('©'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(&rest.replace(['\r', '\n'], " "));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(rows: &[Vec<Cell>]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| r.iter().map(Cell::to_text).collect())
            .collect()
    }

    #[test]
    fn table() {
        let html = "<html><head><style>td{}</style></head><body>\
            <table><tr><td>layout</td></tr></table>\
            <table border=1>\
            <tr><th>日付</th><th colspan=\"2\">金額&amp;税</th></tr>\
            <tr><td>2026/11/01</td><td> 1,000 </td><td>&#26481;&#x4EAC;<br>本社</td></tr>\
            <tr><td>2026/11/02<td>&nbsp;<td>大阪\
            </table></body></html>";
        let t = main_table(html);
        assert_eq!(
            texts(&t),
            vec![
                vec!["日付", "金額&税", ""],
                vec!["2026/11/01", "1,000", "東京\n本社"],
                vec!["2026/11/02", "", "大阪"],
            ]
        );
    }

    #[test]
    fn charset() {
        let sjis = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=Shift_JIS\"></head><body><table><tr><td>\x93\xfa\x95t</td></tr></table></body></html>";
        let (text, enc) = decode_html(sjis, None);
        assert_eq!(enc, TextEncoding::ShiftJis);
        assert_eq!(texts(&main_table(&text)), vec![vec!["日付"]]);
    }
}
