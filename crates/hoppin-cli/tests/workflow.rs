//! `hoppin run` with workflow definitions.

mod common;

use common::hoppin;

use std::path::PathBuf;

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

/// Retries, parallel branches and webhook notifications.
#[test]
fn retries_parallel_and_notify() {
    use std::io::{Read, Write};
    let dir = temp("par");
    // A webhook that records one request body.
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let got = std::thread::spawn(move || {
        let (mut s, _) = server.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = s.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(i) = text.find("\r\n\r\n") {
                let len: usize = text
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                if buf.len() >= i + 4 + len {
                    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                        .unwrap();
                    return String::from_utf8_lossy(&buf[i + 4..]).to_string();
                }
            }
        }
    });
    std::fs::write(
        dir.join("wf.toml"),
        format!(
            r#"
name = "並列"
[[actions]]
name = "開始"
type = "log"
text = "start"
parallel = true
[[actions]]
name = "待機A"
type = "wait"
seconds = 1
[[actions]]
name = "待機B"
type = "wait"
seconds = 1
[[actions]]
name = "確認"
type = "file-exists"
file = "none.csv"
retries = 2
[[actions]]
name = "通知"
type = "notify"
url = "http://127.0.0.1:{port}/hook"
text = "確認に失敗しました"
[[hops]]
from = "開始"
to = "待機A"
[[hops]]
from = "開始"
to = "待機B"
[[hops]]
from = "待機B"
to = "確認"
[[hops]]
from = "確認"
to = "通知"
when = "failure"
"#
        ),
    )
    .unwrap();
    let wf = dir.join("wf.toml");
    let started = std::time::Instant::now();
    let (code, out, err) = hoppin(&["run", wf.to_str().unwrap()]);
    let took = started.elapsed().as_secs_f64();
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(took < 1.9, "the waits ran one after the other ({took} s)");
    assert!(err.contains("failed 3 times"), "{err}");
    assert!(
        out.contains("通知 (notify) ok") && out.contains("HTTP 200"),
        "{out}"
    );
    let body = got.join().unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["text"], "確認に失敗しました");
    assert_eq!(v["workflow"], "並列");

    std::fs::write(
        dir.join("bad.toml"),
        "[[actions]]\nname = 'a'\ntype = 'log'\ntext = 'x'\nretires = 2\n",
    )
    .unwrap();
    let (code, _, err) = hoppin(&["run", dir.join("bad.toml").to_str().unwrap()]);
    assert_eq!(code, Some(1));
    assert!(err.contains("did you mean `retries`"), "{err}");
}

/// A pipeline retried until its file arrives (from a parallel branch)
/// loads its rows once; a failing branch fails the workflow (exit 1) after
/// the other branch has finished.
#[test]
fn retry_loads_once_and_parallel_failure() {
    let dir = temp("retry");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/s.csv"), "伝票,金額\nA,100\nB,200\n").unwrap();
    let db = format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display());
    std::fs::write(
        dir.join("load.toml"),
        r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "csv-input"
file = "inbox/s.csv"
[[steps]]
name = "out"
type = "db-output"
url = "${DB}"
table = "sales"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("check.toml"),
        r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "db-input"
url = "${DB}"
table = "sales"
[[steps]]
name = "out"
type = "csv-output"
file = "out/check.csv"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("wf.toml"),
        r#"
[parameters]
DB = ""
[[actions]]
name = "表"
type = "sql"
url = "${DB}"
sql = "CREATE TABLE sales (伝票 TEXT, 金額 INTEGER)"
parallel = true
[[actions]]
name = "取込"
type = "pipeline"
file = "load.toml"
retries = 5
retry-wait = 1
[[actions]]
name = "確認"
type = "pipeline"
file = "check.toml"
[[actions]]
name = "待機"
type = "wait"
seconds = 1
[[actions]]
name = "配置"
type = "copy-files"
files = "src/s.csv"
to = "inbox"
[[hops]]
from = "表"
to = "取込"
[[hops]]
from = "表"
to = "待機"
[[hops]]
from = "取込"
to = "確認"
[[hops]]
from = "待機"
to = "配置"
"#,
    )
    .unwrap();
    let wf = dir.join("wf.toml");
    let (code, out, err) = hoppin(&["run", wf.to_str().unwrap(), "--param", &format!("DB={db}")]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("succeeded on try"), "{out}");
    let check = std::fs::read_to_string(dir.join("out/check.csv")).unwrap();
    assert_eq!(check.lines().count(), 3, "{check}");

    // One branch fails: the workflow fails, after the other branch ran.
    std::fs::write(
        dir.join("par.toml"),
        r#"
[[actions]]
name = "start"
type = "log"
text = "go"
parallel = true
[[actions]]
name = "slow"
type = "wait"
seconds = 1
[[actions]]
name = "after slow"
type = "log"
text = "slow done"
[[actions]]
name = "bad"
type = "fail"
message = "branch failed"
[[hops]]
from = "start"
to = "slow"
[[hops]]
from = "slow"
to = "after slow"
[[hops]]
from = "start"
to = "bad"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", "--json", dir.join("par.toml").to_str().unwrap()]);
    assert_eq!(code, Some(1), "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["status"], "failed");
    let names: Vec<&str> = v["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"after slow") && names.contains(&"bad"),
        "{names:?}"
    );
}

/// File, variable, check, row-count, connection and shell actions.
#[test]
fn file_check_and_shell_actions() {
    let dir = temp("checks");
    let db = format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display());
    let shell = if cfg!(windows) {
        "echo ${件数}> out\\shell.txt"
    } else {
        "X=sh; echo \"${件数}-$X-${X}\" > out/shell.txt"
    };
    std::fs::write(
        dir.join("wf.toml"),
        format!(
            r#"
[parameters]
DB = ""
[[actions]]
name = "値"
type = "set-variables"
values = {{ "件数" = "12", "名前" = "売上" }}
[[actions]]
name = "書く"
type = "write-file"
file = "out/a.txt"
text = "${{名前}}"
[[actions]]
name = "足す"
type = "write-file"
file = "out/a.txt"
text = "!"
append = true
[[actions]]
name = "見本"
type = "write-file"
file = "out/b.txt"
text = "売上!"
[[actions]]
name = "比較"
type = "compare-files"
file = "out/a.txt"
other = "out/b.txt"
[[actions]]
name = "件数確認"
type = "check"
value = "${{件数}}"
is = "greater"
to = "9"
as = "number"
[[actions]]
name = "表"
type = "sql"
url = "${{DB}}"
file = "sql/init.sql"
[[actions]]
name = "行数"
type = "row-count"
url = "${{DB}}"
table = "t"
is = "equal"
to = 2
[[actions]]
name = "接続"
type = "check-db"
url = "${{DB}}"
[[actions]]
name = "コマンド"
type = "shell"
command = '{shell}'
[[actions]]
name = "空"
type = "create-file"
file = "out/empty.txt"
[[hops]]
from = "値"
to = "書く"
[[hops]]
from = "書く"
to = "足す"
[[hops]]
from = "足す"
to = "見本"
[[hops]]
from = "見本"
to = "比較"
[[hops]]
from = "比較"
to = "件数確認"
[[hops]]
from = "件数確認"
to = "表"
[[hops]]
from = "表"
to = "行数"
[[hops]]
from = "行数"
to = "接続"
[[hops]]
from = "接続"
to = "コマンド"
[[hops]]
from = "コマンド"
to = "空"
"#
        ),
    )
    .unwrap();
    // SQL from a file, with ${...} replaced.
    std::fs::create_dir_all(dir.join("sql")).unwrap();
    std::fs::write(
        dir.join("sql/init.sql"),
        "CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1); INSERT INTO t VALUES (${件数})",
    )
    .unwrap();
    let wf = dir.join("wf.toml");
    let (code, out, err) = hoppin(&["run", wf.to_str().unwrap(), "--param", &format!("DB={db}")]);
    assert_eq!(code, Some(0), "{out}{err}");
    let shell_out = std::fs::read_to_string(dir.join("out/shell.txt")).unwrap();
    if cfg!(windows) {
        assert_eq!(shell_out.trim(), "12");
    } else {
        assert_eq!(shell_out, "12-sh-sh\n");
    }
    assert!(dir.join("out/empty.txt").is_file());

    // Each failing check stops with a clear message.
    let one = |body: &str| {
        std::fs::write(
            dir.join("one.toml"),
            format!("[parameters]\nDB = \"\"\n[[actions]]\nname = \"x\"\n{body}"),
        )
        .unwrap();
        let one = dir.join("one.toml");
        hoppin(&["run", one.to_str().unwrap(), "--param", &format!("DB={db}")])
    };
    let (code, out, err) =
        one("type = \"check\"\nvalue = \"10\"\nis = \"less\"\nto = \"9\"\nas = \"number\"");
    assert_eq!(code, Some(1));
    assert!(
        format!("{out}{err}").contains("not true: `10` < `9`"),
        "{out}{err}"
    );
    let (code, out, err) = one(
        "type = \"row-count\"\nurl = \"${DB}\"\nquery = \"SELECT * FROM t WHERE a > 1\"\nis = \"greater\"\nto = 1",
    );
    assert_eq!(code, Some(1));
    assert!(
        format!("{out}{err}").contains("not true: 1 rows > 1"),
        "{out}{err}"
    );
    let (code, out, err) =
        one("type = \"compare-files\"\nfile = \"out/a.txt\"\nother = \"out/shell.txt\"");
    assert_eq!(code, Some(1));
    assert!(format!("{out}{err}").contains("differ"), "{out}{err}");
    let (code, out, err) = one("type = \"shell\"\ncommand = \"exit 3\"");
    assert_eq!(code, Some(1));
    assert!(format!("{out}{err}").contains("exit code 3"), "{out}{err}");
    let (code, out, err) = one("type = \"check\"\nvalue = \"1\"\nis = \"greter\"\nto = \"1\"");
    assert_eq!(code, Some(1));
    assert!(err.contains("did you mean `greater`"), "{out}{err}");
    let (code, out, err) = one("type = \"delete-folder\"\nfolder = \"out\"");
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(!dir.join("out").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pipeline's `set-variables` step gives values to the actions after it.
#[test]
fn pipeline_sets_variables() {
    let dir = temp("setvars");
    std::fs::write(
        dir.join("inbox/売上.csv"),
        "店舗,金額\n東京,100\n大阪,250\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("count.toml"),
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "inbox/売上.csv"
[[steps]]
name = "合計"
type = "group-by"
aggregates = { "合計" = "sum(金額)", "件数" = "count()" }
[[steps]]
name = "変数"
type = "set-variables"
columns = { "合計" = "TOTAL", "件数" = "ROWS" }
defaults = { NONE = "0" }
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("empty.toml"),
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "inbox/売上.csv"
[[steps]]
name = "なし"
type = "filter"
condition = "金額 > 1000"
[[steps]]
name = "変数"
type = "set-variables"
columns = { "店舗" = "STORE" }
defaults = { STORE = "none" }
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("wf.toml"),
        r#"
[[actions]]
name = "数える"
type = "pipeline"
file = "count.toml"
[[actions]]
name = "空"
type = "pipeline"
file = "empty.toml"
[[actions]]
name = "書く"
type = "write-file"
file = "out/total.txt"
text = "${TOTAL}/${ROWS}/${STORE}"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let got = std::fs::read_to_string(dir.join("out/total.txt")).unwrap();
    assert_eq!(got, "350/2/none");

    // More than one row stops the pipeline.
    std::fs::write(
        dir.join("many.toml"),
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "inbox/売上.csv"
[[steps]]
name = "変数"
type = "set-variables"
columns = { "店舗" = "STORE" }
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("many.toml").to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(err.contains("more than one row"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `join`: parallel branches meet, and what follows runs once; a branch
/// that does not reach it makes the join fail.
#[test]
fn join_parallel_branches() {
    let dir = temp("join");
    let wf = |second_when: &str| {
        format!(
            r#"
[[actions]]
name = "start"
type = "log"
text = "start"
parallel = true
[[actions]]
name = "a"
type = "write-file"
file = "a.txt"
text = "a"
[[actions]]
name = "b"
type = "file-exists"
file = "a.txt"
retries = 3
retry-wait = 1
[[actions]]
name = "join"
type = "join"
[[actions]]
name = "after"
type = "write-file"
file = "after.txt"
text = "once"
[[actions]]
name = "failed"
type = "write-file"
file = "failed.txt"
text = "x"
[[hops]]
from = "start"
to = "a"
[[hops]]
from = "start"
to = "b"
[[hops]]
from = "a"
to = "join"
[[hops]]
from = "b"
to = "join"
when = "{second_when}"
[[hops]]
from = "join"
to = "after"
[[hops]]
from = "join"
to = "failed"
when = "failure"
"#
        )
    };
    std::fs::write(dir.join("wf.toml"), wf("success")).unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.matches("after (write-file) ok").count(), 1, "{out}");
    assert!(dir.join("after.txt").exists() && !dir.join("failed.txt").exists());
    // `b` succeeds but only a failure would lead to the join: it fails.
    std::fs::remove_file(dir.join("after.txt")).unwrap();
    std::fs::write(dir.join("wf.toml"), wf("failure")).unwrap();
    let (_, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert!(dir.join("failed.txt").exists(), "{out}{err}");
    assert!(!dir.join("after.txt").exists(), "{out}{err}");
    assert!(err.contains("only 1 of the 2"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `repeat` runs a workflow until an `end-repeat` action in it runs, or
/// until a value it sets is there.
#[test]
fn repeat_until_end_repeat_or_value() {
    let dir = temp("repeat");
    std::fs::write(
        dir.join("child.toml"),
        r#"
[[actions]]
name = "count"
type = "write-file"
file = "runs.txt"
text = "x"
append = true
[[actions]]
name = "done?"
type = "file-exists"
file = "stop.txt"
[[actions]]
name = "end"
type = "end-repeat"
[[actions]]
name = "mark"
type = "create-file"
file = "stop.txt"
[[hops]]
from = "count"
to = "done?"
[[hops]]
from = "done?"
to = "end"
[[hops]]
from = "done?"
to = "mark"
when = "failure"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("setter.toml"),
        r#"
[[actions]]
name = "set"
type = "set-variables"
values = { DONE = "yes" }
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("wf.toml"),
        r#"
[[actions]]
name = "loop"
type = "repeat"
file = "child.toml"
max = 5
[[actions]]
name = "until"
type = "repeat"
file = "setter.toml"
until = "DONE"
until-value = "yes"
[[hops]]
from = "loop"
to = "until"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("loop (repeat) ok") && out.contains("2 runs"),
        "{out}"
    );
    assert!(out.contains("1 runs"), "{out}");
    assert_eq!(std::fs::read_to_string(dir.join("runs.txt")).unwrap(), "xx");
    // Never ending: `max` stops it as a failure.
    std::fs::write(
        dir.join("wf.toml"),
        "[[actions]]\nname = \"loop\"\ntype = \"repeat\"\nfile = \"setter.toml\"\nuntil = \"NEVER\"\nmax = 3\n",
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        format!("{out}{err}").contains("still not done after 3 runs (NEVER was not set)"),
        "{out}{err}"
    );
}

/// `download` saves what a URL answers, with the headers given.
#[test]
fn download_saves_the_answer() {
    use std::io::{BufRead, BufReader, Write};
    let dir = temp("download");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut head = String::new();
        let mut r = BufReader::new(s.try_clone().unwrap());
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            head.push_str(&line);
        }
        let body = if head.to_ascii_lowercase().contains("x-test: yes") {
            "{\"ok\":true}"
        } else {
            "{\"ok\":false}"
        };
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    std::fs::write(
        dir.join("wf.toml"),
        format!(
            "[[actions]]\nname = \"get\"\ntype = \"download\"\nurl = \"http://127.0.0.1:{port}/x\"\nfile = \"out/answer.json\"\nheaders = {{ X-Test = \"yes\" }}\n"
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("wf.toml").to_str().unwrap()]);
    server.join().unwrap();
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/answer.json")).unwrap(),
        "{\"ok\":true}"
    );
}

/// A `shell` action past its `timeout` is stopped with what it started, and
/// the failure hop is followed.
#[test]
fn shell_timeout_stops_the_whole_tree() {
    let dir = temp("shell-timeout");
    // The outer script waits for an inner one, which would write late.txt.
    let (file, outer, inner) = if cfg!(windows) {
        (
            "outer.bat",
            "@echo off\r\necho started\r\ncmd /C inner.bat\r\n",
            "@echo off\r\nping -n 6 127.0.0.1 >nul\r\necho late> late.txt\r\n",
        )
    } else {
        (
            "outer.sh",
            "#!/bin/sh\necho started\nsh inner.bat\necho never\n",
            "sleep 5\necho late > late.txt\n",
        )
    };
    std::fs::write(dir.join(file), outer).unwrap();
    std::fs::write(dir.join("inner.bat"), inner).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(file), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let wf = dir.join("wf.toml");
    std::fs::write(
        &wf,
        format!(
            r#"
[parameters]
LIMIT = "1"
[[actions]]
name = "夜間"
type = "shell"
program = "./{file}"
timeout = "${{LIMIT}}"
[[actions]]
name = "後始末"
type = "write-file"
file = "handled.txt"
text = "ok"
[[hops]]
from = "夜間"
to = "後始末"
when = "failure"
"#
        ),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let (_, out, err) = hoppin(&["run", wf.to_str().unwrap()]);
    let all = format!("{out}{err}");
    assert!(started.elapsed().as_secs() < 5, "{all}");
    assert!(all.contains("did not finish within 1 seconds"), "{all}");
    assert!(all.contains("started"), "{all}");
    assert!(dir.join("handled.txt").is_file(), "{all}");
    std::thread::sleep(std::time::Duration::from_secs(6));
    assert!(!dir.join("late.txt").exists(), "the inner script went on");

    // Within the limit nothing changes.
    let (code, out, err) = hoppin(&["run", wf.to_str().unwrap(), "--param", "LIMIT=60"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(dir.join("late.txt").is_file());

    for bad in ["0", "abc"] {
        let (code, out, err) = hoppin(&[
            "run",
            wf.to_str().unwrap(),
            "--param",
            &format!("LIMIT={bad}"),
        ]);
        let all = format!("{out}{err}");
        assert!(all.contains("whole number of seconds"), "{code:?} {all}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a batch file writes in CP932 is readable in the run's messages.
#[test]
fn shell_output_in_cp932() {
    let dir = temp("shell-cp932");
    // "売上ファイルがありません" in CP932.
    let message: &[u8] = b"\x94\x84\x8f\xe3\x83\x74\x83\x40\x83\x43\x83\x8b\x82\xaa\x82\xa0\x82\xe8\x82\xdc\x82\xb9\x82\xf1\r\n";
    std::fs::write(dir.join("message.txt"), message).unwrap();
    let command = if cfg!(windows) {
        "type message.txt 1>&2 & exit 3"
    } else {
        "cat message.txt >&2; exit 3"
    };
    let wf = dir.join("wf.toml");
    let run = |extra: &str| {
        std::fs::write(
            &wf,
            format!("[[actions]]\nname = \"x\"\ntype = \"shell\"\ncommand = '{command}'\n{extra}"),
        )
        .unwrap();
        let (code, out, err) = hoppin(&["run", wf.to_str().unwrap()]);
        (code, format!("{out}{err}"))
    };
    let (code, all) = run("encoding = \"sjis\"");
    assert_eq!(code, Some(1));
    assert!(
        all.contains("exit code 3") && all.contains("売上ファイルがありません"),
        "{all}"
    );
    // Without `encoding` it depends on the console's code page on Windows.
    if cfg!(not(windows)) {
        let (_, all) = run("");
        assert!(all.contains("売上ファイルがありません"), "{all}");
    }
    let (code, all) = run("encoding = \"sjiss\"");
    assert_eq!(code, Some(1));
    assert!(all.contains("unknown encoding `sjiss`"), "{all}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A site that answers with an error is told to a webhook, with the reason.
#[test]
fn check_site_tells_a_webhook_what_is_wrong() {
    use std::io::{BufRead, BufReader, Read, Write};
    let dir = temp("check-site");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Answers four requests and returns the body posted to /hook.
    let server = std::thread::spawn(move || {
        let mut hook = String::new();
        for _ in 0..4 {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut length) = (String::new(), 0);
            r.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).unwrap();
            let answer = match first.split_whitespace().nth(1).unwrap() {
                "/moved" => "302 Found\r\nLocation: /ok",
                "/down" => "503 Service Unavailable",
                "/hook" => {
                    hook = String::from_utf8(body).unwrap();
                    "200 OK"
                }
                _ => "200 OK",
            };
            write!(
                s,
                "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        }
        hook
    });
    std::fs::write(
        dir.join("wf.toml"),
        format!(
            r#"
[[actions]]
name = "check"
type = "check-site"
urls = ["http://127.0.0.1:{port}/moved", "http://127.0.0.1:{port}/down"]
result-variable = "PROBLEM"

[[actions]]
name = "tell"
type = "notify"
url = "http://127.0.0.1:{port}/hook"
text = "${{PROBLEM}}"

[[hops]]
from = "check"
to = "tell"
when = "failure"
"#
        ),
    )
    .unwrap();
    let (code, out, err) =
        common::hoppin_with_token(&["run", dir.join("wf.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let hook = server.join().unwrap();
    assert!(
        hook.contains(&format!(
            "\"text\":\"http://127.0.0.1:{port}/down: answered HTTP 503\""
        )),
        "{hook}"
    );
}

#[test]
fn check_warns_about_a_failure_the_result_hides() {
    let dir = temp("design");
    std::fs::write(dir.join("load.toml"), PIPELINE).unwrap();
    let wf = dir.join("wf.toml");
    let text = "[[actions]]\nname = \"取込\"\ntype = \"pipeline\"\nfile = \"load.toml\"\n\
                [[actions]]\nname = \"記録\"\ntype = \"log\"\ntext = \"失敗\"\n\
                [[hops]]\nfrom = \"取込\"\nto = \"記録\"\nwhen = \"failure\"\n";
    std::fs::write(&wf, text).unwrap();
    let wf = wf.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--check", wf]);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("warning: `取込`: "), "{out}");
    assert!(out.contains("[failure-ends-ok]"), "{out}");

    let (code, out, err) = hoppin(&["run", "--check", "--json", wf]);
    assert_eq!(code, Some(0), "{err}");
    let j: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(j["ok"], true);
    assert_eq!(j["findings"][0]["code"], "failure-ends-ok");
    assert_eq!(j["findings"][0]["level"], "warning");
    assert_eq!(j["findings"][0]["at"], "取込");
    // What it warns about does happen: the load fails, the run does not.
    let (code, out, err) = hoppin(&["run", wf]);
    assert_eq!(code, Some(0), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strict_check_fails_on_findings_until_accepted() {
    let dir = temp("strict");
    let actions = "[[actions]]\nname = \"ins\"\ntype = \"sql\"\nurl = \"sqlite:x.db\"\n\
                   sql = \"INSERT INTO sales VALUES (1)\"\n\
                   [[actions]]\nname = \"later\"\ntype = \"sql\"\nurl = \"sqlite:x.db\"\n\
                   sql = \"SELECT 1\"\n[[hops]]\nfrom = \"ins\"\nto = \"later\"\n";
    std::fs::write(dir.join("w.toml"), actions).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["run", "w.toml", "--check"])
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    assert_eq!(run(&[]).status.code(), Some(0));
    assert_eq!(run(&["--strict"]).status.code(), Some(0));
    let out = run(&["--strict=notes", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    let answer: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(answer["strict_failed"], true);
    let accepted = format!("accept-findings = [\"rerun-adds-again@ins\"]\n{actions}");
    std::fs::write(dir.join("w.toml"), accepted).unwrap();
    let out = run(&["--strict=notes"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 findings accepted"));
}

#[test]
fn strict_run_refuses_and_approvals_are_updated_in_the_file() {
    let dir = temp("approvals");
    let actions = "[[actions]]\nname = \"mk\"\ntype = \"create-folder\"\nfolder = \"made\"\n\
                   [[actions]]\nname = \"ins\"\ntype = \"sql\"\nurl = \"sqlite:x.db\"\n\
                   sql = \"INSERT INTO sales VALUES (1)\"\n\
                   [[actions]]\nname = \"later\"\ntype = \"sql\"\nurl = \"sqlite:x.db\"\n\
                   sql = \"SELECT 1\"\n[[hops]]\nfrom = \"mk\"\nto = \"ins\"\n\
                   [[hops]]\nfrom = \"ins\"\nto = \"later\"\n";
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["run", "w.toml"])
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    std::fs::write(dir.join("w.toml"), actions).unwrap();
    let out = run(&["--strict=notes"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(!dir.join("made").exists(), "nothing may run");
    let file = format!("# kept\naccept-findings = [\"rerun-adds-again@ins\"] # why\n{actions}");
    std::fs::write(dir.join("w.toml"), &file).unwrap();
    let out = run(&["--check", "--update-approvals"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let after = std::fs::read_to_string(dir.join("w.toml")).unwrap();
    assert!(after.contains("\"rerun-adds-again@ins#"), "{after}");
    let mark = after.split('#').nth(2).unwrap().split('"').next().unwrap();
    assert_eq!(after.replace(&format!("#{mark}"), ""), file);
    // Nothing left to update, and the marked entry accepts.
    let out = run(&["--check", "--update-approvals", "--strict=notes"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(std::fs::read_to_string(dir.join("w.toml")).unwrap(), after);
    // A changed statement is not approved again by the update.
    std::fs::write(
        dir.join("w.toml"),
        after.replace("INTO sales", "INTO other"),
    )
    .unwrap();
    let out = run(&["--check", "--update-approvals", "--strict=notes"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(
        std::fs::read_to_string(dir.join("w.toml"))
            .unwrap()
            .contains(mark)
    );
    assert_eq!(run(&["--update-approvals"]).status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strict_run_refuses_a_formula_that_lost_brackets() {
    let dir = temp("brackets");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/brackets");
    std::fs::copy(fixtures.join("script.hpl"), dir.join("p.hpl")).unwrap();
    std::fs::copy(
        fixtures.join("script-0.8.16.hoppin.toml"),
        dir.join("p.hoppin.toml"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let out = run(&["run", "p.hoppin.toml", "--strict"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("dropped brackets"));
    assert!(!dir.join("out").exists(), "nothing may run");
    // Also through a workflow that runs it.
    std::fs::write(
        dir.join("w.toml"),
        "[[actions]]\nname = \"a\"\ntype = \"pipeline\"\nfile = \"p.hoppin.toml\"\n",
    )
    .unwrap();
    let out = run(&["run", "w.toml", "--strict"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Definitions as 0.8.16 (brackets dropped) and 0.8.19 (kept) wrote them,
/// against what the importer writes now.
#[test]
fn old_conversions_are_told_apart_from_later_ones() {
    let dir = temp("converted");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/brackets");
    for (version, status) in [("0.8.16", 3), ("0.8.19", 0)] {
        std::fs::copy(fixtures.join("script.hpl"), dir.join("p.hpl")).unwrap();
        let converted = fixtures.join(format!("script-{version}.hoppin.toml"));
        std::fs::copy(converted, dir.join("p.hoppin.toml")).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["run", "p.hoppin.toml", "--check", "--strict"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(status), "{version}: {out:?}");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args([
                "hop",
                "import",
                "--diff",
                "p.hpl",
                "-o",
                "p.hoppin.toml",
                "--json",
            ])
            .current_dir(&dir)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert_eq!(
            text.contains("round(数量"),
            status == 3,
            "{version}: {text}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
