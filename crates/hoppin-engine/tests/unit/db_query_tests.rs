use super::*;

#[test]
fn snowflake_lookups_are_single_selects() {
    assert_eq!(
        lookup_sql("SELECT A FROM T WHERE ID = ?;", 1).unwrap(),
        "SELECT A FROM T WHERE ID = ?"
    );
    for sql in [
        "DELETE FROM T",
        "SELECT 1; DELETE FROM T",
        "SELECT 1 ->> DELETE FROM T",
    ] {
        assert!(lookup_sql(sql, 0).is_err(), "{sql}");
    }
    assert!(lookup_sql("SELECT ?", 0).is_err());
}

#[test]
fn change_counts_come_from_the_result_columns() {
    let schema = Schema::new(vec![
        Field::new("number of rows inserted", DataType::Integer),
        Field::new("number of rows updated", DataType::Integer),
    ]);
    let rows = vec![vec![Value::Decimal("2".into()), Value::Decimal("3".into())]];
    assert_eq!(changed_rows(&schema, &rows), 5);
}

#[test]
fn guarded_copy_never_disables_itself_for_empty_or_invalid_count() {
    let query = "COPY INTO T FROM 's3://bucket/data.csv' PURGE = FALSE";
    for expected in ["", " ", "0", "-1", "1.0", "18446744073709551616"] {
        let mut step = DbQuery::new(
            "copy",
            DbQueryOptions {
                url: "snowflake://".into(),
                query: query.into(),
                execute: true,
                copy_expected_rows: Some(expected.into()),
                ..Default::default()
            },
        );
        let error = step.output_schema(&Schema::new(Vec::new())).unwrap_err();
        assert!(
            error.to_string().contains("positive expected row count"),
            "{expected:?}: {error}"
        );
    }
}

#[test]
fn guarded_copy_requires_unambiguous_top_level_purge_false() {
    let base = "COPY INTO T FROM 's3://bucket/path/data.csv'";
    assert!(checked_copy_source(base).is_err());
    let protected = protect_copy_no_purge(base).unwrap();
    assert_eq!(protected, format!("{base} PURGE = FALSE"));
    assert_eq!(
        checked_copy_source(&protected).unwrap(),
        "s3://bucket/path/data.csv"
    );
    for suffix in [
        "PURGE=TRUE",
        "purge = true",
        "PURGE='FALSE'",
        "PURGE='TRUE' FALSE",
        "PURGE = $VALUE",
        "PURGE=FALSE PURGE=TRUE",
        "PURGE=FALSE PURGE=FALSE",
        "PURGE=(FALSE)",
        "FILE_FORMAT=(TYPE=CSV PURGE=FALSE",
    ] {
        let sql = format!("{base} {suffix}");
        assert!(protect_copy_no_purge(&sql).is_err(), "{sql}");
        assert!(checked_copy_source(&sql).is_err(), "{sql}");
    }
    for suffix in [
        "PURGE=FALSE",
        "purge = false",
        "FILE_FORMAT=(TYPE=CSV NULL_IF=('PURGE=TRUE')) PURGE=FALSE",
        "FORCE=TRUE PURGE=FALSE",
    ] {
        let sql = format!("{base} {suffix};");
        assert_eq!(protect_copy_no_purge(&sql).unwrap(), sql);
        assert!(checked_copy_source(&sql).is_ok(), "{sql}");
    }
    let nested = format!("{base} FILE_FORMAT=(TYPE=CSV NULL_IF=('PURGE=TRUE'))");
    let result = protect_copy_no_purge(&nested).unwrap();
    assert!(result.ends_with("PURGE = FALSE"));
    assert!(checked_copy_source(&result).is_ok());
}

#[test]
fn checked_copy_requires_the_published_file_and_exact_count() {
    let source = "s3://bucket/runs/123/data.csv";
    let sql = format!("COPY INTO T FROM '{source}' FILE_FORMAT = (TYPE = CSV) PURGE = FALSE");
    assert_eq!(checked_copy_source(&sql).unwrap(), source);
    assert_eq!(
        checked_copy_source(&format!(
            "COPY INTO \"DB\".\"T\"\nFROM\n'{source}' PURGE = FALSE"
        ))
        .unwrap(),
        source
    );
    assert!(checked_copy_source(&format!("DELETE FROM T; {sql}")).is_err());
    assert!(checked_copy_source(&format!("COPY INTO \"x FROM '{source}'\" FROM @other")).is_err());
    assert!(checked_copy_source(&format!("COPY INTO T FROM @other -- FROM '{source}'")).is_err());
    let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
    assert!(validate_copy_report(&report, source, 2).is_err());
    report
        .files
        .push(hoppin_snowflake::staged_copy::FileResult {
            file: source.into(),
            status: "LOADED".into(),
            rows_parsed: 2,
            rows_loaded: 2,
            errors_seen: 0,
            first_error: None,
        });
    assert!(validate_copy_report(&report, source, 2).is_ok());
    assert!(validate_copy_report(&report, source, 3).is_err());
    report.files[0].rows_parsed = 3;
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].rows_parsed = 2;
    report.files[0].errors_seen = 1;
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].errors_seen = 0;
    report.files[0].first_error = Some("inconsistent error".into());
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].first_error = None;
    report.files[0].file = "s3://other/runs/123/data.csv".into();
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].file = "runs/123/data.csv".into();
    assert!(validate_copy_report(&report, source, 2).is_ok());
    report.files[0].status = "SKIPPED".into();
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].status = "PARTIALLY_LOADED".into();
    assert!(validate_copy_report(&report, source, 2).is_err());
    report.files[0].status = "LOADED".into();
    report
        .files
        .push(hoppin_snowflake::staged_copy::FileResult {
            file: "runs/123/extra.csv".into(),
            status: "LOADED".into(),
            rows_parsed: 1,
            rows_loaded: 1,
            errors_seen: 0,
            first_error: None,
        });
    assert!(validate_copy_report(&report, source, 2).is_err());
}

#[test]
fn checked_copy_commits_only_the_matching_complete_file() {
    struct Mock {
        calls: Vec<String>,
        rows: Option<u64>,
        copy_error: bool,
        commit_error: bool,
    }
    impl CheckedCopySession for Mock {
        async fn statement(&mut self, sql: &str) -> Result<(), String> {
            self.calls.push(sql.into());
            if sql == "COMMIT" && self.commit_error {
                Err("commit error".into())
            } else {
                Ok(())
            }
        }
        async fn copy_report(
            &mut self,
            _sql: &str,
        ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String> {
            self.calls.push("COPY".into());
            if self.copy_error {
                return Err("COPY failed (query ID q1)".into());
            }
            let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
            if let Some(rows) = self.rows {
                report
                    .files
                    .push(hoppin_snowflake::staged_copy::FileResult {
                        file: "s3://bucket/runs/123/data.csv".into(),
                        status: "LOADED".into(),
                        rows_parsed: rows,
                        rows_loaded: rows,
                        errors_seen: 0,
                        first_error: None,
                    });
            }
            Ok((report, "q1".into()))
        }
    }
    let sql = "COPY INTO T FROM 's3://bucket/runs/123/data.csv' PURGE = FALSE";
    let rt = crate::db_step::runtime().unwrap();
    for (rows, copy_error, expected, success) in [
        (Some(2), false, 2, true),
        (Some(0), false, 2, false),
        (Some(1), false, 2, false),
        (None, false, 2, false),
        (Some(2), true, 2, false),
    ] {
        let mut mock = Mock {
            calls: Vec::new(),
            rows,
            copy_error,
            commit_error: false,
        };
        let result = rt.block_on(checked_snowflake_copy(&mut mock, sql, expected));
        assert_eq!(result.is_ok(), success, "{result:?}");
        assert_eq!(
            mock.calls,
            [
                "BEGIN TRANSACTION",
                "COPY",
                if success { "COMMIT" } else { "ROLLBACK" }
            ]
        );
    }
    let mut mock = Mock {
        calls: Vec::new(),
        rows: Some(2),
        copy_error: false,
        commit_error: true,
    };
    let error = rt
        .block_on(checked_snowflake_copy(&mut mock, sql, 2))
        .unwrap_err();
    assert!(error.contains("outcome may be unknown"), "{error}");
    assert_eq!(mock.calls, ["BEGIN TRANSACTION", "COPY", "COMMIT"]);
}

#[test]
fn checked_copy_rolls_back_missing_query_id_and_reports_rollback_failure() {
    struct Mock {
        calls: Vec<String>,
        rollback_error: bool,
        copy_error: bool,
        id: String,
    }
    impl CheckedCopySession for Mock {
        async fn statement(&mut self, sql: &str) -> Result<(), String> {
            self.calls.push(sql.into());
            if sql == "ROLLBACK" && self.rollback_error {
                Err("rollback unavailable".into())
            } else {
                Ok(())
            }
        }
        async fn copy_report(
            &mut self,
            _: &str,
        ) -> Result<(hoppin_snowflake::staged_copy::CopyReport, String), String> {
            self.calls.push("COPY".into());
            if self.copy_error {
                return Err("copy failed".into());
            }
            let mut report = hoppin_snowflake::staged_copy::CopyReport::default();
            report
                .files
                .push(hoppin_snowflake::staged_copy::FileResult {
                    file: "s3://bucket/data.csv".into(),
                    status: "LOADED".into(),
                    rows_parsed: 1,
                    rows_loaded: 1,
                    errors_seen: 0,
                    first_error: None,
                });
            Ok((report, self.id.clone()))
        }
    }
    let sql = "COPY INTO T FROM 's3://bucket/data.csv' PURGE=FALSE";
    let rt = crate::db_step::runtime().unwrap();
    let mut empty = Mock {
        calls: Vec::new(),
        rollback_error: false,
        copy_error: false,
        id: "".into(),
    };
    let error = rt
        .block_on(checked_snowflake_copy(&mut empty, sql, 1))
        .unwrap_err();
    assert!(error.contains("query ID"), "{error}");
    assert_eq!(empty.calls, ["BEGIN TRANSACTION", "COPY", "ROLLBACK"]);
    let mut zero = Mock {
        calls: Vec::new(),
        rollback_error: false,
        copy_error: false,
        id: "q".into(),
    };
    assert!(
        rt.block_on(checked_snowflake_copy(&mut zero, sql, 0))
            .is_err()
    );
    assert!(zero.calls.is_empty());
    let mut rollback = Mock {
        calls: Vec::new(),
        rollback_error: true,
        copy_error: true,
        id: "q".into(),
    };
    let error = rt
        .block_on(checked_snowflake_copy(&mut rollback, sql, 1))
        .unwrap_err();
    assert!(
        error.contains("copy failed") && error.contains("rollback failed"),
        "{error}"
    );
    assert_eq!(rollback.calls, ["BEGIN TRANSACTION", "COPY", "ROLLBACK"]);
}

#[test]
fn snowflake_script_splits_between_statements_only() {
    let sql = r#"BEGIN TRANSACTION;
 EXECUTE IMMEDIATE $$ BEGIN RETURN 'one;two?'; END; $$;
 SELECT $1, 'escaped\';quote?', ?;
 COMMIT; -- comment only"#;
    let parts = snowflake_statements(sql).unwrap();
    assert_eq!(parts.len(), 4);
    assert_eq!(
        parts[1],
        ("EXECUTE IMMEDIATE $$ BEGIN RETURN 'one;two?'; END; $$", 0)
    );
    assert_eq!(parts[2].1, 1);
    assert_eq!(parts[3], ("COMMIT", 0));
    assert!(snowflake_statements("BEGIN; EXECUTE IMMEDIATE $$ BEGIN RETURN 1;").is_err());
}

#[test]
fn live_snowflake_bound_execute_preserves_input() {
    use hoppin_snowflake::Executor;
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        return;
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
    let table = format!("HOPPIN_SQL_TEST_{:016X}", fastrand::u64(..));
    struct Cleanup {
        config: hoppin_snowflake::SnowflakeConfig,
        table: String,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let rt = crate::db_step::runtime().unwrap();
            rt.block_on(async {
                if let Ok(mut session) = hoppin_snowflake::connect(&self.config).await {
                    let _ = session
                        .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                        .await;
                }
            });
        }
    }
    let _cleanup = Cleanup {
        config: config.clone(),
        table: table.clone(),
    };
    let rt = crate::db_step::runtime().unwrap();
    let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
    rt.block_on(session.execute(&format!("CREATE TABLE {table} (V VARCHAR)")))
        .unwrap();
    let mut query = DbQuery::new(
        "insert",
        DbQueryOptions {
            url: "snowflake://".into(),
            query: format!("INSERT INTO {table}(V) VALUES (?)"),
            params: vec!["value".into()],
            execute: true,
            ..DbQueryOptions::default()
        },
    );
    query
        .output_schema(&Schema::new(vec![Field::new("value", DataType::String)]))
        .unwrap();
    let value = "日本語 ' ); DROP TABLE t; -- ?";
    query
        .apply(Row {
            row: 1,
            values: vec![Value::Text(value.into())],
        })
        .unwrap();
    let rows = rt
        .block_on(session.query_strings(&format!("SELECT V FROM {table}")))
        .unwrap()
        .unwrap();
    assert_eq!(rows, vec![value]);
    let pipeline = format!(
        r#"
format = 1
[[steps]]
name = "input"
type = "data-grid"
columns = ["value"]
rows = [["京都"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
query = "INSERT INTO {table} (V) VALUES (?)"
params = ["value"]
execute = true
"#
    );
    let def = crate::definition::parse(&pipeline).unwrap();
    crate::runner::run(&def, &crate::runner::RunOptions::default()).unwrap();
    let count = rt
        .block_on(session.query_i64(&format!("SELECT COUNT(*) FROM {table} WHERE V = '京都'")))
        .unwrap();
    assert_eq!(count, 1);
    query.o.query = "SELECT $$semi;colon$$".into();
    assert!(
        query
            .apply(Row {
                row: 2,
                values: vec![Value::Null]
            })
            .is_err()
    );
}

#[test]
fn fills_question_marks_outside_quotes() {
    let rt = crate::db_step::runtime().unwrap();
    let db = rt
        .block_on(crate::db_step::connect("sqlite::memory:"))
        .unwrap();
    let mut q = DbQuery::new(
        "q",
        DbQueryOptions {
            url: String::new(),
            query: "SELECT '?' AS a, ? AS b, ? AS c WHERE x = ?".into(),
            params: vec!["b".into(), "c".into(), "d".into()],
            ..Default::default()
        },
    );
    q.db = Some(db);
    assert_eq!(
        q.fill(&[Value::Text("O'Brien".into()), Value::Int(3), Value::Null])
            .unwrap(),
        "SELECT '?' AS a, 'O''Brien' AS b, 3 AS c WHERE x = NULL"
    );
    assert!(q.fill(&[Value::Int(1)]).unwrap_err().contains("more `?`"));
    assert_eq!(
        statement_kind("-- MERGE\n insert into t values (1)"),
        Some(0)
    );
    assert_eq!(
        statement_kind("WITH s AS (SELECT 1) UPDATE t SET a = 1 FROM s"),
        Some(1)
    );
    assert_eq!(statement_kind("merge into t using s on (1=1)"), Some(1));
    assert_eq!(statement_kind("CREATE TABLE t (a int)"), None);
    assert_eq!(
        statements("insert into t values ('a;b', ?);\n delete from t;\n"),
        vec!["insert into t values ('a;b', ?)", "\n delete from t"]
    );
    assert_eq!(
        statements("-- it's; done\nselect 1;/* a;\n\"b */ delete from t"),
        vec!["-- it's; done\nselect 1", "/* a;\n\"b */ delete from t"]
    );
    assert_eq!(statement_kind("/* \"License\" */ insert into t"), Some(0));
}

#[test]
fn only_statements_that_stay_in_a_mysql_transaction_are_allowed() {
    for sql in [
        "INSERT INTO t VALUES (1)",
        "-- note; drop\n update t set a = 'commit'",
        "/* c */ (SELECT 1)",
        "WITH s AS (SELECT 1) SELECT * FROM s",
        "SET @n = 1",
        "replace into t values (1)",
    ] {
        assert_eq!(mysql_commits(sql), None, "{sql}");
    }
    for sql in [
        "CREATE TABLE t (a int)",
        "truncate t",
        "COMMIT",
        "BEGIN",
        "CALL p()",
        "SET autocommit = 1",
        "SET @@autocommit = 1",
        "SET @a = 1, autocommit = 1",
        "/*! COMMIT */",
        "# note\nINSERT INTO t VALUES (1)",
    ] {
        assert!(mysql_commits(sql).is_some(), "{sql}");
    }
}

#[test]
fn the_tables_a_mysql_statement_writes() {
    let t = |d: Option<&str>, n: &str| (d.map(str::to_owned), n.to_owned());
    for (sql, want) in [
        (
            "INSERT INTO t (a, b) VALUES (1, 'into x')",
            vec![t(None, "t")],
        ),
        (
            "insert ignore `my db`.`売上` VALUES (1)",
            vec![t(Some("my db"), "売上")],
        ),
        (
            "REPLACE INTO d.t SELECT * FROM other",
            vec![t(Some("d"), "t")],
        ),
        (
            "UPDATE LOW_PRIORITY t SET a = (SELECT 1 FROM u)",
            vec![t(None, "t")],
        ),
        (
            "UPDATE a, b SET a.x = b.x",
            vec![t(None, "a"), t(None, "b")],
        ),
        (
            "DELETE FROM t WHERE id IN (SELECT id FROM u)",
            vec![t(None, "t")],
        ),
        ("-- delete from x\nSELECT 1", vec![]),
        ("SET @a = 1", vec![]),
    ] {
        assert_eq!(mysql_written(sql), want, "{sql}");
    }
}

#[test]
fn a_views_tables_are_among_its_dotted_names() {
    let got = view_names(
        "select `d`.`v`.`a` AS `a`,'`x`.`y`' AS `b` from `d`.`v` `t` \
         where `t`.`a` in (select `d`.`od``d`.`a` from `d`.`od``d`)",
    );
    for (schema, name) in [("d", "v"), ("d", "od`d")] {
        assert!(got.contains(&(schema.into(), name.into())), "{got:?}");
    }
    assert!(!got.contains(&("x".into(), "y".into())), "{got:?}");
}
