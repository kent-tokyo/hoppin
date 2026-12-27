//! SQL text that selects the months of a period replace.

use crate::period::MonthSet;

/// The months as shown to people and recorded in the load history.
pub fn months_label(m: &MonthSet) -> String {
    if m.is_empty() {
        "(none)".into()
    } else {
        m.label()
    }
}

/// `WHERE` predicate matching the selected months: `col` holds dates when
/// `dates` is true, and `YYYYMM` text otherwise. `quote` writes a string
/// literal for the database.
pub fn months_predicate(
    dates: bool,
    col: &str,
    months: &MonthSet,
    quote: impl Fn(&str) -> String,
) -> String {
    if !dates {
        let list: Vec<String> = months
            .months()
            .iter()
            .map(|m| quote(&m.to_string()))
            .collect();
        return if list.len() == 1 {
            format!("{col} = {}", list[0])
        } else {
            format!("{col} IN ({})", list.join(", "))
        };
    }
    // Half-open date ranges keep index use and partition pruning.
    let parts: Vec<String> = months
        .ranges()
        .iter()
        .map(|(first, last)| {
            let (y0, m0, d0) = first.start_date();
            let (y1, m1, d1) = last.end_exclusive_date();
            format!("({col} >= '{y0:04}-{m0:02}-{d0:02}' AND {col} < '{y1:04}-{m1:02}-{d1:02}')")
        })
        .collect();
    if parts.len() == 1 {
        parts[0][1..parts[0].len() - 1].to_string()
    } else {
        parts.join(" OR ")
    }
}
