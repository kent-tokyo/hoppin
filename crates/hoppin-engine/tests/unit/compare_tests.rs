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
