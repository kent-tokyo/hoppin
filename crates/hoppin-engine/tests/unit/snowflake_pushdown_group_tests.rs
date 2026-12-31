use super::*;
use crate::definition::{PipelineDef, parse};
use crate::runner::Endpoint;

fn pipeline(source: &str, target: &str, group: bool) -> PipelineDef {
    let keys = if group { "group = [\"K\"]\n" } else { "" };
    parse(&format!(
        r#"
format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "aggregate"
type = "group-by"
{keys}
[steps.aggregates]
ROW_COUNT = "count()"
NONNULL = "count(TXT)"
DISTINCT_AMT = "count_distinct(AMT)"
TOTAL = "sum(AMT)"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
"#
    ))
    .unwrap()
}
fn plan(def: &PipelineDef) -> Plan {
    Plan {
        how: Vec::new(),
        functions: Vec::new(),
        base_dir: Default::default(),
        steps: def.order().unwrap().into_iter().cloned().collect(),
        links: def.links(),
        distribute: vec![],
        inputs: vec![("read".into(), Endpoint::Inline)],
        outputs: vec![("write".into(), Endpoint::Inline)],
        schemas: vec![],
        checkpoints: vec![],
    }
}
fn col(
    name: &str,
    ty: &str,
    precision: Option<u8>,
    scale: Option<u8>,
    length: Option<u64>,
) -> Column {
    Column {
        name: name.into(),
        ty: ty.into(),
        precision,
        scale,
        length,
        nullable: "YES".into(),
    }
}
fn source() -> Vec<Column> {
    vec![
        col("K", "NUMBER", Some(10), Some(0), None),
        col("AMT", "NUMBER", Some(18), Some(2), None),
        col("TXT", "TEXT", None, None, Some(200)),
    ]
}
fn target() -> Vec<Column> {
    vec![
        col("K", "NUMBER", Some(10), Some(0), None),
        col("ROW_COUNT", "NUMBER", Some(38), Some(0), None),
        col("NONNULL", "NUMBER", Some(38), Some(0), None),
        col("DISTINCT_AMT", "NUMBER", Some(38), Some(0), None),
        col("TOTAL", "NUMBER", Some(38), Some(2), None),
    ]
}

#[test]
fn planner_limits_group_and_aggregate_semantics() {
    let p = plan(&pipeline("SRC", "DST", true));
    assert!(shape(&p, &RunOptions::default()).is_some());
    let g = group_plan(&p, &source(), &target()).unwrap();
    assert!(g.has_sum);
    assert_eq!(g.group_by, ["\"K\""]);
    assert!(g.selects.iter().any(|s| s == "SUM(\"AMT\") AS \"TOTAL\""));
    let mut ignored = p.clone();
    if let StepKind::GroupBy { ignore_field, .. } = &mut ignored.steps[1].kind {
        *ignore_field = Some("SKIP".into());
    } else {
        panic!("expected group-by");
    }
    assert!(group_plan(&ignored, &source(), &target()).is_none());
    let mut text_key = source();
    text_key[0] = col("K", "TEXT", None, None, Some(10));
    assert!(group_plan(&p, &text_key, &target()).is_none());
    let mut wide_sum = source();
    wide_sum[1].precision = Some(19);
    assert!(group_plan(&p, &wide_sum, &target()).is_none());
    let mut wrong_scale = target();
    wrong_scale.last_mut().unwrap().scale = Some(3);
    assert!(group_plan(&p, &source(), &wrong_scale).is_none());
    let mut extra = target();
    extra.push(col("EXTRA", "BOOLEAN", None, None, None));
    assert!(group_plan(&p, &source(), &extra).is_none());
    let mut unsupported = p.clone();
    if let StepKind::GroupBy { aggregates, .. } = &mut unsupported.steps[1].kind {
        aggregates[0].1 = "avg(AMT)".into();
    } else {
        panic!("expected group-by");
    }
    assert!(group_plan(&unsupported, &source(), &target()).is_none());
}

#[test]
fn live_grouping_matches_local_results_and_counts() {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1")
        || std::env::var("HOPPIN_SNOWFLAKE_PUSHDOWN").as_deref() != Ok("1")
        || std::env::var("HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN").as_deref() != Ok("1")
    {
        return;
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
    let prefix = format!("HOPPIN_GROUP_TEST_{:016X}", fastrand::u64(..));
    let source = format!("{prefix}_SRC");
    let fast = format!("{prefix}_FAST");
    let slow = format!("{prefix}_SLOW");
    let fast_empty = format!("{prefix}_EF");
    let slow_empty = format!("{prefix}_ES");
    let failed = format!("{prefix}_FAIL");
    struct Cleanup {
        config: hoppin_snowflake::SnowflakeConfig,
        tables: Vec<String>,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Ok(rt) = crate::db_step::runtime() {
                rt.block_on(async {
                    if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                        for table in &self.tables {
                            let _ = s
                                .execute(&format!("DROP TABLE IF EXISTS {}", quote_name(table)))
                                .await;
                        }
                    }
                });
            }
        }
    }
    let _cleanup = Cleanup {
        config: config.clone(),
        tables: vec![
            source.clone(),
            fast.clone(),
            slow.clone(),
            fast_empty.clone(),
            slow_empty.clone(),
            failed.clone(),
        ],
    };
    let rt = crate::db_step::runtime().unwrap();
    let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
    let grouped = "K NUMBER(10,0), ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2)";
    let ungrouped = "ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2)";
    for sql in [
        format!("CREATE TABLE {source} (K NUMBER(10,0), AMT NUMBER(18,2), TXT VARCHAR(200))"),
        format!("CREATE TABLE {fast} ({grouped})"),
        format!("CREATE TABLE {slow} ({grouped})"),
        format!("CREATE TABLE {fast_empty} ({ungrouped})"),
        format!("CREATE TABLE {slow_empty} ({ungrouped})"),
        format!(
            "CREATE TABLE {failed} (K NUMBER(10,0), ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2) NOT NULL)"
        ),
        format!(
            "INSERT INTO {source} VALUES (1,12.30,'日本語'),(1,-2.20,''),(1,12.30,NULL),(2,NULL,NULL),(2,NULL,''),(NULL,7.10,'中文'),(NULL,7.10,'한글')"
        ),
        format!("INSERT INTO {failed} VALUES (99,99,99,99,99.00)"),
    ] {
        rt.block_on(session.execute(&sql)).unwrap();
    }
    let fast_def = pipeline(&source, &fast, true);
    let fast_result = try_run(&plan(&fast_def), &RunOptions::default())
        .unwrap()
        .expect("group should be pushed down");
    let local_opts = RunOptions {
        cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        ))),
        ..RunOptions::default()
    };
    let local = crate::runner::run(&pipeline(&source, &slow, true), &local_opts).unwrap();
    assert_eq!(fast_result.report.schema, local.report.schema);
    assert_eq!(fast_result.steps, local.steps);
    assert_eq!(
        (fast_result.report.read, fast_result.report.written),
        (7, 3)
    );
    let equal = format!(
        "SELECT COUNT(*) FROM ((SELECT * FROM {fast} MINUS SELECT * FROM {slow}) UNION ALL (SELECT * FROM {slow} MINUS SELECT * FROM {fast}))"
    );
    assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
    let error = try_run(
        &plan(&pipeline(&source, &failed, true)),
        &RunOptions::default(),
    )
    .unwrap_err();
    assert!(error.contains("target was not changed"), "{error}");
    assert_eq!(
        rt.block_on(session.query_i64(&format!(
            "SELECT COUNT(*) FROM {failed} WHERE K=99 AND TOTAL=99"
        )))
        .unwrap(),
        1
    );
    rt.block_on(session.execute(&format!("DELETE FROM {source}")))
        .unwrap();
    rt.block_on(session.execute(&format!("DELETE FROM {fast}")))
        .unwrap();
    let empty_groups = try_run(
        &plan(&pipeline(&source, &fast, true)),
        &RunOptions::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        (empty_groups.report.read, empty_groups.report.written),
        (0, 0)
    );
    let empty = try_run(
        &plan(&pipeline(&source, &fast_empty, false)),
        &RunOptions::default(),
    )
    .unwrap()
    .unwrap();
    let local_empty =
        crate::runner::run(&pipeline(&source, &slow_empty, false), &local_opts).unwrap();
    assert_eq!((empty.report.read, empty.report.written), (0, 1));
    assert_eq!(empty.report.schema, local_empty.report.schema);
    assert_eq!(empty.steps, local_empty.steps);
    let equal_empty = format!(
        "SELECT COUNT(*) FROM ((SELECT * FROM {fast_empty} MINUS SELECT * FROM {slow_empty}) UNION ALL (SELECT * FROM {slow_empty} MINUS SELECT * FROM {fast_empty}))"
    );
    assert_eq!(rt.block_on(session.query_i64(&equal_empty)).unwrap(), 0);
}
