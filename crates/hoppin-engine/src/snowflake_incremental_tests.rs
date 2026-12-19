use super::*;

#[test]
fn snowflake_rejects_invalid_checkpoint_keys_and_numbers() {
    use crate::checkpoint::{Kind, Mark, Point, Saved, Settings};
    let settings = Settings {
        column: "V".into(),
        key: vec!["ID".into()],
        ..Settings::default()
    };
    let mark = Mark {
        column: "V".into(),
        value: "1; DROP TABLE X".into(),
        kind: Kind::Number,
        key: Vec::new(),
    };
    assert!(
        validate_snowflake_checkpoint(&Point::new("input", settings.clone(), Some(mark)))
            .unwrap_err()
            .contains("invalid numeric")
    );
    let mark = Mark {
        column: "V".into(),
        value: "1".into(),
        kind: Kind::Number,
        key: vec![Saved {
            column: "ID".into(),
            value: None,
            kind: Kind::Number,
        }],
    };
    assert!(
        validate_snowflake_checkpoint(&Point::new("input", settings, Some(mark)))
            .unwrap_err()
            .contains("missing or changed keys")
    );
}

#[test]
fn live_snowflake_incremental_checkpoints() {
    use crate::checkpoint::{Point, Settings};
    use hoppin_snowflake::Executor;
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        return;
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
    let table = format!("HOPPIN_CHECKPOINT_TEST_{:016X}", fastrand::u64(..));
    struct Cleanup {
        config: hoppin_snowflake::SnowflakeConfig,
        table: String,
        dir: std::path::PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Ok(rt) = runtime() {
                rt.block_on(async {
                    if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                        let _ = s
                            .execute(&format!("DROP TABLE IF EXISTS {}", self.table))
                            .await;
                    }
                });
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    let dir = std::env::temp_dir().join(format!(
        "hoppin-incremental-{}-{:016X}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir(&dir).unwrap();
    let _cleanup = Cleanup {
        config: config.clone(),
        table: table.clone(),
        dir: dir.clone(),
    };
    let rt = runtime().unwrap();
    let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
    rt.block_on(session.execute(&format!("CREATE TABLE {table} (ID NUMBER(38,0) PRIMARY KEY, TS TIMESTAMP_NTZ(9), LABEL VARCHAR COLLATE 'en-ci')"))).unwrap();
    rt.block_on(session.execute(&format!("INSERT INTO {table} VALUES (99999999999999999999999999999, '2026-12-19 10:00:00.123456789', 'B'), (100000000000000000000000000000, '2026-12-19 10:00:00.123456789', 'a')"))).unwrap();
    let settings = Settings {
        column: "TS".into(),
        ..Settings::default()
    };
    let first = Point::new("input", settings.clone(), None);
    let mut source = open_source("snowflake://", None, Some(&table), Some(first.clone())).unwrap();
    while source.next_item().unwrap().is_some() {}
    let mark = first.next().unwrap();
    assert_eq!(mark.value, "2026-12-19 10:00:00.123456789");
    assert_eq!(
        mark.key[0].value.as_deref(),
        Some("100000000000000000000000000000")
    );
    rt.block_on(session.execute(&format!("INSERT INTO {table} VALUES (200000000000000000000000000000, '2026-12-19 10:00:00.123456789', 'C'), (1, '2026-12-19 10:00:01.123456789', 'D')"))).unwrap();
    let second = Point::new("input", settings, Some(mark));
    let mut source = open_source("snowflake://", None, Some(&table), Some(second.clone())).unwrap();
    let mut count = 0;
    while source.next_item().unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 2);
    assert_eq!(
        second.next().unwrap().value,
        "2026-12-19 10:00:01.123456789"
    );

    let lookback_mark = second.next().unwrap();
    let lookback = Point::new(
        "input",
        Settings {
            column: "TS".into(),
            lookback: Some(crate::checkpoint::Lookback::Seconds(2)),
            ..Settings::default()
        },
        Some(lookback_mark),
    );
    let mut source = open_source("snowflake://", None, Some(&table), Some(lookback)).unwrap();
    let mut rows = 0;
    while source.next_item().unwrap().is_some() {
        rows += 1;
    }
    assert_eq!(rows, 4);
    let dates = Point::new(
        "input",
        Settings {
            column: "D".into(),
            ..Settings::default()
        },
        None,
    );
    let mut source = open_source(
        "snowflake://",
        Some("SELECT TO_DATE('2026-12-19') AS D"),
        None,
        Some(dates.clone()),
    )
    .unwrap();
    while source.next_item().unwrap().is_some() {}
    let date_mark = dates.next().unwrap();
    assert_eq!(date_mark.kind, crate::checkpoint::Kind::Date);
    assert_eq!(date_mark.value, "2026-12-19");
    let text_mark = crate::checkpoint::Mark {
        column: "LABEL".into(),
        value: "B".into(),
        kind: crate::checkpoint::Kind::Text,
        key: vec![crate::checkpoint::Saved {
            column: "ID".into(),
            value: Some("0".into()),
            kind: crate::checkpoint::Kind::Number,
        }],
    };
    let text_point = Point::new(
        "input",
        Settings {
            column: "LABEL".into(),
            key: vec!["ID".into()],
            ..Settings::default()
        },
        Some(text_mark),
    );
    let mut source = open_source("snowflake://", None, Some(&table), Some(text_point)).unwrap();
    let mut labels = Vec::new();
    while let Some(item) = source.next_item().unwrap() {
        if let Item::Row(row) = item {
            labels.push(row.values[2].to_string());
        }
    }
    assert!(
        labels.contains(&"a".to_string()),
        "binary order must include lower-case a after B: {labels:?}"
    );
    let null_key = Point::new(
        "input",
        Settings {
            column: "TS".into(),
            key: vec!["ID".into()],
            ..Settings::default()
        },
        None,
    );
    let mut source = open_source(
        "snowflake://",
        Some("SELECT NULL::NUMBER AS ID, CURRENT_TIMESTAMP()::TIMESTAMP_NTZ AS TS"),
        None,
        Some(null_key),
    )
    .unwrap();
    assert!(
        source
            .next_item()
            .unwrap_err()
            .to_string()
            .contains("key is NULL")
    );
    let unsupported = Point::new(
        "input",
        Settings {
            column: "TS".into(),
            ..Settings::default()
        },
        None,
    );
    assert!(
        matches!(open_source("snowflake://", Some("SELECT CURRENT_TIMESTAMP() AS TS"), None, Some(unsupported)), Err(error) if error.contains("unsupported Snowflake type"))
    );
    let output = dir.join("out.csv");
    let state = dir.join("checkpoint.json");
    let text = format!(
        r#"
format = 1
[[steps]]
name = "input"
type = "db-input"
url = "snowflake://"
table = "{table}"
incremental = "TS"
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
        output.to_string_lossy()
    );
    let def = crate::definition::parse(&text).unwrap();
    let opts = crate::runner::RunOptions {
        state_file: Some(state.clone()),
        ..Default::default()
    };
    crate::runner::run(&def, &opts).unwrap();
    assert!(state.exists());
    rt.block_on(session.execute(&format!(
        "INSERT INTO {table} VALUES (2, '2026-12-19 10:00:02', 'E')"
    )))
    .unwrap();
    crate::runner::run(&def, &opts).unwrap();
    let csv = std::fs::read_to_string(output).unwrap();
    assert!(csv.contains(",E"), "{csv}");
    assert!(!csv.contains(",D"), "{csv}");
    let failed_output = dir.join("kept.csv");
    let failed_state = dir.join("failed.json");
    std::fs::write(&failed_output, "old output").unwrap();
    let bad = format!(
        r#"
format = 1
[[steps]]
name = "input"
type = "db-input"
url = "snowflake://"
query = "SELECT NULL::NUMBER AS ID, CURRENT_TIMESTAMP()::TIMESTAMP_NTZ AS TS"
incremental = "TS"
incremental-key = ["ID"]
[[steps]]
name = "output"
type = "csv-output"
file = {:?}
"#,
        failed_output.to_string_lossy()
    );
    let failed_def = crate::definition::parse(&bad).unwrap();
    let failed_opts = crate::runner::RunOptions {
        state_file: Some(failed_state.clone()),
        ..Default::default()
    };
    assert!(crate::runner::run(&failed_def, &failed_opts).is_err());
    assert!(!failed_state.exists());
    assert_eq!(
        std::fs::read_to_string(failed_output).unwrap(),
        "old output"
    );
}
