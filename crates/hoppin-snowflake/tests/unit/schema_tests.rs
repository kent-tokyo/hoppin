use super::*;
use crate::exec::ExecError;
use std::collections::VecDeque;

fn c(s: &str) -> Column {
    Column::parse(s).unwrap()
}
fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn types_are_normalized_and_sql_injection_is_rejected() {
    for (input, want) in [
        ("int", "NUMBER(38,0)"),
        ("number(12, 3)", "NUMBER(12,3)"),
        ("text", "VARCHAR(16777216)"),
        ("timestamp_tz", "TIMESTAMP_TZ(9)"),
        ("binary", "BINARY(8388608)"),
    ] {
        assert_eq!(canonical_type(input).unwrap(), want);
    }
    for ty in [
        "NUMBER(39,0)",
        "NUMBER(4,5)",
        "VARCHAR(0)",
        "TIME(10)",
        "ARRAY;DROP TABLE X",
        "NUMBER(1) DEFAULT 0",
        "VARCHAR(1)--",
    ] {
        assert!(canonical_type(ty).is_err(), "{ty}");
    }
}

#[test]
fn plans_create_add_and_blocks_mismatched_types() {
    let desired = vec![c("ID=NUMBER(38,0)"), c("氏名=VARCHAR(100)")];
    let create = plan("DB.PUBLIC.SALES", &desired, None).unwrap();
    assert_eq!(
        create.statements,
        ["CREATE TABLE \"DB\".\"PUBLIC\".\"SALES\" (\"ID\" NUMBER(38,0), \"氏名\" VARCHAR(100))"]
    );
    let actual = vec![c("ID=NUMBER(38,0)")];
    let add = plan("DB.PUBLIC.SALES", &desired, Some(&actual)).unwrap();
    assert_eq!(
        add.statements,
        ["ALTER TABLE \"DB\".\"PUBLIC\".\"SALES\" ADD COLUMN \"氏名\" VARCHAR(100)"]
    );
    assert!(add.mismatches.is_empty());
    let mismatch = plan("DB.PUBLIC.SALES", &desired, Some(&[c("ID=VARCHAR(20)")])).unwrap();
    assert_eq!(mismatch.mismatches.len(), 1);
    assert!(plan("T", &[c("X=INT"), c("X=INT")], None).is_err());
    assert!(plan("DB..T", &desired, None).is_err());
    let escaped = plan("D.S.T", &[c("名\"前=INT")], None).unwrap();
    assert!(escaped.statements[0].contains("\"名\"\"前\""));
}

#[derive(Default)]
struct Mock {
    rows: VecDeque<Option<Vec<String>>>,
    queries: Vec<String>,
    calls: Vec<String>,
    fail_at: Option<usize>,
}
impl Executor for Mock {
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
        if self.fail_at == Some(self.calls.len()) {
            return Err(ExecError("denied".into()));
        }
        self.calls.push(sql.into());
        Ok(())
    }
    async fn execute_bound(&mut self, _: &str, _: Vec<Option<String>>) -> Result<(), ExecError> {
        unreachable!()
    }
    async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
        unreachable!()
    }
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        self.queries.push(sql.into());
        Ok(self.rows.pop_front().unwrap_or(None))
    }
}

#[test]
fn inspection_fails_closed_and_apply_reports_partial_ddl() {
    let desired = vec![c("ID=NUMBER(10,0)"), c("NAME=VARCHAR(40)"), c("X=DATE")];
    let mut session = Mock {
        rows: VecDeque::from([
            Some(vec!["BASE TABLE".into()]),
            Some(vec![r#"["ID","NUMBER(9,0)"]"#.into()]),
        ]),
        ..Mock::default()
    };
    let p = rt()
        .block_on(inspect(&mut session, "DB.PUBLIC.T", &desired))
        .unwrap();
    assert_eq!(p.mismatches.len(), 1);
    assert_eq!(p.statements.len(), 2);
    assert!(rt().block_on(apply(&mut session, &p)).is_err());
    assert!(session.calls.is_empty());
    assert!(
        rt().block_on(inspect(&mut Mock::default(), "T", &desired))
            .is_err()
    );
    let mut view = Mock {
        rows: VecDeque::from([Some(vec!["VIEW".into()])]),
        ..Mock::default()
    };
    assert!(rt().block_on(inspect(&mut view, "T", &desired)).is_err());
    let mut m = Mock {
        fail_at: Some(1),
        ..Mock::default()
    };
    let p = SchemaPlan {
        statements: vec!["first".into(), "second".into()],
        mismatches: vec![],
    };
    assert!(
        rt().block_on(apply(&mut m, &p))
            .unwrap_err()
            .contains("after 1 change(s) applied")
    );
    assert_eq!(m.calls, ["first"]);
}

#[test]
fn live_snowflake_schema_create_add_and_detect_mismatch() {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        return;
    }
    let config = crate::SnowflakeConfig::from_env().unwrap();
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let table = format!("HOPPIN_SCHEMA_TEST_{}_{suffix:X}", std::process::id());
    struct Cleanup {
        config: crate::SnowflakeConfig,
        table: String,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            rt().block_on(async {
                if let Ok(mut s) = crate::connect(&self.config).await {
                    let _ = s
                        .execute(&format!("DROP TABLE IF EXISTS {}", quote_name(&self.table)))
                        .await;
                }
            });
        }
    }
    let _cleanup = Cleanup {
        config: config.clone(),
        table: table.clone(),
    };
    rt().block_on(async {
        let mut session = crate::connect(&config).await.unwrap();
        let initial = vec![
            c("ID=NUMBER(38,0)"),
            c("名=VARCHAR(200)"),
            c("AT=TIMESTAMP_TZ(9)"),
        ];
        let create = inspect(&mut session, &table, &initial).await.unwrap();
        assert_eq!(create.statements.len(), 1);
        assert_eq!(apply(&mut session, &create).await.unwrap(), 1);
        assert!(
            inspect(&mut session, &table, &initial)
                .await
                .unwrap()
                .statements
                .is_empty()
        );
        let mut expanded = initial.clone();
        expanded.push(c("DETAILS=VARIANT"));
        let add = inspect(&mut session, &table, &expanded).await.unwrap();
        assert_eq!(add.statements.len(), 1);
        assert_eq!(apply(&mut session, &add).await.unwrap(), 1);
        assert!(
            inspect(&mut session, &table, &expanded)
                .await
                .unwrap()
                .statements
                .is_empty()
        );
        let mismatch = vec![c("ID=VARCHAR(20)"), c("SHOULD_NOT_EXIST=DATE")];
        let p = inspect(&mut session, &table, &mismatch).await.unwrap();
        assert_eq!(p.mismatches.len(), 1);
        assert!(apply(&mut session, &p).await.is_err());
        let after = inspect(&mut session, &table, &[c("SHOULD_NOT_EXIST=DATE")])
            .await
            .unwrap();
        assert_eq!(after.statements.len(), 1);
    });
}
