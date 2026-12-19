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
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn exact_names_pass() {
        let actual = v(&["SALES_NO", "売上日", "amount"]);
        assert!(check_columns("T", &v(&["SALES_NO", "売上日", "amount"]), &actual, true).is_ok());
    }

    #[test]
    fn case_only_differences_get_a_hint() {
        let actual = v(&["SALES_NO", "AMOUNT", "売上日"]);
        let e = check_columns(
            "DB.S.T",
            &v(&["sales_no", "売上日", "Amount"]),
            &actual,
            true,
        )
        .unwrap_err();
        assert!(e.contains("\"sales_no\" (did you mean SALES_NO?)"), "{e}");
        assert!(e.contains("sales_no → SALES_NO, Amount → AMOUNT"), "{e}");
        assert!(e.contains("Table columns: SALES_NO, AMOUNT, 売上日"), "{e}");
        // Case-insensitive databases (MySQL, SQLite) accept them.
        assert!(check_columns("T", &v(&["sales_no", "Amount"]), &actual, false).is_ok());
    }

    #[test]
    fn missing_names_are_listed() {
        let e = check_columns("T", &v(&["売上番号"]), &v(&["SALES_NO"]), true).unwrap_err();
        assert!(e.contains("\"売上番号\" —"), "{e}");
        assert!(!e.contains("case-sensitive"), "{e}");
        let e = check_columns("T", &v(&["x"]), &v(&["a"]), false).unwrap_err();
        assert!(e.contains("not found in table T"), "{e}");
    }
}
