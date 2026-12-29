use super::*;

fn number(p: u32, s: u32) -> ColumnType {
    column_type("NUMBER", Some(p), Some(s))
}

fn fit(ty: ColumnType, raw: &str) -> Result<String, String> {
    fit_text(ty, &ValueFormat::default(), raw)
}

#[test]
fn numbers_that_would_be_rounded_are_refused() {
    assert_eq!(fit(number(12, 2), "1,234.50").unwrap(), "1234.50");
    assert_eq!(fit(number(12, 2), "▲234").unwrap(), "-234");
    assert_eq!(fit(number(12, 2), "1.5E+3").unwrap(), "1500");
    assert!(fit(number(12, 2), "1.005").unwrap_err().contains("1.005"));
    assert!(fit(number(12, 2), "1.234567e0").is_err());
    assert!(fit(number(38, 0), "12.5").is_err());
    assert!(fit(number(3, 0), "1000").is_err());
    assert!(fit(number(12, 2), "abc").is_err());
}

#[test]
fn dates_and_text() {
    assert_eq!(
        fit(ColumnType::Date, "令和8年11月4日").unwrap(),
        "2026-11-04"
    );
    assert_eq!(
        fit(ColumnType::Date, "2026-11-04 00:00:00").unwrap(),
        "2026-11-04"
    );
    assert!(fit(ColumnType::Date, "2026-11-04 13:00:00").is_err());
    // Left to Snowflake.
    assert_eq!(fit(ColumnType::Date, "04-Nov-2026").unwrap(), "04-Nov-2026");
    assert_eq!(
        fit(
            ColumnType::Timestamp { fraction: None },
            "2026-11-04 10:00:00+09:00"
        )
        .unwrap(),
        "2026-11-04 10:00:00+09:00"
    );
    assert_eq!(fit(ColumnType::Other, "1,234").unwrap(), "1,234");
    assert_eq!(fit(ColumnType::Float, "NaN").unwrap(), "NaN");
}

#[test]
fn the_given_format_is_applied_strictly() {
    let de = ValueFormat::for_locale("de").unwrap();
    assert_eq!(fit_text(number(12, 2), &de, "1.234,5").unwrap(), "1234.5");
    assert_eq!(
        fit_text(ColumnType::Date, &de, "04.11.2026").unwrap(),
        "2026-11-04"
    );
    assert!(fit_text(ColumnType::Date, &de, "04-Nov-2026").is_err());
}

#[test]
fn types_are_read_by_name() {
    struct Rows;
    impl Executor for Rows {
        async fn execute(&mut self, _: &str) -> Result<(), crate::exec::ExecError> {
            unreachable!()
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), crate::exec::ExecError> {
            unreachable!()
        }
        async fn query_i64(&mut self, _: &str) -> Result<i64, crate::exec::ExecError> {
            unreachable!()
        }
        async fn query_strings(
            &mut self,
            sql: &str,
        ) -> Result<Option<Vec<String>>, crate::exec::ExecError> {
            assert!(sql.contains("NUMERIC_SCALE") && sql.contains("TABLE_NAME = 'T'"));
            Ok(Some(vec![
                r#"{"n":"金額","t":"NUMBER","p":16,"s":2}"#.into(),
                r#"{"n":"DAY","t":"DATE"}"#.into(),
            ]))
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let types = rt
        .block_on(column_types(&mut Rows, "T", &["DAY".into(), "金額".into()]))
        .unwrap()
        .unwrap();
    assert_eq!(types, [ColumnType::Date, number(16, 2)]);
    assert!(
        rt.block_on(column_types(&mut Rows, "T", &["NOPE".into()]))
            .is_err()
    );
}
