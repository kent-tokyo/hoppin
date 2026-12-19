//! Compares two outputs row by row (`hoppin hop compare`: what Apache Hop
//! wrote against what Hoppin writes for the same pipeline).
//!
//! Values are compared as text; two values that are both numbers are equal
//! when they are the same number (`12000`, `12,000`, `12000.00`), because
//! Hop formats numbers with the field's format mask.

use std::fmt;

use hoppin_core::data::{DataError, Item, RecordSource};
use hoppin_core::number::parse_number;
use hoppin_core::sql::canonical;

/// How to compare.
#[derive(Debug, Clone, Copy)]
pub struct CompareOptions {
    /// Sort both sides first (Hop may change the row order when a
    /// transform runs in several copies).
    pub ignore_order: bool,
    /// Most differences kept for the report.
    pub keep: usize,
}

impl Default for CompareOptions {
    fn default() -> Self {
        CompareOptions {
            ignore_order: false,
            keep: 20,
        }
    }
}

/// One difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    /// The same row (1-based, after sorting with `ignore_order`) differs in
    /// a column.
    Value {
        row: u64,
        column: String,
        left: String,
        right: String,
    },
    /// A row only one side has.
    Missing {
        row: u64,
        side: Side,
        values: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The result of a comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub left_rows: u64,
    pub right_rows: u64,
    /// Column problems (names or order differ); rows are then compared by
    /// the columns both sides have.
    pub column_notes: Vec<String>,
    /// Rows that differ (values or only on one side).
    pub different_rows: u64,
    /// The first differences (at most [`CompareOptions::keep`]).
    pub differences: Vec<Difference>,
}

impl Comparison {
    pub fn is_same(&self) -> bool {
        self.different_rows == 0 && self.column_notes.is_empty()
    }
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Difference::Value {
                row,
                column,
                left,
                right,
            } => write!(f, "row {row}, column `{column}`: {left:?} vs {right:?}"),
            Difference::Missing { row, side, values } => write!(
                f,
                "row {row}: only in the {} output: {values}",
                match side {
                    Side::Left => "first",
                    Side::Right => "second",
                }
            ),
        }
    }
}

/// Equal as text, or the same number.
pub fn same_value(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (parse_number(a.trim()), parse_number(b.trim())) {
        (Some(x), Some(y)) => canonical(&x) == canonical(&y),
        _ => false,
    }
}

fn rows(source: &mut dyn RecordSource) -> Result<Vec<Vec<String>>, DataError> {
    let mut out = Vec::new();
    while let Some(item) = source.next_item()? {
        match item {
            Item::Row(r) => out.push(
                r.values
                    .iter()
                    .map(|v| {
                        if v.is_null() {
                            String::new()
                        } else {
                            v.to_string()
                        }
                    })
                    .collect(),
            ),
            Item::Rejected(r) => out.push(r.raw),
        }
    }
    Ok(out)
}

/// Compares `left` with `right`.
pub fn compare(
    left: &mut dyn RecordSource,
    right: &mut dyn RecordSource,
    options: CompareOptions,
) -> Result<Comparison, DataError> {
    let lnames: Vec<String> = left
        .schema()
        .fields
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let rnames: Vec<String> = right
        .schema()
        .fields
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let mut column_notes = Vec::new();
    for n in &lnames {
        if !rnames.contains(n) {
            column_notes.push(format!("column `{n}` is only in the first output"));
        }
    }
    for n in &rnames {
        if !lnames.contains(n) {
            column_notes.push(format!("column `{n}` is only in the second output"));
        }
    }
    // Columns both have, by name.
    let shared: Vec<(usize, usize, String)> = lnames
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            rnames
                .iter()
                .position(|m| m == n)
                .map(|j| (i, j, n.clone()))
        })
        .collect();
    let in_order: Vec<usize> = shared.iter().map(|(_, j, _)| *j).collect();
    if column_notes.is_empty() && in_order.windows(2).any(|w| w[0] > w[1]) {
        column_notes.push(format!(
            "the columns are in another order: {} vs {}",
            lnames.join(", "),
            rnames.join(", ")
        ));
    }
    let pick = |row: &[String], left: bool| -> Vec<String> {
        shared
            .iter()
            .map(|(i, j, _)| {
                row.get(if left { *i } else { *j })
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    };
    let mut l: Vec<Vec<String>> = rows(left)?.iter().map(|r| pick(r, true)).collect();
    let mut r: Vec<Vec<String>> = rows(right)?.iter().map(|r| pick(r, false)).collect();
    if options.ignore_order {
        // Numbers sort by their value so that `1,000` and `1000` meet.
        let key = |row: &Vec<String>| -> Vec<String> {
            row.iter()
                .map(|v| parse_number(v.trim()).map_or_else(|| v.clone(), |n| canonical(&n)))
                .collect()
        };
        l.sort_by_cached_key(key);
        r.sort_by_cached_key(key);
    }
    let mut c = Comparison {
        left_rows: l.len() as u64,
        right_rows: r.len() as u64,
        column_notes,
        different_rows: 0,
        differences: Vec::new(),
    };
    let join = |row: &[String]| {
        shared
            .iter()
            .zip(row)
            .map(|((_, _, n), v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for i in 0..l.len().max(r.len()) {
        let n = i as u64 + 1;
        let mut found = Vec::new();
        match (l.get(i), r.get(i)) {
            (Some(a), Some(b)) => {
                for (k, (_, _, name)) in shared.iter().enumerate() {
                    if !same_value(&a[k], &b[k]) {
                        found.push(Difference::Value {
                            row: n,
                            column: name.clone(),
                            left: a[k].clone(),
                            right: b[k].clone(),
                        });
                    }
                }
            }
            (Some(a), None) => found.push(Difference::Missing {
                row: n,
                side: Side::Left,
                values: join(a),
            }),
            (None, Some(b)) => found.push(Difference::Missing {
                row: n,
                side: Side::Right,
                values: join(b),
            }),
            (None, None) => unreachable!(),
        }
        if !found.is_empty() {
            c.different_rows += 1;
            for d in found {
                if c.differences.len() < options.keep {
                    c.differences.push(d);
                }
            }
        }
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};

    struct Rows(Schema, std::vec::IntoIter<Vec<&'static str>>, u64);

    impl Rows {
        fn new(cols: &[&str], rows: Vec<Vec<&'static str>>) -> Rows {
            Rows(
                Schema::new(
                    cols.iter()
                        .map(|c| Field::new(*c, DataType::String))
                        .collect(),
                ),
                rows.into_iter(),
                0,
            )
        }
    }

    impl RecordSource for Rows {
        fn schema(&self) -> &Schema {
            &self.0
        }
        fn next_item(&mut self) -> Result<Option<Item>, DataError> {
            Ok(self.1.next().map(|r| {
                self.2 += 1;
                Item::Row(Row {
                    row: self.2,
                    values: r.into_iter().map(|v| Value::Text(v.into())).collect(),
                })
            }))
        }
        fn name(&self) -> String {
            "test".into()
        }
    }

    #[test]
    fn numbers_match_across_formats() {
        assert!(same_value("12,000", "12000.00"));
        assert!(same_value("▲300", "-300"));
        assert!(!same_value("007", "7"));
        assert!(!same_value("A", "a"));
    }

    #[test]
    fn finds_differences() {
        let mut a = Rows::new(
            &["no", "amt"],
            vec![vec!["1", "12,000"], vec!["2", "5"], vec!["3", "1"]],
        );
        let mut b = Rows::new(&["no", "amt"], vec![vec!["1", "12000"], vec!["2", "6"]]);
        let c = compare(&mut a, &mut b, CompareOptions::default()).unwrap();
        assert_eq!(c.different_rows, 2);
        assert_eq!(
            c.differences[0].to_string(),
            r#"row 2, column `amt`: "5" vs "6""#
        );
        assert_eq!(
            c.differences[1].to_string(),
            "row 3: only in the first output: no=3, amt=1"
        );

        let mut a = Rows::new(&["no", "amt"], vec![vec!["2", "5"], vec!["1", "1,000"]]);
        let mut b = Rows::new(&["amt", "no"], vec![vec!["1000", "1"], vec!["5", "2"]]);
        let c = compare(
            &mut a,
            &mut b,
            CompareOptions {
                ignore_order: true,
                ..CompareOptions::default()
            },
        )
        .unwrap();
        assert_eq!(c.different_rows, 0);
        assert!(
            c.column_notes[0].contains("another order"),
            "{:?}",
            c.column_notes
        );
    }
}
