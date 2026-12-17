//! Cell ranges in A1 notation (`B3:F200`), to read only part of a sheet.

use std::fmt;
use std::str::FromStr;

/// A rectangle of cells to read. Rows are 1-based, columns 0-based
/// (`A` = 0). An open end (`B3:F`, `B3:200`, `B3:`) reaches the end of the
/// sheet in that direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    pub first_row: u32,
    pub last_row: Option<u32>,
    pub first_col: u32,
    pub last_col: Option<u32>,
}

impl CellRange {
    /// Whether the 1-based row lies in the range.
    pub fn has_row(&self, row: u32) -> bool {
        row >= self.first_row && self.last_row.is_none_or(|l| row <= l)
    }

    /// Whether the range ends above this 1-based row.
    pub fn ends_before(&self, row: u32) -> bool {
        self.last_row.is_some_and(|l| row > l)
    }
}

/// Column letters for a 0-based column (`0` → `A`, `27` → `AB`).
pub fn column_name(mut col: u32) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// Parses one end: optional letters, then optional digits.
fn parse_cell(s: &str, what: &str) -> Result<(Option<u32>, Option<u32>), String> {
    let letters = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (l, d) = s.split_at(letters);
    if !d.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "{what} `{s}` is not a cell such as B3 (column letters, then a row number)"
        ));
    }
    let col = if l.is_empty() {
        None
    } else {
        if l.len() > 3 {
            return Err(format!("{what} `{s}`: column {l} is past XFD"));
        }
        let n = l.bytes().fold(0u32, |n, b| {
            n * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1)
        });
        if n > 16_384 {
            return Err(format!("{what} `{s}`: column {l} is past XFD"));
        }
        Some(n - 1)
    };
    let row = if d.is_empty() {
        None
    } else {
        match d.parse::<u32>() {
            Ok(0) | Err(_) => return Err(format!("{what} `{s}`: rows start at 1")),
            Ok(n) => Some(n),
        }
    };
    Ok((col, row))
}

impl FromStr for CellRange {
    type Err = String;

    /// `B3:F200`, `B3:F` (to the last row), `B3:` (to the end of the
    /// sheet), `A:F` (whole columns), `3:200` (whole rows) or one start
    /// cell `B3`. `$` signs are ignored.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t: String = s
            .chars()
            .filter(|c| *c != '$' && !c.is_whitespace())
            .collect();
        if t.is_empty() {
            return Err("empty cell range; write it like B3:F200".into());
        }
        let (a, b) = t.split_once(':').unwrap_or((&t, ""));
        let (c0, r0) = parse_cell(a, "range start")?;
        let (c1, r1) = parse_cell(b, "range end")?;
        let r = CellRange {
            first_row: r0.unwrap_or(1),
            last_row: r1,
            first_col: c0.unwrap_or(0),
            last_col: c1,
        };
        if r.last_row.is_some_and(|l| l < r.first_row)
            || r.last_col.is_some_and(|l| l < r.first_col)
        {
            return Err(format!(
                "range `{s}` ends before it starts; write the top-left cell first (B3:F200)"
            ));
        }
        Ok(r)
    }
}

impl fmt::Display for CellRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}:", column_name(self.first_col), self.first_row)?;
        if let Some(c) = self.last_col {
            f.write_str(&column_name(c))?;
        }
        if let Some(r) = self.last_row {
            write!(f, "{r}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> CellRange {
        s.parse().unwrap()
    }

    #[test]
    fn parses_a1_ranges() {
        assert_eq!(
            r("B3:F200"),
            CellRange {
                first_row: 3,
                last_row: Some(200),
                first_col: 1,
                last_col: Some(5)
            }
        );
        assert_eq!(r("$b$3:$f$200"), r("B3:F200"));
        assert_eq!(r("B3:F").last_row, None);
        assert_eq!(r("B3:").last_col, None);
        assert_eq!(r("B3"), r("B3:"));
        let cols = r("A:F");
        assert_eq!(
            (cols.first_row, cols.last_row, cols.last_col),
            (1, None, Some(5))
        );
        let rows = r("3:200");
        assert_eq!(
            (rows.first_col, rows.last_col, rows.last_row),
            (0, None, Some(200))
        );
        assert_eq!(r("AA1:XFD9").first_col, 26);
        assert_eq!(r("AA1:XFD9").last_col, Some(16_383));
    }

    #[test]
    fn rejects_bad_ranges() {
        for bad in ["", "F3:B9", "B9:F3", "B0:F3", "B3:XFE9", "B3-F9", "3B:F9"] {
            assert!(bad.parse::<CellRange>().is_err(), "{bad}");
        }
        let e = "F3:B9".parse::<CellRange>().unwrap_err();
        assert!(e.contains("top-left"), "{e}");
    }

    /// `replace` keeps the options' `Debug` text in its load fingerprint;
    /// files read without a range must keep the text they had before.
    #[test]
    fn options_debug_without_range_is_unchanged() {
        let d = format!("{:?}", crate::ExcelOptions::default());
        assert!(!d.contains("range"), "{d}");
        assert!(
            d.starts_with("ExcelOptions { sheet: None, header: Auto,"),
            "{d}"
        );
        assert!(d.ends_with("max_memory: None }"), "{d}");
        let with = crate::ExcelOptions {
            range: Some("B3:F9".parse().unwrap()),
            ..Default::default()
        };
        assert!(format!("{with:?}").contains("range"));
    }

    #[test]
    fn column_names_round_trip() {
        for (n, s) in [
            (0, "A"),
            (25, "Z"),
            (26, "AA"),
            (51, "AZ"),
            (52, "BA"),
            (701, "ZZ"),
            (702, "AAA"),
            (16_383, "XFD"),
        ] {
            assert_eq!(column_name(n), s);
        }
        for s in ["B3:F200", "B3:F", "B3:", "A1:200"] {
            assert_eq!(r(&r(s).to_string()), r(s), "{s}");
        }
    }
}
