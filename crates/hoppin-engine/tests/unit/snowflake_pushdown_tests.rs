use super::*;
use crate::definition::{PipelineDef, parse};
use crate::runner::Endpoint;

fn make_plan(def: &PipelineDef) -> Plan {
    let steps = def
        .order()
        .unwrap()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    Plan {
        how: Vec::new(),
        functions: Vec::new(),
        base_dir: Default::default(),
        steps,
        links: def.links(),
        distribute: vec![],
        inputs: vec![(def.steps[0].name.clone(), Endpoint::Inline)],
        outputs: vec![(def.steps.last().unwrap().name.clone(), Endpoint::Inline)],
        schemas: vec![],
        checkpoints: vec![],
    }
}
fn pipeline(source: &str, target: &str) -> PipelineDef {
    parse(&format!(
        r#"
format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "select"
type = "select"
columns = ["TXT", "ID"]
[[steps]]
name = "rename"
type = "rename"
[steps.columns]
TXT = "NAME"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
"#
    ))
    .unwrap()
}
fn column(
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
fn source_columns() -> Vec<Column> {
    vec![
        column("ID", "NUMBER", Some(38), Some(0), None),
        column("TXT", "TEXT", None, None, Some(200)),
        column("FLAG", "BOOLEAN", None, None, None),
    ]
}
fn target_columns() -> Vec<Column> {
    vec![
        column("NAME", "TEXT", None, None, Some(200)),
        column("ID", "NUMBER", Some(38), Some(0), None),
    ]
}

#[test]
fn selects_renames_and_rejects_unsafe_shapes() {
    let plan = make_plan(&pipeline("SOURCE", "TARGET"));
    assert!(shape(&plan, &RunOptions::default()).is_some());
    let fields = projection(&plan, &source_columns(), &target_columns()).unwrap();
    assert_eq!(
        fields
            .iter()
            .map(|f| (&*f.source.name, &*f.name))
            .collect::<Vec<_>>(),
        [("TXT", "NAME"), ("ID", "ID")]
    );
    let mut different = target_columns();
    different[0].length = Some(199);
    assert!(projection(&plan, &source_columns(), &different).is_none());
    let mut extra = target_columns();
    extra.push(column("DEFAULTED", "TEXT", None, None, Some(5)));
    assert!(projection(&plan, &source_columns(), &extra).is_none());
    let mut unsupported = source_columns();
    unsupported.push(column("V", "VARIANT", None, None, None));
    assert!(projection(&plan, &unsupported, &target_columns()).is_none());
    let mut branching = plan.clone();
    branching.links[0].when = Route::False;
    assert!(shape(&branching, &RunOptions::default()).is_none());
    let opts = RunOptions {
        cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        ))),
        ..RunOptions::default()
    };
    assert!(shape(&plan, &opts).is_none());
    let (kind, cols) = metadata_queries("D.S.a'b").unwrap();
    assert!(kind.contains("TABLE_NAME = 'a''b'"));
    assert!(cols.contains("\"D\".INFORMATION_SCHEMA.COLUMNS"));
    assert!(metadata_queries("D..T").is_none());
}

#[test]
fn live_pushdown_matches_normal_execution_and_rolls_back() {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1")
        || std::env::var("HOPPIN_SNOWFLAKE_PUSHDOWN").as_deref() != Ok("1")
    {
        return;
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
    let prefix = format!("HOPPIN_PUSH_TEST_{:016X}", fastrand::u64(..));
    let source = format!("{prefix}_SRC");
    let fast = format!("{prefix}_FAST");
    let slow = format!("{prefix}_SLOW");
    let failure = format!("{prefix}_FAIL");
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
        tables: vec![source.clone(), fast.clone(), slow.clone(), failure.clone()],
    };
    let rt = crate::db_step::runtime().unwrap();
    let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
    for sql in [
        format!("CREATE TABLE {source} (ID NUMBER(38,0) NOT NULL, TXT VARCHAR(200), FLAG BOOLEAN)"),
        format!("CREATE TABLE {fast} (NAME VARCHAR(200), ID NUMBER(38,0))"),
        format!("CREATE TABLE {slow} (NAME VARCHAR(200), ID NUMBER(38,0))"),
        format!("CREATE TABLE {failure} (NAME VARCHAR(200) NOT NULL, ID NUMBER(38,0))"),
        format!(
            "INSERT INTO {source} VALUES (1,'日本語',TRUE),(2,'',FALSE),(3,NULL,NULL),(12345678901234567890123456789012345678,'中文',TRUE)"
        ),
        format!("INSERT INTO {failure} VALUES ('unchanged',99)"),
    ] {
        rt.block_on(session.execute(&sql)).unwrap();
    }
    let fast_def = pipeline(&source, &fast);
    let p = make_plan(&fast_def);
    let result = try_run(&p, &RunOptions::default())
        .unwrap()
        .expect("eligible pipeline must use pushdown");
    assert_eq!(
        (
            result.report.read,
            result.report.written,
            result.report.rejected
        ),
        (4, 4, 0)
    );
    assert_eq!(
        result
            .steps
            .iter()
            .map(|s| (s.rows_in, s.rows_out))
            .collect::<Vec<_>>(),
        vec![(4, 4); 4]
    );
    let slow_opts = RunOptions {
        cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        ))),
        ..RunOptions::default()
    };
    let baseline = crate::runner::run(&pipeline(&source, &slow), &slow_opts).unwrap();
    assert_eq!(result.report.schema, baseline.report.schema);
    assert_eq!(result.steps, baseline.steps);
    assert_eq!((baseline.report.read, baseline.report.written), (4, 4));
    let equal = format!(
        "SELECT COUNT(*) FROM ((SELECT NAME, ID FROM {fast} MINUS SELECT NAME, ID FROM {slow}) UNION ALL (SELECT NAME, ID FROM {slow} MINUS SELECT NAME, ID FROM {fast}))"
    );
    assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
    rt.block_on(session.execute(&format!("DELETE FROM {fast}")))
        .unwrap();
    let before = EXECUTED.load(std::sync::atomic::Ordering::SeqCst);
    let integrated = crate::runner::run(&fast_def, &RunOptions::default()).unwrap();
    assert_eq!(
        EXECUTED.load(std::sync::atomic::Ordering::SeqCst),
        before + 1
    );
    assert_eq!(integrated.report.schema, baseline.report.schema);
    assert_eq!((integrated.report.read, integrated.report.written), (4, 4));
    assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
    let err = try_run(
        &make_plan(&pipeline(&source, &failure)),
        &RunOptions::default(),
    )
    .unwrap_err();
    assert!(err.contains("target was not changed"), "{err}");
    assert_eq!(
        rt.block_on(session.query_i64(&format!(
            "SELECT COUNT(*) FROM {failure} WHERE NAME='unchanged' AND ID=99"
        )))
        .unwrap(),
        1
    );
    rt.block_on(session.execute(&format!("DELETE FROM {source}")))
        .unwrap();
    let empty = try_run(&p, &RunOptions::default())
        .unwrap()
        .expect("empty source is eligible");
    assert_eq!((empty.report.read, empty.report.written), (0, 0));
    rt.block_on(session.execute(&format!("ALTER TABLE {source} ADD COLUMN EXTRA DATE")))
        .unwrap();
    assert!(try_run(&p, &RunOptions::default()).unwrap().is_none());
}
