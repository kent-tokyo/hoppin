//! Tests of previews, runs, jobs and the run list.

use super::*;
use crate::pipeline::parse_text;

const SRC: &str = r#"
format = 1
name = "振分"

[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "大口"
type = "filter"
condition = "数量 >= 10"

[[steps]]
name = "大口出力"
type = "csv-output"
file = "big.csv"

[[steps]]
name = "小口出力"
type = "csv-output"
file = "small.csv"

[[hops]]
from = "明細"
to = "大口"

[[hops]]
from = "大口"
to = "大口出力"

[[hops]]
from = "大口"
to = "小口出力"
when = "false"
"#;

fn setup() -> (tempfile::TempDir, Pipeline) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("in.csv"),
        "品名,数量\nりんご,12\nみかん,3\nぶどう,20\n",
    )
    .unwrap();
    let a = parse_text(SRC);
    assert_eq!(a.problem, None);
    (dir, a.pipeline.unwrap())
}

#[test]
fn preview_shows_each_way_out_and_writes_nothing() {
    let (dir, p) = setup();
    let a = preview(&p, "大口", &[], dir.path());
    assert_eq!(a.problem, None);
    assert_eq!(a.routes.len(), 2);
    let big = &a.routes[0];
    assert_eq!(big.to.as_deref(), Some("大口出力"));
    assert_eq!(big.when, "rows");
    assert_eq!(big.total, 2);
    assert_eq!(big.columns[0].name, "品名");
    assert_eq!(big.rows[0], ["りんご", "12"]);
    let small = &a.routes[1];
    assert_eq!(small.when, "false");
    assert_eq!(small.rows, [["みかん", "3"]]);
    let counts: Vec<_> = a.counts.iter().map(|c| c.step.as_str()).collect();
    assert_eq!(counts, ["明細", "大口"]);
    assert!(!dir.path().join("big.csv").exists());
    assert!(!dir.path().join("small.csv").exists());

    // An input: its rows; an output: the rows it would write.
    let a = preview(&p, "明細", &[], dir.path());
    assert_eq!(a.routes[0].total, 3);
    let a = preview(&p, "小口出力", &[], dir.path());
    assert_eq!(a.problem, None);
    assert_eq!(a.routes[0].to, None);
    assert_eq!(a.routes[0].rows, [["みかん", "3"]]);
    assert!(!dir.path().join("small.csv").exists());
}

#[test]
fn preview_json_group_output_never_creates_the_target() {
    let (dir, mut pipeline) = setup();
    let output = pipeline
        .steps
        .iter_mut()
        .find(|step| step.name == "小口出力")
        .unwrap();
    output.ty = "json-group-output".into();
    output.fields = vec![
        Field {
            key: "file".into(),
            value: "\"untouched.json\"".into(),
        },
        Field {
            key: "config".into(),
            value: "{ output = \"json\", fields = [] }".into(),
        },
    ];
    let result = preview(&pipeline, "小口出力", &[], dir.path());
    assert_eq!(result.problem, None);
    assert_eq!(result.routes[0].rows, [["みかん", "3"]]);
    assert!(!dir.path().join("untouched.json").exists());
}

#[test]
fn passwords_named_only_in_a_url_can_be_given() {
    // The editor writes `${DB_PASSWORD}` into the URL without declaring
    // DB_PASSWORD; the password typed in the page must still be used.
    let (dir, mut p) = setup();
    p.parameters
        .push(("DB_URL".into(), "postgres://app:${DB_PASSWORD}@db/x".into()));
    p.steps[2].fields[0].value = "\"big_${DB_PASSWORD}.csv\"".into();
    let secrets = [("DB_PASSWORD".to_string(), "pw".to_string())];
    let a = run(&p, &secrets, dir.path());
    assert_eq!(a.problem, None);
    assert!(dir.path().join("big_pw.csv").exists());
    assert_eq!(preview(&p, "大口", &secrets, dir.path()).problem, None);
}

#[test]
fn preview_ignores_problems_after_the_step() {
    let (dir, mut p) = setup();
    p.steps[3].fields.clear(); // 小口出力 without `file`
    assert!(run(&p, &[], dir.path()).problem.is_some());
    let a = preview(&p, "明細", &[], dir.path());
    assert_eq!(a.problem, None);
    // A step with nothing after it still shows its rows.
    p.hops.retain(|h| h.from != "大口");
    let a = preview(&p, "大口", &[], dir.path());
    assert_eq!(a.problem, None);
    assert_eq!(a.routes[0].to, None);
    assert_eq!(a.routes[0].total, 2);
}

#[test]
fn preview_names_the_step_with_the_problem() {
    let (dir, mut p) = setup();
    p.steps[1].fields[0].value = "\"無い列 >= 10\"".into();
    let a = preview(&p, "大口", &[], dir.path());
    let pr = a.problem.unwrap();
    assert_eq!(pr.step.as_deref(), Some("大口"), "{}", pr.message);
}

#[test]
fn runs_export_as_csv_for_a_spreadsheet() {
    let entry = |id: u64, name: &str, state: Option<RunState>, problem: Option<&str>| RunEntry {
        id,
        name: name.into(),
        kind: "pipeline".into(),
        started_at: 1_800_000_000_000,
        again_of: None,
        done: true,
        ok: problem.is_none(),
        millis: 1234,
        read: 10,
        written: 8,
        rejected: 2,
        problem: problem.map(|m| Problem {
            message: m.into(),
            step: None,
            key: None,
            hop: None,
        }),
        steps: 3,
        version: "abc".into(),
        trigger: Some("毎朝".into()),
        started_by: None,
        file: None,
        state,
        output_states: vec![OutputStatus {
            name: "売上".into(),
            state: "written".into(),
        }],
        recovered_by: None,
    };
    let csv = runs_csv(&[
        entry(
            2,
            "月次 \"売上\"",
            Some(RunState::Partial),
            Some("=HYPERLINK(\"x\")"),
        ),
        entry(1, "古い", None, None),
    ]);
    let lines: Vec<&str> = csv.split("\r\n").collect();
    assert!(lines[0].starts_with("\u{feff}id,started,name"));
    assert!(
        lines[1].starts_with("2,")
            && lines[1].contains(
                ",\"月次 \"\"売上\"\"\",pipeline,partial,1.234,10,8,2,\"売上=written\",\"毎朝\","
            ),
        "{}",
        lines[1]
    );
    assert!(
        lines[1].ends_with(",abc,\"'=HYPERLINK(\"\"x\"\")\",\"\""),
        "{}",
        lines[1]
    );
    assert!(lines[2].contains(",ok,"), "{}", lines[2]);
    assert_eq!(lines.len(), 4);
}

async fn sql(url: &str, statements: &[&'static str]) {
    use sqlx::Connection;
    let mut c = sqlx::SqliteConnection::connect(url).await.unwrap();
    for q in statements {
        sqlx::query(*q).execute(&mut c).await.unwrap();
    }
}

async fn wait(id: u64) -> RunAnswer {
    for _ in 0..1000 {
        let st = status(id).await.unwrap();
        if st.done {
            return st.answer.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("run {id} did not end");
}

/// A preview never runs a step that changes a database: a db-query
/// with UPDATE (before the previewed step, or the step itself) is only
/// named, and the table keeps its rows.
#[test]
fn preview_does_not_run_statements_that_change_data() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("a.db").display());
    rt.block_on(sql(
        &url,
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)",
            "INSERT INTO t VALUES (1, 0)",
        ],
    ));
    std::fs::write(dir.path().join("in.csv"), "id\n1\n").unwrap();
    for (query, blocked) in [
        ("UPDATE t SET n = n + 1 WHERE id = ?", true),
        (
            "/* x */ WITH a AS (SELECT 1) DELETE FROM t WHERE id = ?",
            true,
        ),
        ("SELECT n FROM t WHERE id = ?", false),
    ] {
        let src = format!(
            "name = \"更新\"\n\
                 [[steps]]\nname = \"入力\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                 [[steps]]\nname = \"更新\"\ntype = \"db-query\"\nurl = '{url}'\nquery = \"{query}\"\nparams = [\"id\"]\n\
                 [[steps]]\nname = \"後\"\ntype = \"pass\"\n\
                 [[hops]]\nfrom = \"入力\"\nto = \"更新\"\n[[hops]]\nfrom = \"更新\"\nto = \"後\"\n"
        );
        let p = crate::pipeline::parse_text(&src).pipeline.unwrap();
        for step in ["更新", "後"] {
            let a = preview(&p, step, &[], dir.path());
            if blocked {
                assert_eq!(a.blocked.as_deref(), Some("writes"), "{query}");
                let pr = a.problem.unwrap();
                assert_eq!(pr.step.as_deref(), Some("更新"));
            } else {
                assert_eq!(a.blocked, None, "{:?}", a.problem);
                assert_eq!(a.problem, None);
            }
        }
        assert_eq!(preview(&p, "入力", &[], dir.path()).blocked, None);
    }
    let n: (i64, i64) = rt.block_on(async {
        use sqlx::Connection;
        let mut c = sqlx::SqliteConnection::connect(&url).await.unwrap();
        sqlx::query_as("SELECT count(*), sum(n) FROM t")
            .fetch_one(&mut c)
            .await
            .unwrap()
    });
    assert_eq!(n, (1, 0));
}

/// The second database's COMMIT fails (a deferred foreign key) after
/// the first committed: the run is partly written, says which output
/// holds rows, and a later run again that finishes marks it recovered.
#[tokio::test(flavor = "multi_thread")]
async fn partly_written_runs_say_so_and_are_recovered_by_a_rerun() {
    let dir = tempfile::tempdir().unwrap();
    let url_a = format!("sqlite://{}?mode=rwc", dir.path().join("a.db").display());
    let url_b = format!("sqlite://{}?mode=rwc", dir.path().join("b.db").display());
    sql(
        &url_a,
        &["CREATE TABLE a (id INTEGER PRIMARY KEY, shop INTEGER)"],
    )
    .await;
    sql(
        &url_b,
        &[
            "CREATE TABLE shops (id INTEGER PRIMARY KEY)",
            "CREATE TABLE b (id INTEGER PRIMARY KEY, \
                 shop INTEGER REFERENCES shops(id) DEFERRABLE INITIALLY DEFERRED)",
            "INSERT INTO shops VALUES (1)",
        ],
    )
    .await;
    std::fs::write(dir.path().join("in.csv"), "id,shop\n1,1\n2,2\n").unwrap();
    let src = format!(
        "name = \"二つのDB\"\n\
             [[steps]]\nname = \"入力\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
             [[steps]]\nname = \"A\"\ntype = \"db-output\"\nurl = '{url_a}'\ntable = \"a\"\nmode = \"upsert\"\n\
             [[steps]]\nname = \"B\"\ntype = \"db-output\"\nurl = '{url_b}'\ntable = \"b\"\nmode = \"upsert\"\n\
             [[hops]]\nfrom = \"入力\"\nto = \"A\"\n[[hops]]\nfrom = \"入力\"\nto = \"B\"\n"
    );
    let p = crate::pipeline::parse_text(&src).pipeline.unwrap();
    let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
    let a = wait(id).await;
    assert!(a.problem.is_some());
    assert_eq!(a.state, Some(RunState::Partial), "{:?}", a.problem);
    let states: Vec<(&str, &str)> = a
        .output_states
        .iter()
        .map(|o| (o.name.as_str(), o.state.as_str()))
        .collect();
    assert_eq!(states, [("A", "written"), ("B", "rolled-back")]);

    sql(&url_b, &["INSERT INTO shops VALUES (2)"]).await;
    let id2 = again(id, Vec::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    let a2 = wait(id2).await;
    assert_eq!(a2.state, Some(RunState::Ok), "{:?}", a2.problem);
    let runs = history().await.runs;
    let first = runs.iter().find(|e| e.id == id).unwrap();
    assert_eq!(first.state, Some(RunState::Partial));
    assert_eq!(first.recovered_by, Some(id2));
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_before_any_commit_are_rolled_back() {
    let (dir, mut p) = setup();
    p.steps[3].fields.clear(); // 小口出力 without `file`
    let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
    let a = wait(id).await;
    assert_eq!(a.state, Some(RunState::RolledBack));
    assert!(a.output_states.iter().all(|o| o.state == "rolled-back"));
    assert!(!a.output_states.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn step_timing_is_opt_in_and_survives_serialization() {
    let (dir, p) = setup();
    let id = start_profiled(p, Vec::new(), dir.path().to_path_buf(), true).await;
    let answer = wait(id).await;
    assert_eq!(answer.problem, None);
    assert_eq!(answer.counts.len(), 4);
    assert!(answer.counts.iter().all(|c| c.processing_ns.is_some()));
    assert!(answer.counts.iter().any(|c| c.processing_ns.unwrap() > 0));
    let encoded = serde_json::to_string(&answer).unwrap();
    let decoded: RunAnswer = serde_json::from_str(&encoded).unwrap();
    assert_eq!(
        decoded.counts[0].processing_ns,
        answer.counts[0].processing_ns
    );
    // Old run history has no timing field.
    let old = r#"{"step":"old","rows_in":1,"rows_out":1,"skipped":0,"rejected":0,"to_false":0,"to_error":0}"#;
    assert_eq!(
        serde_json::from_str::<Count>(old).unwrap().processing_ns,
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn started_runs_report_counts_then_the_answer() {
    let previous_ok = crate::metrics::completed_ok();
    let (dir, p) = setup();
    let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
    let mut st = status(id).await.unwrap();
    for _ in 0..500 {
        if st.done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        st = status(id).await.unwrap();
    }
    assert!(st.done);
    let a = st.answer.unwrap();
    assert_eq!(a.problem, None);
    assert_eq!(a.written, 3);
    assert!(crate::metrics::completed_ok() > previous_ok);
    assert_eq!(st.counts.len(), 4);
    assert!(status(id + 1000).await.is_none());

    // In the history, and run again.
    let entry = history()
        .await
        .runs
        .into_iter()
        .find(|e| e.id == id)
        .unwrap();
    assert!(entry.done && entry.ok);
    assert_eq!((entry.name.as_str(), entry.written), ("振分", 3));
    let id2 = again(id, Vec::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_ne!(id2, id);
    let mut st = status(id2).await.unwrap();
    for _ in 0..500 {
        if st.done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        st = status(id2).await.unwrap();
    }
    assert!(st.done);
    let e2 = history()
        .await
        .runs
        .into_iter()
        .find(|e| e.id == id2)
        .unwrap();
    assert_eq!(e2.again_of, Some(id));
    assert!(
        again(id + 1000, Vec::new(), dir.path().to_path_buf())
            .await
            .is_none()
    );
}

async fn finished(id: u64) -> RunStatus {
    for _ in 0..1000 {
        let st = status(id).await.unwrap();
        if st.done {
            return st;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("run {id} did not end");
}

#[tokio::test(flavor = "multi_thread")]
async fn workflows_resume_from_the_failed_action() {
    let dir = tempfile::tempdir().unwrap();
    let wf = parse_text(
        r#"
format = 1
name = "月次"

[[actions]]
name = "準備"
type = "log"
text = "開始"

[[actions]]
name = "確認"
type = "file-exists"
file = "入力.csv"

[[actions]]
name = "完了"
type = "log"
text = "終了"

[[hops]]
from = "準備"
to = "確認"

[[hops]]
from = "確認"
to = "完了"
"#,
    )
    .pipeline
    .unwrap();
    let base = dir.path().to_path_buf();
    let id = start(wf.clone(), Vec::new(), base.clone()).await;
    let a = finished(id).await.answer.unwrap();
    assert!(a.problem.is_some());
    std::fs::write(dir.path().join("入力.csv"), "a\n").unwrap();
    let id2 = resume(id, Vec::new(), base.clone()).await.unwrap();
    let a = finished(id2).await.answer.unwrap();
    assert_eq!(a.problem, None);
    let ran: Vec<_> = a.actions.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(ran, ["確認", "完了"]);
    // Nothing failed: nothing to resume.
    let e = resume(id2, Vec::new(), base.clone()).await.unwrap_err();
    assert!(e.contains("no failed action"), "{e}");
    // Pipelines are run again instead.
    let (_d, p) = setup();
    let id3 = start(p, Vec::new(), base.clone()).await;
    finished(id3).await;
    let e = resume(id3, Vec::new(), base).await.unwrap_err();
    assert!(e.contains("run the pipeline again"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_can_be_cancelled_and_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut csv = String::from("番号,金額\n");
    for i in 0..2_000_000 {
        csv.push_str(&format!("{i},{}\n", i % 1000));
    }
    std::fs::write(dir.path().join("in.csv"), csv).unwrap();
    let p = parse_text(
        "[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    )
    .pipeline
    .unwrap();
    let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
    // Once rows flow.
    while status(id).await.unwrap().counts.is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    assert!(cancel(id));
    let a = finished(id).await.answer.unwrap();
    assert!(a.cancelled);
    assert_eq!(a.problem.unwrap().message, runner::CANCELLED);
    assert!(!dir.path().join("out.csv").exists());
    assert!(!cancel(id), "already over");
    assert!(!cancel(id + 1000));
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_rows_can_be_downloaded() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("in.csv"),
        "品名,数量\nりんご,12\nみかん,3.5\nぶどう,x\n",
    )
    .unwrap();
    let p = parse_text(
        "[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n\
             [[steps]]\nname = \"型\"\ntype = \"cast\"\ncolumns = { \"数量\" = \"integer\" }\n\n\
             [[steps]]\nname = \"出力\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    )
    .pipeline
    .unwrap();
    let id = start(p.clone(), Vec::new(), dir.path().to_path_buf()).await;
    let a = finished(id).await.answer.unwrap();
    assert_eq!((a.written, a.rejected), (1, 2));
    assert!(a.rejected_rows);
    let text = std::fs::read_to_string(rejected_file(id).unwrap()).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(text.contains("ぶどう,x"), "{text}");

    // A run without rejected rows has no file.
    std::fs::write(dir.path().join("in.csv"), "品名,数量\nりんご,12\n").unwrap();
    let id = start(p, Vec::new(), dir.path().to_path_buf()).await;
    let a = finished(id).await.answer.unwrap();
    assert!(!a.rejected_rows);
    assert!(!rejected_file(id).unwrap().exists());
}

#[test]
fn workflows_run_their_actions() {
    let (dir, _) = setup();
    std::fs::write(dir.path().join("振分.toml"), SRC).unwrap();
    let src = r#"
format = 1
name = "月次"

[[actions]]
name = "振分"
type = "pipeline"
file = "振分.toml"

[[actions]]
name = "確認"
type = "file-exists"
file = "big.csv"

[[actions]]
name = "無い"
type = "file-exists"
file = "none.csv"

[[hops]]
from = "振分"
to = "確認"

[[hops]]
from = "確認"
to = "無い"
"#;
    let a = parse_text(src);
    assert_eq!(a.problem, None, "{}", a.toml);
    let p = a.pipeline.unwrap();
    assert!(p.is_workflow());
    assert_eq!(p.hops[0].when, "success");
    let c = compose(&p);
    assert_eq!(c.problem, None, "{}", c.toml);
    let r = run(&p, &[], dir.path());
    assert_eq!(r.actions.len(), 3, "{r:?}");
    assert!(r.actions[0].ok && r.actions[1].ok && !r.actions[2].ok);
    let pr = r.problem.unwrap();
    assert_eq!(pr.step.as_deref(), Some("無い"), "{}", pr.message);
    assert_eq!(
        preview(&p, "振分", &[], dir.path()).blocked.as_deref(),
        Some("workflow")
    );
}

#[test]
fn run_writes_the_outputs() {
    let (dir, p) = setup();
    let a = run(&p, &[], dir.path());
    assert_eq!(a.problem, None);
    assert_eq!((a.read, a.written), (3, 3));
    assert_eq!(a.counts.len(), 4);
    let big = std::fs::read_to_string(dir.path().join("big.csv")).unwrap();
    assert_eq!(big.lines().count(), 3);
}
