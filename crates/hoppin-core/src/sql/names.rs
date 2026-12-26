//! Check the columns a load writes against the target table's columns
//! before anything is loaded, with a hint when only the letter case differs.

/// Check that every column in `wanted` is one of the table's `actual`
/// columns. `case_sensitive`: quoted names in this database keep their case
/// (Snowflake, PostgreSQL), so `"sales_no"` is not `SALES_NO`.
///
/// A name that matches only when case is ignored is reported with the
/// table's spelling, e.g. a Snowflake table created without quotes, whose
/// columns are upper case.
pub fn check_columns(
    table: &str,
    wanted: &[String],
    actual: &[String],
    case_sensitive: bool,
) -> Result<(), String> {
    let mut problems = Vec::new();
    let mut hints = Vec::new();
    for w in wanted {
        let found = if case_sensitive {
            actual.iter().any(|a| a == w)
        } else {
            actual.iter().any(|a| a.eq_ignore_ascii_case(w))
        };
        if found {
            continue;
        }
        match actual.iter().find(|a| a.eq_ignore_ascii_case(w)) {
            Some(a) => {
                problems.push(format!("{w:?} (did you mean {a}?)"));
                hints.push((w.clone(), a.clone()));
            }
            None => problems.push(format!("{w:?}")),
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    let mut msg = format!(
        "column(s) not found in table {table}: {} — stopping before loading. \
         Table columns: {}",
        problems.join(", "),
        actual.join(", ")
    );
    if !hints.is_empty() {
        let fixed: Vec<String> = hints.iter().map(|(w, a)| format!("{w} → {a}")).collect();
        msg.push_str(&format!(
            ". Column names are case-sensitive here (a table created without \
             quotes has upper-case names on Snowflake): write {}",
            fixed.join(", ")
        ));
    }
    Err(msg)
}

#[cfg(test)]
#[path = "../../tests/unit/sql_names_tests.rs"]
mod tests;
