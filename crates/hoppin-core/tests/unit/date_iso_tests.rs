use super::*;

#[test]
fn iso_text_matches_padded_formatting() {
    for year in [0, 1, 999, 1900, 2026, 9999, 10000] {
        for (month, day) in [(1, 1), (9, 30), (12, 31)] {
            let d = Date { year, month, day };
            assert_eq!(d.to_string(), format!("{year:04}-{month:02}-{day:02}"));
        }
    }
}
