use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap()
}
fn save(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn compare_real_pipeline_records_without_running_the_definitions_again() {
    let dir = tempfile::tempdir().unwrap();
    let pipeline = dir.path().join("pipe.toml");
    std::fs::write(
        &pipeline,
        r#"[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["00123"]]

[[steps]]
name = "output"
type = "csv-output"
file = "result.csv"
"#,
    )
    .unwrap();
    let output = run(&["run", "--json", pipeline.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let before = dir.path().join("before.json");
    let after = dir.path().join("after.json");
    let record = json!({"exit_code":output.status.code().unwrap(), "report":report});
    save(&before, &record);
    save(&after, &record);
    // Remove the definition and its output: comparison must only read snapshots.
    std::fs::remove_file(pipeline).unwrap();
    std::fs::remove_file(dir.path().join("result.csv")).unwrap();
    let out = run(&[
        "compare-runs",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["status"],
        "equal"
    );
    let mut changed = record.clone();
    changed["report"]["rows_written"] = json!(2);
    save(&after, &changed);
    let out = run(&[
        "compare-runs",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let body: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        body["differences"]
            .as_array()
            .unwrap()
            .contains(&json!("rows_written"))
    );
    assert!(!dir.path().join("result.csv").exists());
    save(&after, &record["report"]);
    let out = run(&[
        "compare-runs",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stdout).contains("observed_exit_code"));
}

#[test]
fn trace_differences_do_not_print_messages_or_action_names() {
    let dir = tempfile::tempdir().unwrap();
    let before = dir.path().join("a.json");
    let after = dir.path().join("b.json");
    let mut record = json!({"exit_code":0,"report":{"kind":"workflow","ok":true,"status":"success","actions":[{"name":"secret-hook-url","message":"secret-payload","type":"pipeline","ok":true,"depth":0,"missing":false,"data_failure":false,"counts":{"read":2,"output_rows":2,"excluded":0,"rejected":0}}]}});
    save(&before, &record);
    record["report"]["actions"][0]["name"] = json!("other-private-name");
    save(&after, &record);
    let out = run(&[
        "compare-runs",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("actions[0].name"));
    assert!(!text.contains("secret") && !text.contains("other-private-name"));
}

#[test]
fn compare_real_workflow_records_and_utf8_bom() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child.toml");
    let workflow = dir.path().join("flow.toml");
    std::fs::write(
        &child,
        r#"[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["00123"]]

[[steps]]
name = "output"
type = "csv-output"
file = "result.csv"
"#,
    )
    .unwrap();
    std::fs::write(
        &workflow,
        r#"[[actions]]
name = "child"
type = "pipeline"
file = "child.toml"

[[actions]]
name = "done"
type = "write-file"
file = "done.flag"
text = "ok"

[[hops]]
from = "child"
to = "done"
when = "success"
"#,
    )
    .unwrap();
    let output = run(&["run", "--json", workflow.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["kind"], "workflow");
    assert_eq!(report["actions"][0]["counts"]["output_rows"], 1);
    let record = json!({"exit_code":0,"report":report});
    let before = dir.path().join("before.json");
    let after = dir.path().join("after.json");
    save(&before, &record);
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend(serde_json::to_vec(&record).unwrap());
    std::fs::write(&after, bom).unwrap();
    let out = run(&[
        "compare-runs",
        "--json",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}
