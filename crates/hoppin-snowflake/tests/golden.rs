//! SQL generation regression tests.
//!
//! Each case's full script is compared with `tests/golden/<name>.sql`.
//! After an intended change, regenerate with
//! `UPDATE_GOLDEN=1 cargo test -p hoppin-snowflake --test golden` and review the diff.

use std::path::PathBuf;

use hoppin_core::{MonthSet, Period, PeriodSpec};
use hoppin_snowflake::{LoadMeta, PeriodColumn, ReplaceTarget, plan_replace};

fn target(table: &str, col: PeriodColumn, cols: &[&str]) -> ReplaceTarget {
    let prefix = table.rsplit_once('.').map_or("", |(p, _)| p);
    ReplaceTarget {
        table: table.into(),
        period_column: col,
        columns: cols.iter().map(|c| c.to_string()).collect(),
        history_table: format!("{prefix}.HOPPIN_LOAD_HISTORY"),
        sum_columns: cols
            .iter()
            .filter(|c| ["金額", "AMOUNT"].contains(c))
            .map(|c| c.to_string())
            .collect(),
        max_change: None,
    }
}

fn month(s: &str) -> Period {
    Period::parse(s).unwrap()
}

fn check(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.sql"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing {}; run with UPDATE_GOLDEN=1", path.display()))
        .replace("\r\n", "\n");
    assert_eq!(actual, expected, "SQL for {name} changed");
}

#[test]
fn month_text_ja() {
    let t = target(
        "SALES.PUBLIC.売上明細",
        PeriodColumn::YearMonthText("対象月".into()),
        &["対象月", "売上日", "得意先名", "金額"],
    );
    let meta = LoadMeta {
        load_id: "hoppin-202611".into(),
        source_files: vec!["売上明細表_202611.xlsx".into()],
        source_hashes: vec!["sha256:0f1e2d3c".into()],
        ..LoadMeta::default()
    };
    let plan = plan_replace(&t, &month("202611").into(), &meta).unwrap();
    check("month_text_ja", &plan.to_sql_script());
}

#[test]
fn relative_months_with_skip_date_zh_hans() {
    let t = target(
        "数据库.销售.销售明细",
        PeriodColumn::Date("销售日期".into()),
        &["销售日期", "客户名称", "金额"],
    );
    // Daily run on 2027-01: last month has a file, this month not yet.
    let months = PeriodSpec::parse("this-month,last-month")
        .unwrap()
        .resolve((2027, 1));
    assert_eq!(months.label(), "202612-202701");
    let meta = LoadMeta {
        load_id: "daily-20270105".into(),
        source_files: vec!["销售明细_202612.xlsx".into()],
        source_hashes: vec![],
        skipped: vec![month("202701")],
        cleared: vec![],
        read_options: String::new(),
    };
    let plan = plan_replace(&t, &month("202612").into(), &meta).unwrap();
    check(
        "relative_months_with_skip_date_zh_hans",
        &plan.to_sql_script(),
    );
}

#[test]
fn year_with_cleared_months_zh_hant() {
    let t = target(
        "資料庫.銷售.銷售明細",
        PeriodColumn::YearMonthText("年月".into()),
        &["年月", "客戶名稱", "金額"],
    );
    // Year 2026: files for Jan-Oct, Nov-Dec deleted (--on-missing delete).
    let loaded = MonthSet::new((1..=10).map(|m| Period::month(2026, m).unwrap()));
    let meta = LoadMeta {
        load_id: "year-2026".into(),
        source_files: (1..=10)
            .map(|m| format!("銷售明細_2026{m:02}.xlsx"))
            .collect(),
        source_hashes: vec![],
        skipped: vec![],
        cleared: vec![month("202611"), month("202612")],
        read_options: String::new(),
    };
    let plan = plan_replace(&t, &loaded, &meta).unwrap();
    check("year_with_cleared_months_zh_hant", &plan.to_sql_script());
}

#[test]
fn cleared_only_date() {
    let t = target(
        "SALES.PUBLIC.SALES_LINES",
        PeriodColumn::Date("SALES_DATE".into()),
        &["SALES_DATE", "AMOUNT"],
    );
    let meta = LoadMeta {
        load_id: "clear-202610".into(),
        cleared: vec![month("202610")],
        ..LoadMeta::default()
    };
    let plan = plan_replace(&t, &MonthSet::new([]), &meta).unwrap();
    check("cleared_only_date", &plan.to_sql_script());
}
