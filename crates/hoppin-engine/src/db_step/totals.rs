//! Exact totals captured before the database can round staged values.
use super::*;
use hoppin_core::number::{DecimalTotal, parse_number};
pub(super) struct Totals {
    sums: Vec<(usize, String, DecimalTotal)>,
}
impl Totals {
    pub(super) fn new(
        columns: &[String],
        types: &[ColumnType],
        names: &[String],
    ) -> Result<Self, String> {
        let mut sums = Vec::new();
        let mut unique = std::collections::BTreeSet::new();
        for name in names {
            let i = columns
                .iter()
                .position(|c| c == name)
                .ok_or_else(|| format!("sum-columns: no input column {name}"))?;
            if !unique.insert(name) {
                return Err(format!("sum-columns: duplicate column {name}"));
            }
            if !matches!(
                types.get(i),
                Some(ColumnType::Integer | ColumnType::Decimal { .. })
            ) {
                return Err(format!(
                    "sum-columns: {name} needs an integer or decimal target type"
                ));
            }
            sums.push((i, name.clone(), DecimalTotal::new()));
        }
        Ok(Self { sums })
    }
    pub(super) fn observe(&mut self, row: &Row) -> Result<(), String> {
        for (i, name, total) in &mut self.sums {
            let v = row
                .values
                .get(*i)
                .ok_or("sum-columns: row is shorter than schema")?;
            if v.is_null() {
                continue;
            }
            if matches!(v, Value::Float(_)) {
                return Err(format!(
                    "sum-columns: cast floating-point column {name} to decimal before exact reconciliation"
                ));
            }
            let text = v.to_string();
            let value = parse_number(&text).ok_or_else(|| {
                format!(
                    "sum-columns: row {}, column {name} is not an exact decimal",
                    row.row
                )
            })?;
            total
                .add(&value)
                .map_err(|e| format!("sum-columns: {name}: {e}"))?;
        }
        Ok(())
    }
    pub(super) async fn verify<E: hoppin_snowflake::Executor>(
        &self,
        session: &mut E,
        table: &str,
    ) -> Result<(), String> {
        use hoppin_snowflake::replace::quote_ident;
        for (_, name, total) in &self.sums {
            let expected = total.total().unwrap_or_else(|| "0".into());
            let sql = format!(
                "SELECT CASE WHEN COALESCE(SUM({}), 0) = {expected} THEN 0 ELSE 1 END FROM {table}",
                quote_ident(name)
            );
            if session
                .query_i64(&sql)
                .await
                .map_err(|e| format!("staged total query failed for {name}: {e}"))?
                != 0
            {
                return Err(format!(
                    "staged total differs for {name}; expected source total {expected}; output withheld"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_snowflake::{Executor, exec::ExecError};
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        result: i64,
    }
    impl Executor for Fake {
        async fn execute(&mut self, _: &str) -> Result<(), ExecError> {
            unreachable!()
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), ExecError> {
            unreachable!()
        }
        async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
            self.calls.push(sql.into());
            Ok(self.result)
        }
    }
    #[tokio::test]
    async fn snowflake_totals_are_exact_quoted_and_fail_closed_on_mismatch() {
        let mut totals = Totals::new(
            &["am\"ount".into()],
            &[ColumnType::Decimal {
                precision: Some(18),
                scale: Some(3),
            }],
            &["am\"ount".into()],
        )
        .unwrap();
        for v in [
            Value::Decimal("10.005".into()),
            Value::Decimal("-3.001".into()),
            Value::Null,
        ] {
            totals
                .observe(&Row {
                    row: 1,
                    values: vec![v],
                })
                .unwrap();
        }
        let mut session = Fake::default();
        totals.verify(&mut session, "\"stage\"").await.unwrap();
        assert!(session.calls[0].contains("SUM(\"am\"\"ount\")"));
        assert!(session.calls[0].contains(" = 7.004 "));
        session.result = 1;
        assert!(
            totals
                .verify(&mut session, "\"stage\"")
                .await
                .unwrap_err()
                .contains("output withheld")
        );
        assert!(
            totals
                .observe(&Row {
                    row: 2,
                    values: vec![Value::Float(1.2)]
                })
                .is_err()
        );
    }
    #[test]
    fn non_decimal_missing_and_duplicate_sum_columns_are_rejected() {
        for types in [vec![ColumnType::Float], vec![ColumnType::Other]] {
            assert!(Totals::new(&["a".into()], &types, &["a".into()]).is_err());
        }
        assert!(Totals::new(&["a".into()], &[ColumnType::Integer], &["b".into()]).is_err());
        assert!(
            Totals::new(
                &["a".into()],
                &[ColumnType::Integer],
                &["a".into(), "a".into()]
            )
            .is_err()
        );
    }
}
