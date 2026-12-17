//! Change guard for period replace (`--max-change`): compare the rows a
//! replace is about to delete with the rows that replace them, period by
//! period, and stop before anything is deleted when they differ too much.
//!
//! A monthly file that is truncated, from the wrong month or from a test
//! export still has the right month in its name, so every other check
//! passes. Comparing it with what the table already holds catches it.
//!
//! The comparison runs on the stage table before the transaction opens, so
//! a refused run changes nothing. Only periods that already have rows are
//! compared; a period loaded for the first time has nothing to compare with.

use std::fmt;

use super::Dialect;
use crate::{MonthSet, Period};

/// Returned by a change query when the existing total is zero or NULL, so
/// no percentage can be computed.
pub const NO_BASE: i64 = -999_999_999_999_999;

/// Change percentages are clamped to this many basis points (±10¹⁰ %).
const CLAMP_BP: i64 = 100_000_000_000_000;

/// What one comparison measures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Measure {
    /// Number of rows.
    Rows,
    /// Total of a `--sum-columns` column.
    Sum(String),
}

impl fmt::Display for Measure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Measure::Rows => f.write_str("rows"),
            Measure::Sum(c) => f.write_str(c),
        }
    }
}

/// One comparison to run: three queries that each return one integer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeCheck {
    pub period: Period,
    pub measure: Measure,
    /// The value in the target now (row count, or total rounded to an integer).
    pub old_sql: String,
    /// The value in the stage (the new files).
    pub new_sql: String,
    /// For totals: the change in basis points of the exact totals, or
    /// [`NO_BASE`]. `None` for row counts (computed from the counts).
    pub change_sql: Option<String>,
}

/// Result of one comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub period: Period,
    pub measure: Measure,
    pub old: i64,
    pub new: i64,
    /// Change in basis points (1/100 %), `None` when the period had no rows
    /// (or a zero total) before.
    pub change_bp: Option<i64>,
}

impl Comparison {
    /// Build from the query results (`change` from `change_sql`, if any).
    pub fn new(check: &ChangeCheck, old: i64, new: i64, change: Option<i64>) -> Comparison {
        let change_bp = match change {
            Some(NO_BASE) => None,
            Some(bp) => Some(bp),
            None if old == 0 => None,
            None => {
                let bp = (i128::from(new) - i128::from(old)) * 10_000 / i128::from(old.abs());
                Some(bp.clamp(-i128::from(CLAMP_BP), i128::from(CLAMP_BP)) as i64)
            }
        };
        Comparison {
            period: check.period,
            measure: check.measure.clone(),
            old,
            new,
            change_bp,
        }
    }

    /// Whether the change is larger than `max_percent`.
    pub fn exceeds(&self, max_percent: u32) -> bool {
        self.change_bp
            .is_some_and(|bp| bp.unsigned_abs() > u64::from(max_percent) * 100)
    }

    /// `202611  rows   12,345 → 3,210  (-74.0%)`
    fn line(&self, measure_width: usize) -> String {
        let change = match self.change_bp {
            Some(bp) => format!("({})", percent(bp)),
            None => "(new period, not compared)".to_string(),
        };
        let measure = self.measure.to_string();
        let pad = measure_width.saturating_sub(display_width(&measure));
        format!(
            "  {}  {measure}{}  {} → {}  {change}",
            self.period,
            " ".repeat(pad),
            thousands(self.old),
            thousands(self.new),
        )
    }
}

/// `-74.0%`, `+5.2%`, `±0.0%`
fn percent(bp: i64) -> String {
    let sign = match bp.signum() {
        1 => "+",
        -1 => "-",
        _ => "±",
    };
    let abs = bp.unsigned_abs();
    // basis points → percent with one decimal, rounded half up.
    let tenths = (abs + 5) / 10;
    format!("{sign}{}.{}%", tenths / 10, tenths % 10)
}

/// `1234567` → `1,234,567`
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Terminal columns of `s` (CJK characters take two).
fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| if (c as u32) >= 0x1100 { 2 } else { 1 })
        .sum()
}

/// The comparison as a table, one line per period and measure.
pub fn format_comparisons(comparisons: &[Comparison]) -> String {
    let width = comparisons
        .iter()
        .map(|c| display_width(&c.measure.to_string()))
        .max()
        .unwrap_or(0);
    comparisons.iter().map(|c| c.line(width) + "\n").collect()
}

/// Check the comparisons against `--max-change`. The error explains what
/// differs, that nothing was changed, and how to go on.
pub fn enforce(comparisons: &[Comparison], max_percent: u32) -> Result<(), String> {
    let over: Vec<Comparison> = comparisons
        .iter()
        .filter(|c| c.exceeds(max_percent))
        .cloned()
        .collect();
    if over.is_empty() {
        return Ok(());
    }
    let worst = over
        .iter()
        .filter_map(|c| c.change_bp)
        .map(|bp| bp.unsigned_abs())
        .max()
        .unwrap_or(0);
    // Smallest whole percent that lets every period through.
    let needed = worst.div_ceil(100);
    Err(format!(
        "the new data differs from the rows already in the table by more than \
         --max-change {max_percent}% (old → new):\n{}\
         This often means a truncated file, a file from another month, or a test export. \
         Nothing was deleted or loaded.\n\
         If the new files are right, run again with --max-change {needed} \
         (or leave --max-change out to skip this comparison).",
        format_comparisons(&over)
    ))
}

/// The queries comparing each period of `months` in `table` (what is there
/// now) with `stage` (the new rows). `predicate` returns the `WHERE`
/// condition for one period on the given (quoted) period column.
pub fn change_checks(
    d: Dialect,
    table: &str,
    stage: &str,
    months: &MonthSet,
    sum_columns: &[String],
    quote_ident: impl Fn(&str) -> String,
    predicate: impl Fn(&MonthSet) -> String,
) -> Vec<ChangeCheck> {
    let mut checks = Vec::new();
    for &period in months.months() {
        let only = MonthSet::new([period]);
        let p = predicate(&only);
        checks.push(ChangeCheck {
            period,
            measure: Measure::Rows,
            old_sql: format!("SELECT COUNT(*) FROM {table} WHERE {p}"),
            new_sql: format!("SELECT COUNT(*) FROM {stage} WHERE {p}"),
            change_sql: None,
        });
        for c in sum_columns {
            let q = quote_ident(c);
            let total = |from: &str| {
                format!(
                    "SELECT {}",
                    int_of(d, &round(d, &format!("COALESCE(SUM({q}), 0)")))
                ) + &format!(" FROM {from} WHERE {p}")
            };
            let bp = format!(
                "CASE WHEN o.v IS NULL OR o.v = 0 THEN {NO_BASE}\n  \
                 WHEN ABS(COALESCE(n.v, 0) - o.v) >= 10000000000 * ABS(o.v) \
                 THEN SIGN(COALESCE(n.v, 0) - o.v) * {CLAMP_BP}\n  \
                 ELSE {} END",
                round(d, "(COALESCE(n.v, 0) - o.v) * 10000.0 / ABS(o.v)")
            );
            checks.push(ChangeCheck {
                period,
                measure: Measure::Sum(c.clone()),
                old_sql: total(table),
                new_sql: total(stage),
                change_sql: Some(format!(
                    "SELECT {}\n  FROM (SELECT SUM({q}) AS v FROM {table} WHERE {p}) o,\n  \
                     (SELECT SUM({q}) AS v FROM {stage} WHERE {p}) n",
                    int_of(d, &bp)
                )),
            });
        }
    }
    checks
}

/// `expr` rounded to a whole number (SQL Server's ROUND needs the digits).
fn round(d: Dialect, expr: &str) -> String {
    if d == Dialect::SqlServer {
        format!("ROUND({expr}, 0)")
    } else {
        format!("ROUND({expr})")
    }
}

/// `expr` as a 64-bit integer.
fn int_of(d: Dialect, expr: &str) -> String {
    let ty = match d {
        Dialect::Snowflake => "NUMBER(18, 0)",
        Dialect::Postgres => "BIGINT",
        Dialect::MySql | Dialect::MariaDb => "SIGNED",
        Dialect::Sqlite => "INTEGER",
        Dialect::SqlServer => "BIGINT",
        Dialect::Oracle => "NUMBER(19)",
    };
    format!("CAST({expr} AS {ty})")
}

#[cfg(test)]
mod tests {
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
}
