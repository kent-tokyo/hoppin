use super::*;
use crate::data::{DataType, Field, Location, Rejected, Row, Schema};
use crate::sql::{LoadMeta, PeriodColumn, Target, plan_append, plan_replace};
use crate::{MonthSet, Period};
use std::task::{Context, Waker};

#[test]
fn stage_duplicate_key_is_explained() {
    let e = RunError {
        dialect: Dialect::MySql,
        kind: RunErrorKind::Sql(
            "1062 (23000): Duplicate entry '1' for key 'hoppin_stage_00ff.PRIMARY'".into(),
        ),
        step: 3,
        rolled_back: false,
        rollback_error: None,
    };
    let text = e.to_string();
    assert!(
        text.starts_with("the source has the same key more than once"),
        "{text}"
    );
    assert!(text.contains("unique step") && text.ends_with("the target table was not changed"));
}

/// The fake session never waits, so one poll finishes each future.
fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("fake session future is pending"),
    }
}

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    /// Values returned by checks, in order (0 when exhausted).
    checks: Vec<i64>,
    fail_on: Option<&'static str>,
}

impl Session for Fake {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    async fn execute(&mut self, sql: &str) -> Result<(), String> {
        self.log.push(sql.lines().next().unwrap_or("").to_string());
        match self.fail_on {
            Some(p) if sql.starts_with(p) => Err(format!("{p} failed")),
            _ => Ok(()),
        }
    }
    async fn query_i64(&mut self, sql: &str) -> Result<i64, String> {
        self.log.push(format!("check {}", sql.replace('\n', " ")));
        Ok(if self.checks.is_empty() {
            0
        } else {
            self.checks.remove(0)
        })
    }
    async fn insert_rows(
        &mut self,
        _table: &str,
        columns: &[String],
        rows: &[Vec<Value>],
    ) -> Result<(), String> {
        for r in rows {
            assert_eq!(r.len(), columns.len());
        }
        self.log.push(format!("insert {}", rows.len()));
        Ok(())
    }
}

struct Rows {
    schema: Schema,
    items: std::vec::IntoIter<Item>,
}

impl RecordSource for Rows {
    fn schema(&self) -> &Schema {
        &self.schema
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        Ok(self.items.next())
    }
    fn name(&self) -> String {
        "売上.csv".into()
    }
}

fn source(n: usize, rejected: usize) -> Rows {
    let mut items: Vec<Item> = (0..n)
        .map(|i| {
            Item::Row(Row {
                row: i as u64 + 2,
                // Source columns in another order than the target's.
                values: vec![Value::Int(100), Value::Text("202611".into())],
            })
        })
        .collect();
    for _ in 0..rejected {
        items.push(Item::Rejected(Rejected {
            location: Location::file("売上.csv").with_row(9),
            reason: "not a number".into(),
            raw: vec![],
        }));
    }
    Rows {
        schema: Schema::new(vec![
            Field::new("金額", DataType::Integer),
            Field::new("対象月", DataType::String),
        ]),
        items: items.into_iter(),
    }
}

fn target() -> Target {
    Target {
        table: "売上明細".into(),
        columns: vec!["対象月".into(), "金額".into()],
        history_table: "hoppin_load_history".into(),
        sum_columns: vec!["金額".into()],
        max_change: None,
    }
}

fn replace_plan() -> crate::sql::Plan {
    plan_replace(
        Dialect::Postgres,
        &target(),
        &PeriodColumn::YearMonthText("対象月".into()),
        &MonthSet::from(Period::month(2026, 11).unwrap()),
        &LoadMeta::new("r1"),
    )
    .unwrap()
}

#[test]
fn success_in_batches() {
    let mut s = Fake::default();
    let opts = RunOptions {
        batch_rows: 2,
        ..RunOptions::default()
    };
    let r = block_on(run_plan(&mut s, &replace_plan(), &mut source(5, 0), opts)).unwrap();
    assert_eq!(r.rows, 5);
    assert_eq!(s.log.iter().filter(|l| l.starts_with("insert")).count(), 3);
    assert!(s.log.iter().any(|l| l == "COMMIT"));
    assert!(!s.log.iter().any(|l| l == "ROLLBACK"));
}

#[test]
fn failed_check_inside_transaction_rolls_back() {
    // Three stage checks pass, the row count reconciliation fails.
    let mut s = Fake {
        checks: vec![0, 0, 0, 3],
        ..Fake::default()
    };
    let e = block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut source(1, 0),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(e.rolled_back);
    assert!(matches!(e.kind, RunErrorKind::Check { value: 3, .. }));
    assert!(s.log.iter().any(|l| l == "ROLLBACK"));
    assert!(!s.log.iter().any(|l| l == "COMMIT"));
    let last = s.log.last().unwrap();
    assert!(
        last.starts_with("INSERT INTO \"hoppin_load_history\""),
        "{last}"
    );
    assert!(e.to_string().ends_with("changes were rolled back"));
}

#[test]
fn rejected_rows_stop_before_the_transaction() {
    let mut s = Fake::default();
    let e = block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut source(1, 1),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(!e.rolled_back);
    assert!(e.to_string().contains("売上.csv, row 9: not a number"));
    assert!(!s.log.iter().any(|l| l == "BEGIN"));

    let mut s = Fake::default();
    let r = block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut source(1, 1),
        RunOptions {
            max_rejected: 1,
            ..RunOptions::default()
        },
    ))
    .unwrap();
    assert_eq!((r.rows, r.rejected), (1, 1));
}

fn amounts(values: &[&str]) -> Rows {
    Rows {
        schema: Schema::new(vec![
            Field::new("金額", DataType::String),
            Field::new("対象月", DataType::String),
        ]),
        items: values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                Item::Row(Row {
                    row: i as u64 + 2,
                    values: vec![
                        if v.is_empty() {
                            Value::Null
                        } else {
                            Value::Text(v.to_string())
                        },
                        Value::Text("202611".into()),
                    ],
                })
            })
            .collect::<Vec<_>>()
            .into_iter(),
    }
}

#[test]
fn source_totals_are_exact_and_formatted_amounts_load_as_numbers() {
    #[derive(Default)]
    struct Capture(Fake, Vec<Vec<Value>>);
    impl Session for Capture {
        fn dialect(&self) -> Dialect {
            Dialect::Postgres
        }
        async fn execute(&mut self, sql: &str) -> Result<(), String> {
            self.0.execute(sql).await
        }
        async fn query_i64(&mut self, sql: &str) -> Result<i64, String> {
            self.0.query_i64(sql).await
        }
        async fn insert_rows(
            &mut self,
            _: &str,
            _: &[String],
            rows: &[Vec<Value>],
        ) -> Result<(), String> {
            self.1.extend(rows.iter().cloned());
            Ok(())
        }
    }
    let mut s = Capture::default();
    block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut amounts(&["1,234.00", "▲234", "", "(0.50)"]),
        RunOptions::default(),
    ))
    .unwrap();
    let check =
        s.0.log
            .iter()
            .find(|l| l.contains("SELECT SUM(\"金額\") FROM \"hoppin_stage_"))
            .unwrap();
    assert!(
        check.ends_with("IS NOT DISTINCT FROM 999.5 THEN 0 ELSE 1 END"),
        "{check}"
    );
    let loaded: Vec<&Value> = s.1.iter().map(|r| &r[1]).collect();
    assert_eq!(
        loaded,
        [
            &Value::Decimal("1234.00".into()),
            &Value::Decimal("-234".into()),
            &Value::Null,
            &Value::Decimal("-0.50".into()),
        ]
    );

    // A stage total that differs from the source stops the run before
    // the transaction.
    let mut s = Fake {
        checks: vec![0, 0, 1],
        ..Fake::default()
    };
    let e = block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut amounts(&["1,234.00", "-234"]),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(!e.rolled_back);
    assert!(
        e.to_string().contains(
            "total of 金額 in the stage does not match the source files (source total 1000)"
        ),
        "{e}"
    );
    assert!(!s.log.iter().any(|l| l == "BEGIN"));

    // Text that is not a number in a sum column is an error.
    let e = block_on(run_plan(
        &mut Fake::default(),
        &replace_plan(),
        &mut amounts(&["1,234", "12円"]),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("売上.csv, row 3, column 金額: \"12円\" is not a number"),
        "{e}"
    );

    // No values at all: the source total is NULL, like SQL's SUM.
    let mut s = Fake::default();
    block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut amounts(&[""]),
        RunOptions::default(),
    ))
    .unwrap();
    assert!(
        s.log
            .iter()
            .any(|l| l.contains("IS NOT DISTINCT FROM NULL"))
    );
}

#[test]
fn missing_column_and_sql_error() {
    let mut t = target();
    t.columns.push("店舗".into());
    let plan = plan_append(Dialect::Postgres, &t, &LoadMeta::new("r")).unwrap();
    let e = block_on(run_plan(
        &mut Fake::default(),
        &plan,
        &mut source(1, 0),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(e.to_string().contains("column \"店舗\" is not in 売上.csv"));

    let mut s = Fake {
        fail_on: Some("INSERT INTO \"売上明細\""),
        ..Fake::default()
    };
    let e = block_on(run_plan(
        &mut s,
        &replace_plan(),
        &mut source(1, 0),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(e.rolled_back);
    assert!(e.to_string().starts_with("PostgreSQL error:"));
}
