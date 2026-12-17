//! `hoppin run` with workflow definitions.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("inbox")).unwrap();
    dir
}

const PIPELINE: &str = r#"
name = "取込"
[parameters]
YM = ""
[[steps]]
name = "in"
type = "csv-input"
file = "inbox/売上_${YM}.csv"
[[steps]]
name = "out"
type = "csv-output"
file = "out/売上_${YM}.csv"
"#;

const WORKFLOW: &str = r#"
name = "月次"
[parameters]
YM = "202611"
[[actions]]
name = "ファイル確認"
type = "file-exists"
file = "inbox/売上_${YM}.csv"
[[actions]]
name = "取込"
type = "pipeline"
file = "load.toml"
[[actions]]
name = "退避"
type = "move-files"
files = "inbox/売上_*.csv"
to = "done"
[[actions]]
name = "ファイルなし"
type = "fail"
message = "売上_${YM}.csv がありません"
[[hops]]
from = "ファイル確認"
to = "取込"
[[hops]]
from = "取込"
to = "退避"
[[hops]]
from = "ファイル確認"
to = "ファイルなし"
when = "failure"
"#;

#[test]
fn runs_actions_along_hops() {
    let dir = temp("run");
    std::fs::write(dir.join("load.toml"), PIPELINE).unwrap();
    std::fs::write(dir.join("monthly.toml"), WORKFLOW).unwrap();
    std::fs::write(dir.join("inbox/売上_202611.csv"), "伝票,金額\nA,100\n").unwrap();
    let wf = dir.join("monthly.toml");
    let wf = wf.to_str().unwrap();

    let (code, out, err) = hoppin(&["run", "--check", wf]);
    assert_eq!(code, Some(0), "{out}{err}");

    let (code, out, err) = hoppin(&["run", wf]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("取込 (pipeline) ok"), "{out}");
    assert!(out.contains("1 rows read, 1 written"), "{out}");
    assert!(out.contains("1 files moved"), "{out}");
    assert!(out.contains("月次: success (3 actions"), "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/売上_202611.csv")).unwrap(),
        "伝票,金額\nA,100\n"
    );
    assert!(dir.join("done/売上_202611.csv").exists());

    // The file is gone now: the failure hop ends the workflow as failed.
    let (code, out, err) = hoppin(&["run", wf]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("売上_202611.csv がありません"), "{err}");
    assert!(out.contains("月次: failed (2 actions"), "{out}");

    // A parameter that the workflow does not have.
    let (code, _, err) = hoppin(&["run", "--param", "MY=1", wf]);
    assert_eq!(code, Some(1));
    assert!(err.contains("did you mean YM"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--env-file`, `${NAME:-default}`, `hoppin vars` and `--json`.
#[test]
fn variables_and_json() {
    let dir = temp("vars");
    std::fs::write(
        dir.join("wf.toml"),
        r#"
name = "変数"
[parameters]
YM = "202611"
OUT = "${BASE:-out}/${YM}"
DB_URL = "postgres://etl:${DB_PASSWORD}@db/dwh"
[[actions]]
name = "表示"
type = "log"
text = "${OUT} ${LABEL}"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("prod.env"),
        "# 本番\nexport YM=202612\nLABEL=\"月次\"\nDB_PASSWORD='s3cret'\n",
    )
    .unwrap();
    let wf = dir.join("wf.toml");
    let wf = wf.to_str().unwrap();
    let env = dir.join("prod.env");
    let env = env.to_str().unwrap();

    // LABEL is undefined without the environment file.
    let (code, out, err) = hoppin(&["vars", wf]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        out.contains("LABEL") && out.contains("(undefined)"),
        "{out}"
    );

    let (code, out, err) = hoppin(&["vars", "--env-file", env, "--param", "YM=202701", wf]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("202701  (--param)"), "{out}");
    assert!(out.contains("out/202701  (default)"), "{out}");
    assert!(out.contains("月次  (environment file)"), "{out}");
    assert!(out.contains("postgres://etl:********@db/dwh"), "{out}");
    assert!(!out.contains("s3cret"), "{out}");

    let (code, out, err) = hoppin(&["run", "--json", "--env-file", env, wf]);
    assert_eq!(code, Some(0), "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["status"], "success");
    assert_eq!(v["actions"][0]["message"], "out/202612 月次");

    let (code, out, _) = hoppin(&["run", "--json", wf]);
    assert_eq!(code, Some(1));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["actions"][0]["ok"], false);
    assert!(
        v["actions"][0]["message"]
            .as_str()
            .unwrap()
            .contains("LABEL"),
        "{v}"
    );

    // An error before anything runs is JSON too.
    let (code, out, _) = hoppin(&["run", "--json", "--param", "YMM=1", wf]);
    assert_eq!(code, Some(1));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(
        v["error"].as_str().unwrap().contains("did you mean YM"),
        "{v}"
    );
}

/// `hoppin run --json` on a pipeline.
#[test]
fn pipeline_json() {
    let dir = temp("pjson");
    std::fs::write(dir.join("load.toml"), PIPELINE).unwrap();
    std::fs::write(
        dir.join("inbox/売上_202611.csv"),
        "伝票,金額\nA,100\nB,200\n",
    )
    .unwrap();
    let p = dir.join("load.toml");
    let (code, out, err) = hoppin(&["run", "--json", "--param", "YM=202611", p.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["kind"], "pipeline");
    assert_eq!(v["rows_read"], 2);
    assert_eq!(v["rows_written"], 2);
    assert_eq!(v["steps"][0]["name"], "in");
}
