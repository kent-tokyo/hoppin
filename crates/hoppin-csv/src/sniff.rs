//! Delimiter and header detection from a decoded sample.

use crate::CsvOptions;
use crate::infer::{ColumnType, classify};

const CANDIDATES: &[u8] = b",\t;|";

/// Parses up to `max_rows` records of `text`.
pub fn parse(text: &str, delimiter: u8, quote: u8, max_rows: usize) -> Vec<Vec<String>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .quote(quote)
        .quoting(quote != 0)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    reader
        .records()
        .take(max_rows)
        .filter_map(Result::ok)
        .map(|r| r.iter().map(str::to_string).collect())
        .collect()
}

/// Picks the delimiter that splits the sample into the most rows with the
/// same, largest number of fields. Defaults to `,`.
pub fn delimiter(text: &str, quote: u8) -> u8 {
    delimiter_after(text, quote, 0)
}

pub(crate) fn delimiter_after(text: &str, quote: u8, skip_leading: usize) -> u8 {
    let mut best = (b',', 0usize);
    for &d in CANDIDATES {
        let rows = parse(text, d, quote, 100usize.saturating_add(skip_leading));
        let rows = rows.get(skip_leading..).unwrap_or_default();
        if rows.is_empty() {
            continue;
        }
        let width = rows[0].len();
        if width < 2 {
            continue;
        }
        let consistent = rows.iter().filter(|r| r.len() == width).count();
        // Rows that agree with the first row, weighted by the field count.
        let score = consistent * 1000 / rows.len() * width;
        if score > best.1 {
            best = (d, score);
        }
    }
    best.0
}

/// The first row is a header unless one of its values is a number, date,
/// timestamp or boolean (column names are text). A file with only text
/// columns is assumed to have a header.
pub fn has_header(rows: &[Vec<String>], options: &CsvOptions) -> bool {
    rows.first().is_none_or(|first| {
        first
            .iter()
            .all(|v| options.is_null(v) || classify(v.trim()) == ColumnType::String)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimiters() {
        assert_eq!(delimiter("a,b,c\n1,2,3\n", b'"'), b',');
        assert_eq!(delimiter("a\tb\tc\n1\t2,5\t3\n", b'"'), b'\t');
        assert_eq!(delimiter("a;b;c\n1,5;2;3\n", b'"'), b';');
        assert_eq!(delimiter("a|b\n1|2\n", b'"'), b'|');
        // Commas inside quotes do not count.
        assert_eq!(delimiter("\"x,y\"\t\"z\"\n\"1,2\"\t3\n", b'"'), b'\t');
        assert_eq!(delimiter("single column\nvalue\n", b'"'), b',');
    }

    #[test]
    fn disabled_quoting_applies_to_sample_detection() {
        assert_eq!(
            parse("\"a,b\",c\n", b',', 0, 10),
            vec![vec!["\"a", "b\"", "c"]]
        );
        assert_eq!(parse("'a,b',c\n", b',', b'\'', 10), vec![vec!["a,b", "c"]]);
    }

    #[test]
    fn header_detection() {
        let o = CsvOptions::default();
        let rows = |t: &str| parse(t, b',', b'"', 10);
        assert!(has_header(&rows("日付,金額\n2026-11-01,100\n"), &o));
        assert!(!has_header(&rows("2026-11-01,100\n2026-11-02,200\n"), &o));
        assert!(!has_header(&rows("東京,100\n大阪,200\n"), &o));
        assert!(has_header(&rows("店舗,地域\n東京,関東\n"), &o));
    }
}
