use super::*;
use hoppin_snowflake::exec::ExecError;

struct Mock {
    warehouse: bool,
    columns: Vec<String>,
}

impl Executor for Mock {
    async fn execute(&mut self, _: &str) -> Result<(), ExecError> {
        unreachable!("the check changes nothing")
    }
    async fn execute_bound(&mut self, _: &str, _: Vec<Option<String>>) -> Result<(), ExecError> {
        unreachable!("the check changes nothing")
    }
    async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
        unreachable!()
    }
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        if sql.contains("CURRENT_ROLE") {
            let warehouse = if self.warehouse { "\"WH\"" } else { "null" };
            Ok(Some(vec![format!(r#"{{"warehouse":{warehouse}}}"#)]))
        } else {
            Ok(Some(self.columns.clone()))
        }
    }
}

fn ok(warehouse: bool, columns: &[&str]) -> bool {
    let mut mock = Mock {
        warehouse,
        columns: columns.iter().map(|c| c.to_string()).collect(),
    };
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(check(&mut mock, Some("T"), None))
        .unwrap()
}

#[test]
fn missing_warehouse_or_table_fails() {
    assert!(ok(true, &["A"]));
    assert!(!ok(false, &["A"]));
    assert!(!ok(true, &[]));
}

#[test]
fn arguments() {
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse(&args(&["--connection", "prod", "--table", "T"])).unwrap(),
        Options {
            connection: Some("prod".into()),
            table: Some("T".into()),
            stage: None
        }
    );
    assert!(parse(&args(&["--stage", "@S"])).is_err());
    assert!(parse(&args(&["--table"])).is_err());
    assert!(parse(&args(&["--x", "1"])).is_err());
}
