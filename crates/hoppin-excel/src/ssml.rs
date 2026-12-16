//! SpreadsheetML 2003 ("XML Spreadsheet 2003"), often saved as `.xls` by
//! older systems. Apache POI and Calamine do not read it.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use hoppin_core::date::parse_timestamp;

use crate::cell::Cell;

/// One worksheet: its name and rows `(0-based row index, cells)`.
#[derive(Debug, Clone, PartialEq)]
pub struct SsmlSheet {
    pub name: String,
    pub rows: Vec<(u32, Vec<Cell>)>,
}

fn attr(e: &BytesStart<'_>, local: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == local)
        .and_then(|a| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

/// Parses every worksheet. `ss:Index` (1-based, for skipped rows and
/// cells) and `ss:MergeAcross` are honoured.
pub fn parse(xml: &str) -> Result<Vec<SsmlSheet>, String> {
    let mut reader = Reader::from_str(xml);
    let mut sheets: Vec<SsmlSheet> = Vec::new();
    let mut row_idx: u32 = 0;
    let mut row: Option<Vec<Cell>> = None;
    let mut col: usize = 0;
    let mut merge_across = 0usize;
    // Inside <Data>: (type, text)
    let mut data: Option<(String, String)> = None;
    let mut next_row: u32 = 0;
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| format!("XML error at byte {}: {e}", reader.buffer_position()))?;
        match ev {
            Event::Start(e) | Event::Empty(e) if matches!(e.local_name().as_ref(), "Worksheet") => {
                sheets.push(SsmlSheet {
                    name: attr(&e, "Name").unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1)),
                    rows: Vec::new(),
                });
                next_row = 0;
            }
            Event::Start(e) if e.local_name().as_ref() == "Row" => {
                row_idx = attr(&e, "Index")
                    .and_then(|v| v.parse::<u32>().ok())
                    .map_or(next_row, |i| i.saturating_sub(1));
                row = Some(Vec::new());
                col = 0;
            }
            Event::Empty(e) if e.local_name().as_ref() == "Row" => {
                row_idx = attr(&e, "Index")
                    .and_then(|v| v.parse::<u32>().ok())
                    .map_or(next_row, |i| i.saturating_sub(1));
                next_row = row_idx + 1;
            }
            Event::End(e) if e.local_name().as_ref() == "Row" => {
                if let (Some(r), Some(s)) = (row.take(), sheets.last_mut()) {
                    s.rows.push((row_idx, r));
                }
                next_row = row_idx + 1;
            }
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Cell" => {
                if let Some(i) = attr(&e, "Index").and_then(|v| v.parse::<usize>().ok()) {
                    col = i.saturating_sub(1);
                }
                merge_across = attr(&e, "MergeAcross")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                if let Some(r) = row.as_mut() {
                    while r.len() < col {
                        r.push(Cell::Null);
                    }
                    if r.len() == col {
                        r.push(Cell::Null);
                    }
                }
            }
            Event::End(e) if e.local_name().as_ref() == "Cell" => {
                if let Some(r) = row.as_mut() {
                    for _ in 0..merge_across {
                        r.push(Cell::Null);
                    }
                }
                col += 1 + merge_across;
                merge_across = 0;
            }
            Event::Start(e) if e.local_name().as_ref() == "Data" => {
                data = Some((attr(&e, "Type").unwrap_or_default(), String::new()));
            }
            Event::Text(t) => {
                if let Some((_, buf)) = data.as_mut() {
                    buf.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, buf)) = data.as_mut() {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        buf.push(c);
                    } else if let Some(c) = entity(&r.xml10_content()) {
                        buf.push(c);
                    }
                }
            }
            Event::CData(t) => {
                if let Some((_, buf)) = data.as_mut() {
                    buf.push_str(t.as_ref());
                }
            }
            Event::End(e) if e.local_name().as_ref() == "Data" => {
                if let (Some((ty, text)), Some(r)) = (data.take(), row.as_mut())
                    && let Some(slot) = r.get_mut(col)
                {
                    *slot = typed(&ty, text);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(sheets)
}

fn typed(ty: &str, text: String) -> Cell {
    match ty {
        "Number" => {
            let t = text.trim();
            if let Ok(i) = t.parse::<i64>() {
                Cell::Int(i)
            } else if let Ok(f) = t.parse::<f64>() {
                Cell::Float(f)
            } else {
                Cell::Text(text)
            }
        }
        "Boolean" => Cell::Bool(matches!(text.trim(), "1" | "true" | "TRUE")),
        "DateTime" => {
            // `2026-11-01T00:00:00.000`
            let t = text.trim().replace('T', " ");
            match parse_timestamp(&t) {
                Some(ts) if crate::cell::is_midnight(&ts) => Cell::Date(ts.date),
                Some(ts) => Cell::Timestamp(ts),
                None => Cell::Text(text),
            }
        }
        "Error" => Cell::Error(text),
        _ if text.is_empty() => Cell::Null,
        _ => Cell::Text(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbook() {
        let xml = r#"<?xml version="1.0"?>
<?mso-application progid="Excel.Sheet"?>
<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet">
 <Worksheet ss:Name="売上"><Table>
  <Row><Cell><Data ss:Type="String">日付</Data></Cell><Cell><Data ss:Type="String">金額 &amp; 税</Data></Cell></Row>
  <Row><Cell><Data ss:Type="DateTime">2026-11-01T00:00:00.000</Data></Cell><Cell><Data ss:Type="Number">1000.5</Data></Cell></Row>
  <Row ss:Index="5"><Cell ss:Index="2"><Data ss:Type="Number">7</Data></Cell></Row>
 </Table></Worksheet>
 <Worksheet ss:Name="空"/>
</Workbook>"#;
        let sheets = parse(xml).unwrap();
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name, "売上");
        let rows = &sheets[0].rows;
        assert_eq!(
            rows[0].1,
            vec![Cell::Text("日付".into()), Cell::Text("金額 & 税".into())]
        );
        assert_eq!(rows[1].1[0].to_text(), "2026-11-01");
        assert_eq!(rows[1].1[1], Cell::Float(1000.5));
        assert_eq!(rows[2].0, 4);
        assert_eq!(rows[2].1, vec![Cell::Null, Cell::Int(7)]);
    }
}
