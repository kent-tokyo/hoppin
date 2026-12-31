use super::*;

fn check(measure: Measure) -> ChangeCheck {
    ChangeCheck {
        period: Period::Month {
            year: 2026,
            month: 11,
        },
        measure,
        old_sql: String::new(),
        new_sql: String::new(),
        change_sql: None,
    }
}

#[test]
fn row_changes_in_basis_points() {
    let c = Comparison::new(&check(Measure::Rows), 12_345, 3_210, None);
    assert_eq!(c.change_bp, Some(-7399));
    assert!(c.exceeds(30));
    assert!(!c.exceeds(74));
    let same = Comparison::new(&check(Measure::Rows), 100, 100, None);
    assert_eq!(same.change_bp, Some(0));
    assert!(!same.exceeds(0));
}

#[test]
fn new_periods_are_not_compared() {
    let c = Comparison::new(&check(Measure::Rows), 0, 500, None);
    assert_eq!(c.change_bp, None);
    assert!(!c.exceeds(0));
    let s = Comparison::new(&check(Measure::Sum("金額".into())), 0, 9, Some(NO_BASE));
    assert_eq!(s.change_bp, None);
}

#[test]
fn percent_and_thousands() {
    assert_eq!(percent(-7399), "-74.0%");
    assert_eq!(percent(520), "+5.2%");
    assert_eq!(percent(0), "±0.0%");
    assert_eq!(thousands(1_234_567), "1,234,567");
    assert_eq!(thousands(-1_000), "-1,000");
    assert_eq!(thousands(999), "999");
}

#[test]
fn error_lists_periods_and_the_value_to_use() {
    let rows = Comparison::new(&check(Measure::Rows), 12_345, 3_210, None);
    let ok = Comparison::new(&check(Measure::Sum("金額".into())), 1000, 1100, Some(1000));
    let e = enforce(&[rows, ok], 30).unwrap_err();
    assert!(e.contains("202611  rows  12,345 → 3,210  (-74.0%)"), "{e}");
    assert!(!e.contains("金額"), "{e}");
    assert!(e.contains("Nothing was deleted or loaded"), "{e}");
    assert!(e.contains("--max-change 74"), "{e}");
}

#[test]
fn within_limit_passes() {
    let ok = Comparison::new(&check(Measure::Sum("金額".into())), 1000, 1300, Some(3000));
    assert!(enforce(&[ok], 30).is_ok());
}

#[test]
fn queries_per_period_and_sum_column() {
    let months = MonthSet::new([
        Period::Month {
            year: 2026,
            month: 10,
        },
        Period::Month {
            year: 2026,
            month: 11,
        },
    ]);
    let checks = change_checks(
        Dialect::Postgres,
        "\"売上\"",
        "\"stage\"",
        &months,
        &["金額".to_string()],
        |c| format!("\"{c}\""),
        |m| format!("\"年月\" = '{}'", m.label()),
    );
    assert_eq!(checks.len(), 4);
    assert_eq!(
        checks[0].old_sql,
        "SELECT COUNT(*) FROM \"売上\" WHERE \"年月\" = '202610'"
    );
    assert_eq!(
        checks[1].new_sql,
        "SELECT CAST(ROUND(COALESCE(SUM(\"金額\"), 0)) AS BIGINT) FROM \"stage\" WHERE \"年月\" = '202610'"
    );
    assert!(
        checks[1]
            .change_sql
            .as_deref()
            .unwrap()
            .starts_with("SELECT CAST(CASE WHEN o.v IS NULL")
    );
    assert_eq!(checks[2].period.to_string(), "202611");
}

/// The smallest total has no positive counterpart in 64 bits.
#[test]
fn the_smallest_total_is_compared() {
    let c = Comparison::new(&check(Measure::Rows), i64::MIN, 0, None);
    assert_eq!(c.change_bp, Some(10_000));
}
