//! Group pushdown against a scripted session. Compiled as a child of
//! `snowflake_pushdown`, so that it can call the private steps.

use super::*;
use crate::definition::parse;
use crate::runner::Endpoint;
use hoppin_snowflake::exec::ExecError;

/// Answers as a session would, failing the statement that contains `fail`.
#[derive(Default)]
struct Script {
    fail: &'static str,
    counts: Option<String>,
    loaded: i64,
    kind: &'static str,
    metadata: Vec<String>,
    ran: Vec<String>,
}

impl Script {
    fn check(&mut self, sql: &str) -> Result<(), ExecError> {
        self.ran.push(sql.to_string());
        if !self.fail.is_empty() && sql.starts_with(self.fail) {
            return Err(ExecError("boom".into()));
        }
        Ok(())
    }
}

impl Executor for Script {
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
        self.check(sql)
    }
    async fn execute_bound(&mut self, sql: &str, _: Vec<Option<String>>) -> Result<(), ExecError> {
        self.check(sql)
    }
    async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
        self.check(sql)?;
        Ok(self.loaded)
    }
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        self.check(sql)?;
        Ok(if sql.contains("TABLE_TYPE") {
            Some(vec![self.kind.to_string()])
        } else if sql.contains("INFORMATION_SCHEMA") {
            Some(self.metadata.clone())
        } else {
            self.counts.clone().map(|c| vec![c])
        })
    }
}

fn block<T>(f: impl Future<Output = T>) -> T {
    crate::db_step::runtime().unwrap().block_on(f)
}

fn column(name: &str, scale: u8) -> Column {
    Column {
        name: name.into(),
        ty: "NUMBER".into(),
        precision: Some(10),
        scale: Some(scale),
        length: None,
        nullable: "YES".into(),
    }
}

fn run(script: &mut Script) -> Result<Option<RunResult>, String> {
    let def = parse(
        r#"
format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "SRC"
[[steps]]
name = "aggregate"
type = "group-by"
group = ["K"]
[steps.aggregates]
TOTAL = "sum(AMT)"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "DST"
"#,
    )
    .unwrap();
    let plan = Plan {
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
    };
    let shape = shape(&plan, &RunOptions::default()).unwrap();
    let source = [column("K", 0), column("AMT", 2)];
    let target = [column("K", 0), column("TOTAL", 2)];
    let group = group_plan(&plan, &source, &target).unwrap();
    block(run_group(script, &plan, &shape, group, Instant::now()))
}

fn script(fail: &'static str, counts: &str, loaded: i64) -> Script {
    Script {
        fail,
        counts: Some(counts.into()),
        loaded,
        ..Script::default()
    }
}

#[test]
fn groups_are_staged_then_committed() {
    let mut ok = script("", "[2,5]", 2);
    let result = run(&mut ok).unwrap().unwrap();
    assert_eq!((result.report.read, result.report.written), (5, 2));
    assert_eq!(
        result
            .steps
            .iter()
            .map(|s| (s.rows_in, s.rows_out))
            .collect::<Vec<_>>(),
        [(5, 5), (5, 2), (2, 2)]
    );
    assert_eq!(ok.ran.last().unwrap(), "COMMIT");
}

#[test]
fn falls_back_before_touching_the_target() {
    for mut s in [
        script("CREATE TEMPORARY TABLE", "[2,5]", 2),
        script("SELECT TO_JSON", "[2,5]", 2),
        script("", "not json", 2),
        script("", "[1,2000000000]", 1),
    ] {
        assert!(run(&mut s).unwrap().is_none(), "{:?}", s.ran);
        assert!(!s.ran.iter().any(|q| q.starts_with("BEGIN")));
    }
}

#[test]
fn errors_leave_the_target_unchanged() {
    for (fail, loaded, want) in [
        ("INSERT INTO \"HOPPIN_STAGE", 2, "staging failed"),
        ("", 1, "count differed"),
        ("BEGIN", 2, "boom"),
        ("INSERT INTO \"DST\"", 2, "rolled back"),
        ("COMMIT", 2, "commit failed"),
    ] {
        let mut s = script(fail, "[2,5]", loaded);
        let error = run(&mut s).err().unwrap();
        assert!(error.contains(want), "{fail}: {error}");
    }
}

#[test]
fn only_base_tables_with_readable_columns_are_used() {
    let good =
        r#"{"name":"K","type":"NUMBER","precision":10,"scale":0,"length":null,"nullable":"NO"}"#;
    let read = |kind: &'static str, metadata: &[&str]| {
        let mut s = Script {
            kind,
            metadata: metadata.iter().map(|m| m.to_string()).collect(),
            ..Script::default()
        };
        block(columns(&mut s, "DB.S.T")).map(|c| c.len())
    };
    assert_eq!(read("BASE TABLE", &[good]), Some(1));
    assert_eq!(read("VIEW", &[good]), None);
    assert_eq!(read("BASE TABLE", &[]), None);
    assert_eq!(read("BASE TABLE", &["{}"]), None);
}
