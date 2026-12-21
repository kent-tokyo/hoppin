use std::path::{Path, PathBuf};

use hoppin_engine::{runner::RunOptions, workflow};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("hoppin-migration-{:016x}", fastrand::u64(..)));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name))
            .unwrap()
            .replace("\r\n", "\n")
    }

    fn run(&self, source: &str) -> workflow::WorkflowResult {
        let parsed = workflow::parse(source).unwrap();
        let def = workflow::parse(&parsed.to_toml()).unwrap();
        assert_eq!(def, parsed);
        workflow::run(
            &def,
            &RunOptions {
                base_dir: self.0.clone(),
                ..RunOptions::default()
            },
        )
        .unwrap()
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CHILD: &str = r#"
[[steps]]
name = "read"
type = "csv-input"
file = "input.csv"
header = true

[[steps]]
name = "validate"
type = "validate"
rules = [{ column = "code", required = true }]

[[steps]]
name = "business scope"
type = "filter"
condition = "code <> 'outside'"

[[steps]]
name = "prepare"
type = "csv-output"
file = "candidate.csv"
min-rows = 1
quote-all = true
"#;

const WORKFLOW: &str = r#"
[[actions]]
name = "prepare"
type = "pipeline"
file = "child.toml"
fail-on-rejected = true

[[actions]]
name = "update"
type = "write-file"
file = "updated.flag"
text = "ran"

[[hops]]
from = "prepare"
to = "update"
when = "success"
"#;

#[test]
fn incomplete_child_never_publishes_candidate_or_reaches_update() {
    let fixture = Fixture::new();
    fixture.write("child.toml", CHILD);
    let timed_workflow = WORKFLOW.replace(
        "fail-on-rejected = true",
        "fail-on-rejected = true\ntimeout-ms = 10000",
    );
    for input in [
        "code,n\n",
        "code,n\noutside,1\n",
        "code,n\n,1\n",
        "code,n\n00123,1\n,2\n",
    ] {
        fixture.write("input.csv", input);
        fixture.write("candidate.csv", "code,n\nold1,1\nold2,2\n");
        let result = fixture.run(&timed_workflow);
        assert!(!result.ok, "{:?}", result.actions);
        assert_eq!(fixture.read("candidate.csv"), "code,n\nold1,1\nold2,2\n");
        assert!(!fixture.path("updated.flag").exists());
        let counts = result.actions[0].counts.as_ref().unwrap();
        assert_eq!(counts.rejected, u64::from(input.contains("\n,")));
        assert_eq!(counts.excluded, u64::from(input.contains("outside")));
        assert_eq!(counts.output_rows, 0);
    }
    fixture.write("input.csv", "code,n\n00123,12345678901234567\noutside,2\n");
    let result = fixture.run(WORKFLOW);
    assert!(result.ok, "{:?}", result.actions);
    assert_eq!(result.actions[0].counts.as_ref().unwrap().excluded, 1);
    assert_eq!(
        fixture.read("candidate.csv"),
        "\"code\",\"n\"\n\"00123\",\"12345678901234567\"\n"
    );
    assert!(fixture.path("updated.flag").exists());
}

#[test]
fn successful_child_exposes_committed_output_count() {
    let fixture = Fixture::new();
    fixture.write(
        "child.toml",
        r#"
[[steps]]
name = "source"
type = "data-grid"
columns = ["value"]
rows = [["999"]]
[[steps]]
name = "variables"
type = "set-variables"
columns = { value = "COUNT" }
[[steps]]
name = "output"
type = "csv-output"
file = "candidate.csv"
min-rows = 1
"#,
    );
    let source = WORKFLOW
        .replace(
            "fail-on-rejected = true",
            "fail-on-rejected = true\noutput-count-variable = \"COUNT\"",
        )
        .replace("text = \"ran\"", "text = \"${COUNT}\"");
    let result = fixture.run(&source);
    assert!(result.ok, "{:?}", result.actions);
    assert_eq!(fixture.read("updated.flag"), "1");
    assert_eq!(result.actions[0].counts.as_ref().unwrap().output_rows, 1);
}

#[test]
fn failure_hops_and_independent_work_do_not_erase_failure() {
    let fixture = Fixture::new();
    let result = fixture.run(
        r#"
keep-failures = true
[[actions]]
name = "A"
type = "check"
value = "0"
is = "equal"
to = "1"
[[actions]]
name = "B"
type = "log"
text = "B"
[[actions]]
name = "C"
type = "log"
text = "C"
[[actions]]
name = "notify"
type = "log"
text = "failed"
[[actions]]
name = "dependent"
type = "log"
text = "unexpected"
[[hops]]
from = "A"
to = "dependent"
when = "success"
[[hops]]
from = "A"
to = "notify"
when = "failure"
"#,
    );
    assert!(!result.run_id.is_empty());
    assert!(!result.ok);
    assert_eq!(
        result
            .actions
            .iter()
            .map(|r| (r.name.as_str(), r.ok))
            .collect::<Vec<_>>(),
        [("A", false), ("notify", true), ("B", true), ("C", true)]
    );
}

#[test]
fn missing_glob_is_distinct_from_empty_and_missing_folder() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.path("inbox")).unwrap();
    let workflow = r#"
[[actions]]
name = "wait"
type = "file-exists"
file = "inbox/売上_*.csv"
allow-missing = true
nonempty = true
[[actions]]
name = "load"
type = "log"
text = "read"
[[actions]]
name = "skip"
type = "log"
text = "not arrived"
[[hops]]
from = "wait"
to = "load"
when = "success"
[[hops]]
from = "wait"
to = "skip"
when = "missing"
"#;
    let missing = fixture.run(workflow);
    assert!(missing.ok && missing.actions[0].missing);
    assert_eq!(missing.actions[1].name, "skip");
    fixture.write("inbox/売上_001.csv", "");
    let empty = fixture.run(workflow);
    assert!(!empty.ok && !empty.actions[0].missing);
    assert_eq!(empty.actions.len(), 1);
    fixture.write("inbox/売上_001.csv", "a\n1\n");
    let ready = fixture.run(workflow);
    assert_eq!(ready.actions[1].name, "load");
    let folder = fixture.run(&workflow.replace("inbox/", "unavailable/"));
    assert!(!folder.ok && !folder.actions[0].missing);
}

#[test]
fn retained_staged_failure_survives_successful_failure_branch_and_other_roots() {
    let fixture = Fixture::new();
    let workflow = r#"
[[actions]]
name = "replace"
type = "snowflake-replace-staged"
file = "missing-manifest.toml"
retain-failure = true
[[actions]]
name = "notification"
type = "log"
text = "notified"
[[actions]]
name = "independent"
type = "log"
text = "ran"
[[hops]]
from = "replace"
to = "notification"
when = "failure"
"#;
    let result = fixture.run(workflow);
    assert!(!result.ok, "{:?}", result.actions);
    assert!(
        result
            .actions
            .iter()
            .any(|action| action.name == "notification" && action.ok)
    );
    assert!(
        result
            .actions
            .iter()
            .any(|action| action.name == "independent" && action.ok)
    );
    let legacy = fixture.run(&workflow.replace("retain-failure = true", ""));
    assert!(legacy.ok, "legacy behavior should stay opt-in");
}

#[test]
fn checked_notification_validates_one_body_and_connection_order() {
    use hoppin_engine::definition::{self, StepKind};
    let input = r#"
[[steps]]
name = "post"
type = "http"
url = "${HOOK_URL}"
method = "POST"
body-column = "payload"
no-retry = true
hide-endpoint = true
[[steps]]
name = "source"
type = "data-grid"
columns = ["payload"]
rows = [["body"]]
[[hops]]
from = "source"
to = "post"
"#;
    let mut pipeline = definition::parse(input).unwrap();
    workflow::protect_notification_pipeline(&mut pipeline).unwrap();
    assert!(
        matches!(&pipeline.steps[0].kind, StepKind::Http(options) if options.fail_on_error && options.require_body)
    );
    for invalid in [
        input.replace("rows = [[\"body\"]]", "rows = [[\"\"]]"),
        input.replace("rows = [[\"body\"]]", "rows = [[\"a\"], [\"b\"]]"),
        input.replace("method = \"POST\"", "method = \"GET\""),
        input.replace("no-retry = true", "no-retry = false"),
        input.replace("hide-endpoint = true", "hide-endpoint = false"),
        input
            .replace("from = \"source\"", "from = \"post\"")
            .replace("to = \"post\"", "to = \"source\""),
    ] {
        let parsed = definition::parse(&invalid);
        if let Ok(mut parsed) = parsed {
            assert!(workflow::protect_notification_pipeline(&mut parsed).is_err());
        }
    }
    let detached = r#"[[actions]]
name = "notify"
type = "pipeline"
file = "child.toml"
fallback-check = "notification"
wait = false
"#;
    assert!(workflow::parse(detached).unwrap_err().contains("must wait"));
    assert!(
        workflow::parse(&detached.replace("wait = false", "retries = 1"))
            .unwrap_err()
            .contains("without retries")
    );
}

#[test]
fn sql_allowlist_preserves_other_placeholders_and_quoted_semicolons() {
    let definition = workflow::parse(
        r#"
[parameters]
YYYYMM = "202612"
[[actions]]
name = "script"
type = "sql"
url = "snowflake://"
variables = ["YYYYMM"]
sql = """
EXECUTE IMMEDIATE $$
BEGIN
  RETURN '${YYYYMM}; $1; ${other}';
END;
$$
"""
"#,
    )
    .unwrap();
    let saved = definition.to_toml();
    assert_eq!(workflow::parse(&saved).unwrap(), definition);
}

#[test]
fn zoned_timestamp_and_null_token_round_trip() {
    let fixture = Fixture::new();
    fixture.write("data.csv", "code,note,nullvalue,empty\n00123,NULL,\\N,\n");
    let def = hoppin_engine::definition::parse(r#"
[[steps]]
name = "input"
type = "csv-input"
file = "data.csv"
header = true
null-values = ['\N']
[[steps]]
name = "order"
type = "select"
columns = ["note", "code"]
keep-unspecified = true
[[steps]]
name = "clock"
type = "calc"
columns = { tokyo = "format_date(zoned_time('Asia/Tokyo', '2026-12-21T00:15:07.012Z'), 'yyyy/MM/dd HH:mm:ss.SSS')", shanghai = "format_date(zoned_time('Asia/Shanghai', '2026-12-21T00:15:07.012Z'), 'yyyy/MM/dd HH:mm:ss.SSS')" }
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
null-token = '\N'
quote-all = true
"#).unwrap();
    let opts = RunOptions {
        base_dir: Path::new(&fixture.0).to_owned(),
        ..RunOptions::default()
    };
    let result = hoppin_engine::runner::run(&def, &opts).unwrap();
    assert_eq!(result.report.written, 1);
    assert_eq!(
        fixture.read("out.csv"),
        "\"note\",\"code\",\"nullvalue\",\"empty\",\"tokyo\",\"shanghai\"\n\"NULL\",\"00123\",\"\\N\",\"\",\"2026/12/21 09:15:07.012\",\"2026/12/21 08:15:07.012\"\n"
    );
}

#[test]
fn zero_and_rejected_replacement_leave_the_existing_database_rows() {
    use hoppin_engine::{definition, runner};

    let fixture = Fixture::new();
    let url = format!("sqlite://{}?mode=rwc", fixture.path("test.db").display());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut db = hoppin_db::Db::connect(&url).await.unwrap();
        db.execute("CREATE TABLE sales (code TEXT)").await.unwrap();
        db.execute("INSERT INTO sales VALUES ('old1'), ('old2')")
            .await
            .unwrap();
    });
    let def = definition::parse(
        r#"
[parameters]
DB = ""
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
[[steps]]
name = "validate"
type = "validate"
rules = [{ column = "code", required = true }]
[[steps]]
name = "replace"
type = "db-output"
url = "${DB}"
table = "sales"
truncate = true
min-rows = 1
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: fixture.0.clone(),
        params: vec![("DB".into(), url.clone())],
        fail_on_rejected: true,
        ..RunOptions::default()
    };
    for input in ["code,other\n", "code,other\n00123,ok\n,bad\n"] {
        fixture.write("input.csv", input);
        // Select only the target column, after validation.
        let mut test_def = def.clone();
        test_def.steps.insert(
            2,
            definition::StepDef {
                name: "select code".into(),
                kind: definition::StepKind::Select {
                    columns: vec!["code".into()],
                    keep_unspecified: false,
                },
                note: None,
            },
        );
        assert!(runner::run(&test_def, &opts).is_err());
        let rows = runtime.block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.query_text("SELECT code FROM sales ORDER BY code")
                .await
                .unwrap()
        });
        assert_eq!(
            rows,
            vec![vec![Some("old1".into())], vec![Some("old2".into())]]
        );
    }
}

#[test]
fn fallback_is_reserved_for_invalid_prepared_data() {
    let fixture = Fixture::new();
    fixture.write("child.toml", CHILD);
    let flow = WORKFLOW.replace("when = \"success\"", "when = \"data-failure\"");
    let missing_input = fixture.run(&flow);
    assert!(!missing_input.ok && !missing_input.actions[0].data_failure);
    assert!(!fixture.path("updated.flag").exists());
    fixture.write("input.csv", "code,n\n");
    let empty_output = fixture.run(&flow);
    assert!(empty_output.ok && empty_output.actions[0].data_failure);
    assert!(fixture.path("updated.flag").exists());
}

#[test]
fn csv_footer_and_trailer_never_override_minimum_row_protection() {
    let fixture = Fixture::new();
    fixture.write("input.csv", "code\n");
    fixture.write("candidate.csv", "old\n");
    let source = r#"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
[[steps]]
name = "output"
type = "csv-output"
file = "candidate.csv"
min-rows = 1
footer = true
ending-line = "end"
"#;
    let definition = hoppin_engine::definition::parse(source).unwrap();
    let result = hoppin_engine::runner::run(
        &definition,
        &RunOptions {
            base_dir: fixture.0.clone(),
            ..Default::default()
        },
    );
    assert!(result.is_err(), "{result:?}");
    assert_eq!(fixture.read("candidate.csv"), "old\n");
}

#[test]
fn output_trim_empty_field_does_not_replace_previous_output_in_strict_mode() {
    let fixture = Fixture::new();
    fixture.write("candidate.csv", "old\n");
    let source = r#"
fail-on-rejected = true
[[steps]]
name = "input"
type = "data-grid"
columns = ["code"]
rows = [["   "]]
[[steps]]
name = "output"
type = "csv-output"
file = "candidate.csv"
trim-columns = { code = "both" }
"#;
    let definition = hoppin_engine::definition::parse(source).unwrap();
    let result = hoppin_engine::runner::run(
        &definition,
        &RunOptions {
            base_dir: fixture.0.clone(),
            ..Default::default()
        },
    );
    assert!(result.is_err(), "{result:?}");
    assert_eq!(fixture.read("candidate.csv"), "old\n");
}

#[test]
fn unencodable_csv_trailer_preserves_existing_output() {
    let fixture = Fixture::new();
    fixture.write("candidate.csv", "old\n");
    let source = r#"
[[steps]]
name = "input"
type = "data-grid"
columns = ["code"]
rows = [["123"]]
[[steps]]
name = "output"
type = "csv-output"
file = "candidate.csv"
encoding = "Windows-31J"
ending-line = "🍣"
"#;
    let definition = hoppin_engine::definition::parse(source).unwrap();
    let result = hoppin_engine::runner::run(
        &definition,
        &RunOptions {
            base_dir: fixture.0.clone(),
            ..Default::default()
        },
    );
    assert!(result.is_err(), "{result:?}");
    assert_eq!(fixture.read("candidate.csv"), "old\n");
}
