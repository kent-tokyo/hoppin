//! `db-input` with `incremental`: checkpoints across runs.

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

fn sql(url: &str, statements: &[&str]) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            for s in statements {
                db.execute(s).await.unwrap();
            }
        });
}

/// Remove only this test job's ledger records after its destination is verified.
fn cleanup_atomic_job(url: &str, job: &str) {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    sql(
        url,
        &[&format!(
            "DELETE FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{digest}:%'"
        )],
    );
}

#[test]
fn recoverable_run_can_resume_without_input_file() {
    let dir = std::env::temp_dir().join(format!("hoppin-cli-recovery-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(
        &url,
        &["CREATE TABLE a (id INTEGER)", "CREATE TABLE b (id INTEGER)"],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\n2\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "recovery"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "a"
type = "db-output"
url = '{url}'
table = "a"
[[steps]]
name = "b"
type = "db-output"
url = '{url}'
table = "b"
[[hops]]
from = "input"
to = "a"
[[hops]]
from = "input"
to = "b"
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("a={url}"),
        "--connection",
        &format!("b={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT (SELECT COUNT(*) FROM a) AS a, (SELECT COUNT(*) FROM b) AS b",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "2,2"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recoverable_run_preserves_reject_report_on_resume() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-cli-reject-recovery-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(&url, &["CREATE TABLE result (id INTEGER PRIMARY KEY)"]);
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject recovery"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "select"
type = "select"
columns = ["id"]
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = "result"
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let rejects = std::fs::read_to_string(run_dir.join("rejects.csv")).unwrap();
    assert!(rejects.contains("bad"), "{rejects}");
    let journal = std::fs::read_to_string(run_dir.join("rejects.jsonl")).unwrap();
    let record: serde_json::Value = serde_json::from_str(journal.lines().next().unwrap()).unwrap();
    assert_eq!(record["id"], 1);
    assert_eq!(record["step"], "cast");
    assert_eq!(record["schema"]["fields"][0]["name"], "id");
    assert!(record["row"].as_str().is_some_and(|row| !row.is_empty()));
    let (code, listed, err) = hoppin(&[
        "rejects",
        "list",
        "--run",
        run_dir.to_str().unwrap(),
        "--step",
        "cast",
        "--status",
        "unresolved",
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{listed}{err}");
    assert!(listed.contains("\"id\":1"), "{listed}");
    let corrections = dir.join("corrections.json");
    std::fs::write(&corrections, r#"[{"id":1,"set":{"id":"23"}}]"#).unwrap();
    let (code, out, err) = hoppin(&[
        "rejects",
        "replay-batch",
        "--run",
        run_dir.to_str().unwrap(),
        "--pipeline",
        def.to_str().unwrap(),
        "--corrections",
        corrections.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("passes validation"), "{out}");
    let rejected = hoppin_engine::recovery::read_rejected_entry(&run_dir, 1).unwrap();
    assert_eq!(rejected.step, "cast");
    let mut corrected = rejected.row.clone().unwrap();
    assert_eq!(corrected.values[0].to_string(), "bad");
    let original = hoppin_engine::definition::read(&def).unwrap();
    let cast = original
        .steps
        .iter()
        .find(|step| step.name == "cast")
        .unwrap();
    assert!(
        hoppin_engine::recovery::validate_corrected_row(
            &run_dir,
            &rejected,
            cast,
            corrected.clone()
        )
        .is_err()
    );
    corrected.values[0] = hoppin_core::data::Value::Text("23".into());
    let (_, valid) = hoppin_engine::recovery::validate_corrected_row(
        &run_dir,
        &rejected,
        cast,
        corrected.clone(),
    )
    .unwrap();
    assert_eq!(valid.values[0], hoppin_core::data::Value::Int(23));
    let select = original
        .steps
        .iter()
        .find(|step| step.name == "select")
        .unwrap();
    let (_, downstream) = hoppin_engine::recovery::transform_corrected_row(
        &run_dir,
        &rejected,
        cast,
        corrected.clone(),
        std::slice::from_ref(select),
        "output",
    )
    .unwrap();
    assert_eq!(downstream.values[0], hoppin_core::data::Value::Int(23));
    assert!(
        hoppin_engine::recovery::transform_corrected_row(
            &run_dir,
            &rejected,
            cast,
            corrected.clone(),
            &[],
            "output"
        )
        .is_err()
    );
    assert!(
        hoppin_engine::recovery::transform_corrected_row(
            &run_dir,
            &rejected,
            cast,
            corrected.clone(),
            &[],
            "wrong"
        )
        .is_err()
    );
    let mut changed = cast.clone();
    changed.kind = hoppin_engine::definition::parse(
        "[[steps]]\nname='cast'\ntype='cast'\ncolumns={id='string'}\n",
    )
    .unwrap()
    .steps
    .remove(0)
    .kind;
    assert!(
        hoppin_engine::recovery::validate_corrected_row(
            &run_dir,
            &rejected,
            &changed,
            corrected.clone()
        )
        .unwrap_err()
        .contains("differs")
    );
    assert!(hoppin_engine::recovery::read_rejected_entry(&run_dir, 2).is_err());
    std::fs::write(run_dir.join("rejects.jsonl"), "").unwrap();
    assert!(
        hoppin_engine::recovery::read_rejected_entry(&run_dir, 1)
            .unwrap_err()
            .contains("checksum")
    );
    std::fs::write(run_dir.join("rejects.jsonl"), journal).unwrap();
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM result",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "1"), "{out}");
    let mut conflict = corrected.clone();
    conflict.values[0] = hoppin_core::data::Value::Text("1".into());
    assert!(
        hoppin_engine::recovery::replay_corrected_row(
            &run_dir,
            1,
            cast,
            conflict,
            std::slice::from_ref(select),
            "output",
            &url
        )
        .is_err()
    );
    for extra in [false, true] {
        let mut args = vec![
            "rejects",
            "replay",
            "--run",
            run_dir.to_str().unwrap(),
            "--id",
            "1",
            "--pipeline",
            def.to_str().unwrap(),
            "--set",
            "id=23",
        ];
        if extra {
            args.push("--execute");
        }
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    }
    let batch_args = [
        "rejects",
        "replay-batch",
        "--run",
        run_dir.to_str().unwrap(),
        "--pipeline",
        def.to_str().unwrap(),
        "--corrections",
        corrections.to_str().unwrap(),
        "--execute",
    ];
    for _ in 0..2 {
        let (code, out, err) = hoppin(&batch_args);
        assert_eq!(code, Some(0), "{out}{err}");
    }
    let (code, listed, err) = hoppin(&[
        "rejects",
        "list",
        "--run",
        run_dir.to_str().unwrap(),
        "--status",
        "resolved",
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{listed}{err}");
    assert!(listed.contains("\"id\":1"), "{listed}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    for _ in 0..2 {
        assert_eq!(
            hoppin_engine::recovery::replay_corrected_row(
                &run_dir,
                1,
                cast,
                corrected.clone(),
                std::slice::from_ref(select),
                "output",
                &url
            )
            .unwrap(),
            1
        );
    }
    corrected.values[0] = hoppin_core::data::Value::Text("24".into());
    assert!(
        hoppin_engine::recovery::replay_corrected_row(
            &run_dir,
            1,
            cast,
            corrected,
            std::slice::from_ref(select),
            "output",
            &url
        )
        .unwrap_err()
        .contains("different output")
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM result ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "1"));
    assert!(out.lines().any(|line| line == "23"));
    assert!(!out.lines().any(|line| line == "24"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejected_cast_replay_keeps_values_before_partial_conversion() {
    use hoppin_core::data::Value;
    let dir =
        std::env::temp_dir().join(format!("hoppin-reject-partial-cast-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(
        &url,
        &["CREATE TABLE result (id INTEGER PRIMARY KEY, quantity INTEGER)"],
    );
    std::fs::write(dir.join("input.csv"), "id,quantity\n1,bad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "partial cast"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer", quantity = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'result'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let rejected = hoppin_engine::recovery::read_rejected_entry(&run_dir, 1).unwrap();
    assert_eq!(
        rejected.row.unwrap().values,
        vec![Value::Text("1".into()), Value::Text("bad".into())]
    );
    let (code, out, err) = hoppin(&[
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "quantity=7",
        "--execute",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id, quantity FROM result",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "1,7"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn rejected_row_replay_survives_kill_after_commit() {
    let dir = std::env::temp_dir().join(format!("hoppin-reject-kill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(&url, &["CREATE TABLE result (id INTEGER PRIMARY KEY)"]);
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject kill"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'result'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let args = [
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=23",
        "--execute",
    ];
    let barrier = dir.join("committed");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_REJECT_COMMITTED", &barrier)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "replay exited before commit barrier"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "replay did not commit"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM result ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().filter(|line| *line == "23").count(), 1, "{out}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_rejected_row_replay_survives_kill_after_commit() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-pg-reject-kill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table = format!("hoppin_pg_reject_kill_{}", std::process::id());
    sql(
        &url,
        &[&format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY)")],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject kill"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{table}'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let args = [
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=23",
        "--execute",
    ];
    let barrier = dir.join("committed");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_REJECT_COMMITTED", &barrier)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "replay exited before commit barrier"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "replay did not commit"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT id FROM {table} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().filter(|line| *line == "23").count(), 1, "{out}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    sql(&url, &[&format!("DROP TABLE {table}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn rejected_row_replay_survives_kill_before_commit() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-reject-prepared-kill-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(&url, &["CREATE TABLE result (id INTEGER PRIMARY KEY)"]);
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject kill"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'result'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let args = [
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=23",
        "--execute",
    ];
    let barrier = dir.join("prepared");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_REJECT_PREPARED", &barrier)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "replay exited before prepare barrier"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "replay did not prepare"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (code, before, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM result ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{before}{err}");
    assert_eq!(
        before.lines().filter(|line| *line == "1").count(),
        1,
        "{before}"
    );
    assert_eq!(
        before.lines().filter(|line| *line == "23").count(),
        0,
        "{before}"
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM result ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().filter(|line| *line == "1").count(), 1, "{out}");
    assert_eq!(out.lines().filter(|line| *line == "23").count(), 1, "{out}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_rejected_row_replay_survives_kill_before_commit() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "hoppin-pg-reject-prepared-kill-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table = format!("hoppin_pg_reject_prepared_{}", std::process::id());
    sql(
        &url,
        &[&format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY)")],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject kill"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{table}'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let args = [
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=23",
        "--execute",
    ];
    let barrier = dir.join("prepared");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_REJECT_PREPARED", &barrier)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "replay exited before prepare barrier"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "replay did not prepare"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (code, before, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT id FROM {table} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{before}{err}");
    assert_eq!(
        before.lines().filter(|line| *line == "1").count(),
        1,
        "{before}"
    );
    assert_eq!(
        before.lines().filter(|line| *line == "23").count(),
        0,
        "{before}"
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT id FROM {table} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().filter(|line| *line == "1").count(), 1, "{out}");
    assert_eq!(out.lines().filter(|line| *line == "23").count(), 1, "{out}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    sql(&url, &[&format!("DROP TABLE {table}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_rejected_row_can_be_corrected_and_replayed() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let suffix = std::process::id();
    let table = format!("hoppin_cli_reject_{suffix}");
    let dir = std::env::temp_dir().join(format!("hoppin-pg-cli-reject-{suffix}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sql(
        &url,
        &[&format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY)")],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "postgres rejects"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{table}'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let (code, out, err) = hoppin(&[
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=1",
        "--execute",
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    let args = [
        "rejects",
        "replay",
        "--run",
        run_dir.to_str().unwrap(),
        "--id",
        "1",
        "--pipeline",
        def.to_str().unwrap(),
        "--set",
        "id=23",
        "--execute",
    ];
    for _ in 0..2 {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    }
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT id FROM {table} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().filter(|line| *line == "1").count(), 1, "{out}");
    assert_eq!(out.lines().filter(|line| *line == "23").count(), 1, "{out}");
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    let prepared: hoppin_engine::recovery::PreparedRun =
        serde_json::from_slice(&std::fs::read(run_dir.join("ready.json")).unwrap()).unwrap();
    sql(
        &url,
        &[
            &format!(
                "DELETE FROM hoppin_recovery_commits WHERE marker LIKE '{}:%'",
                prepared.run_id
            ),
            &format!("DROP TABLE {table}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_pipeline_recovers_after_process_kill_between_outputs() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let suffix = std::process::id();
    let a = format!("hoppin_crash_a_{suffix}");
    let b = format!("hoppin_crash_b_{suffix}");
    let function = format!("hoppin_crash_wait_{suffix}");
    let dir = std::env::temp_dir().join(format!("hoppin-pg-cli-crash-{suffix}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sql(
        &url,
        &[
            &format!("CREATE TABLE {a} (id INTEGER)"),
            &format!("CREATE TABLE {b} (id INTEGER)"),
            &format!(
                "CREATE FUNCTION {function}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_sleep(8); RETURN NEW; END $$"
            ),
            &format!(
                "CREATE TRIGGER delayed BEFORE INSERT ON {b} FOR EACH STATEMENT EXECUTE FUNCTION {function}()"
            ),
        ],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\n2\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "crash test"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "a"
type = "db-output"
url = '{url}'
table = '{a}'
[[steps]]
name = "b"
type = "db-output"
url = '{url}'
table = '{b}'
[[hops]]
from = "input"
to = "a"
[[hops]]
from = "input"
to = "b"
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "run",
            "--recoverable",
            run_dir.to_str().unwrap(),
            def.to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    loop {
        let count = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut db = hoppin_db::Db::connect(&url).await.unwrap();
                db.query_text(&format!("SELECT COUNT(*) FROM {a}"))
                    .await
                    .unwrap()
            });
        if count[0][0].as_deref() == Some("2") {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "pipeline exited before first output"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "first output did not commit"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT (SELECT COUNT(*) FROM {a}) AS a, (SELECT COUNT(*) FROM {b}) AS b"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "2,0"), "{out}");
    sql(
        &url,
        &[
            &format!("DROP TRIGGER delayed ON {b}"),
            &format!("DROP FUNCTION {function}()"),
        ],
    );
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("a={url}"),
        "--connection",
        &format!("b={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT (SELECT COUNT(*) FROM {a}) AS a, (SELECT COUNT(*) FROM {b}) AS b"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "2,2"), "{out}");
    let prepared: hoppin_engine::recovery::PreparedRun =
        serde_json::from_slice(&std::fs::read(run_dir.join("ready.json")).unwrap()).unwrap();
    sql(
        &url,
        &[
            &format!(
                "DELETE FROM hoppin_recovery_commits WHERE marker LIKE '{}:%'",
                prepared.run_id
            ),
            &format!("DROP TABLE {a}"),
            &format!("DROP TABLE {b}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_pipeline_recovers_after_process_kill_between_outputs() {
    let dir = std::env::temp_dir().join(format!("hoppin-sqlite-cli-crash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let a = format!("sqlite://{}?mode=rwc", dir.join("a.db").display());
    let b = format!("sqlite://{}?mode=rwc", dir.join("b.db").display());
    sql(&a, &["CREATE TABLE result (id INTEGER)"]);
    sql(&b, &["CREATE TABLE result (id INTEGER)"]);
    std::fs::write(dir.join("input.csv"), "id\n1\n2\n").unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "sqlite crash"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "a"
type = "db-output"
url = '{a}'
table = 'result'
[[steps]]
name = "b"
type = "db-output"
url = '{b}'
table = 'result'
[[hops]]
from = "input"
to = "a"
[[hops]]
from = "input"
to = "b"
"#
        ),
    )
    .unwrap();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let locked_url = b.clone();
    let locker = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut db = hoppin_db::Db::connect(&locked_url).await.unwrap();
                db.execute("BEGIN IMMEDIATE").await.unwrap();
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                db.execute("ROLLBACK").await.unwrap();
            });
    });
    ready_rx.recv().unwrap();
    let run_dir = dir.join("run");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "run",
            "--recoverable",
            run_dir.to_str().unwrap(),
            def.to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let count = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut db = hoppin_db::Db::connect(&a).await.unwrap();
                db.query_text("SELECT COUNT(*) FROM result").await.unwrap()
            });
        if count[0][0].as_deref() == Some("2") {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "pipeline exited before first output"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "first output did not commit"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    release_tx.send(()).unwrap();
    locker.join().unwrap();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &b,
        "--query",
        "SELECT COUNT(*) AS n FROM result",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "0"), "{out}");
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("a={a}"),
        "--connection",
        &format!("b={b}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    for url in [&a, &b] {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            "SELECT COUNT(*) AS n, COUNT(DISTINCT id) AS distinct_n FROM result",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert!(out.lines().any(|line| line == "2,2"), "{out}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn checkpoints_across_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-incr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("shop.db").display());
    sql(
        &url,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER, 更新日時 TEXT, 金額 INTEGER)",
            "INSERT INTO 注文 VALUES (1, '2026-12-01 09:00:00', 100), \
             (2, '2026-12-01 10:00:00', 200), (3, '2026-12-01 10:00:00', 300)",
            "CREATE TABLE 注文コピー (注文番号 INTEGER, 更新日時 TEXT, 金額 INTEGER)",
        ],
    );
    let def = dir.join("注文同期.hoppin.toml");
    let text = format!(
        r#"
[[steps]]
name = "注文"
type = "db-input"
url = '{url}'
table = "注文"
incremental = "更新日時"
[[steps]]
name = "コピー"
type = "db-output"
url = '{url}'
table = "${{TARGET:-注文コピー}}"
mode = "upsert"
keys = ["注文番号"]

[parameters]
TARGET = ""
"#
    );
    std::fs::write(&def, text).unwrap();
    let def = def.to_str().unwrap();
    let state = dir.join("注文同期.hoppin.state.json");

    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("3 rows read, 3 written"), "{out}");
    assert!(
        out.contains("checkpoint 注文: 更新日時 = 2026-12-01 10:00:00"),
        "{out}"
    );
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .contains("2026-12-01 10:00:00")
    );

    // Nothing new: nothing read, the checkpoint stays.
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 rows read"), "{out}");

    // A changed row and a new one.
    sql(
        &url,
        &[
            "UPDATE 注文 SET 金額 = 250, 更新日時 = '2026-12-02 08:00:00' WHERE 注文番号 = 2",
            "INSERT INTO 注文 VALUES (4, '2026-12-02 09:30:00', 400)",
        ],
    );
    // A failed run (the target table is missing) keeps the old checkpoint.
    let (code, out, err) = hoppin(&["run", "--param", "TARGET=ない", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("ない"), "{err}");
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .contains("2026-12-01 10:00:00")
    );

    let (code, out, err) = hoppin(&["run", "--json", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("\"rows_read\": 2"), "{out}");
    assert!(out.contains("\"value\": \"2026-12-02 09:30:00\""), "{out}");

    // --full reads everything again; the upsert keeps one row per order.
    let (code, out, err) = hoppin(&["run", "--full", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("4 rows read, 4 written"), "{out}");

    // A broken state file stops the run and says how to recover; --full
    // reads everything and keeps the broken file aside.
    std::fs::write(&state, "{\"checkpoints\": {\"注文\": {\"col").unwrap();
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("not a valid Hoppin state file") && err.contains("--full"),
        "{err}"
    );
    let (code, out, err) = hoppin(&["run", "--full", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(dir.join("注文同期.hoppin.state.json.broken").exists());
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 rows read"), "{out}");

    // A typo in the column name gets a hint.
    let t = std::fs::read_to_string(def).unwrap();
    std::fs::write(
        def,
        t.replace("incremental = \"更新日時\"", "incremental = \"更新日\""),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", "--full", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("did you mean `更新日時`?"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copy_between_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = format!("sqlite://{}?mode=rwc", dir.join("店.db").display());
    let to = format!("sqlite://{}?mode=rwc", dir.join("集計.db").display());
    sql(
        &from,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER NOT NULL, 顧客 VARCHAR(20), 金額 DECIMAL(14,2), 更新 TEXT)",
            "INSERT INTO 注文 VALUES (1, '山田', 1234.50, '2026-12-01'), (2, '𠮷田', -5.00, '2026-12-02')",
        ],
    );
    let state = dir.join("注文.state.json");
    let args = |extra: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = [
            "db", "copy", "--from", &from, "--table", "注文", "--to", &to,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    };
    let run = |extra: &[&str]| {
        let a = args(extra);
        hoppin(&a.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let (code, out, err) = run(&["--create", "--keys", "注文番号"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("created 注文") && out.contains("2 rows read, 2 written"),
        "{out}"
    );
    // Upsert with a checkpoint: a second copy changes nothing.
    let inc = [
        "--mode",
        "upsert",
        "--keys",
        "注文番号",
        "--incremental",
        "更新",
        "--state",
        state.to_str().unwrap(),
    ];
    let (code, out, err) = run(&inc);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("checkpoint: 更新 = 2026-12-02"), "{out}");
    sql(
        &from,
        &["UPDATE 注文 SET 金額 = 0, 更新 = '2026-12-03' WHERE 注文番号 = 1"],
    );
    let (code, out, err) = run(&inc);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("1 rows read, 1 written"), "{out}");
    // Without a key mode the primary key stops a second plain copy.
    let (code, out, err) = run(&[]);
    assert_eq!(code, Some(1), "{out}{err}");
    let (code, _, err) = run(&["--incremental", "更新"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("--state FILE"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `db copy --create` and an incremental upsert into each server database
/// whose test URL is set (HOPPIN_TEST_POSTGRES_URL, HOPPIN_TEST_MYSQL_URL,
/// HOPPIN_TEST_SQLSERVER_URL), then the rows read back exactly.
#[test]
fn copy_into_server_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-copy-srv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = format!("sqlite://{}?mode=rwc", dir.join("店.db").display());
    sql(
        &from,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER NOT NULL, 顧客 VARCHAR(20), 金額 DECIMAL(14,2), 更新 TEXT)",
            "INSERT INTO 注文 VALUES (1, '山田 太郎', 1234.50, '2026-12-01'), (2, '𠮷田', -5.00, '2026-12-02'), (3, '김민준', 0.01, '2026-12-02')",
        ],
    );
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        let Ok(to) = std::env::var(var) else {
            eprintln!("skipping: {var} is not set");
            continue;
        };
        sql(&to, &["DROP TABLE IF EXISTS hoppin_copy_注文"]);
        let state = dir.join(format!("{var}.state.json"));
        let run = |extra: &[&str]| {
            let mut a = vec![
                "db",
                "copy",
                "--from",
                &from,
                "--table",
                "注文",
                "--to",
                &to,
                "--to-table",
                "hoppin_copy_注文",
            ];
            a.extend(extra);
            hoppin(&a)
        };
        let (code, out, err) = run(&["--create", "--keys", "注文番号"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert!(out.contains("3 rows read, 3 written"), "{var}: {out}");
        let inc = [
            "--mode",
            "upsert",
            "--keys",
            "注文番号",
            "--incremental",
            "更新",
            "--state",
            state.to_str().unwrap(),
        ];
        let (code, out, err) = run(&inc);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        // Without --keys: the primary key that --create made. insert-new
        // leaves the existing rows alone, upsert overwrites them.
        sql(
            &to,
            &["UPDATE hoppin_copy_注文 SET 金額 = 9 WHERE 注文番号 = 1"],
        );
        let (code, out, err) = run(&["--mode", "insert-new"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert!(out.contains("3 rows read"), "{var}: {out}");
        let amount = || {
            let (_, out, _) = hoppin(&[
                "db",
                "export",
                "--url",
                &to,
                "--query",
                "SELECT 金額 FROM hoppin_copy_注文 WHERE 注文番号 = 1",
            ]);
            out.lines().nth(1).unwrap_or_default().to_string()
        };
        assert_eq!(amount(), "9.00", "{var}");
        let (code, out, err) = run(&["--mode", "upsert"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert_eq!(amount(), "1234.50", "{var}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &to,
            "--query",
            "SELECT 注文番号, 顧客, 金額 FROM hoppin_copy_注文 ORDER BY 注文番号",
        ]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert_eq!(
            out.replace("\r\n", "\n"),
            "注文番号,顧客,金額\n1,山田 太郎,1234.50\n2,𠮷田,-5.00\n3,김민준,0.01\n",
            "{var}"
        );
        sql(&to, &["DROP TABLE hoppin_copy_注文"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rows that get the same timestamp as the last row after a run, rows
/// written late with an older timestamp (`lookback`) and rows with no
/// timestamp (`incremental-nulls`), read from SQLite and from each server
/// database whose test URL is set.
#[test]
fn same_time_late_and_null_rows() {
    let dir = std::env::temp_dir().join(format!("hoppin-incr-same-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut sources = vec![(
        "sqlite".to_string(),
        format!("sqlite://{}?mode=rwc", dir.join("src.db").display()),
    )];
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        match std::env::var(var) {
            Ok(url) => sources.push((var.to_string(), url)),
            Err(_) => eprintln!("skipping: {var} is not set"),
        }
    }
    for (name, url) in &sources {
        let (ts_type, ts): (&str, fn(&str) -> String) = match name.as_str() {
            "sqlite" => ("TEXT", |t| format!("'{t}'")),
            "HOPPIN_TEST_SQLSERVER_URL" => ("DATETIME2", |t| format!("'{t}'")),
            "HOPPIN_TEST_MYSQL_URL" => ("DATETIME", |t| format!("TIMESTAMP '{t}'")),
            _ => ("TIMESTAMP", |t| format!("TIMESTAMP '{t}'")),
        };
        let add = |id: i32, t: Option<&str>| {
            let t = t.map_or("NULL".to_string(), ts);
            sql(
                url,
                &[&format!(
                    "INSERT INTO hoppin_incr_src (id, updated, amount) VALUES ({id}, {t}, {id}0)"
                )],
            );
        };
        sql(url, &["DROP TABLE IF EXISTS hoppin_incr_src"]);
        sql(
            url,
            &[&format!(
                "CREATE TABLE hoppin_incr_src (id INT NOT NULL PRIMARY KEY, updated {ts_type}, amount INT)"
            )],
        );
        add(1, Some("2026-12-17 12:00:00"));
        let def = |file: &str, input: &str| {
            let path = dir.join(format!("{name}-{file}.hoppin.toml"));
            let out = dir.join(format!("{name}-{file}.csv"));
            std::fs::write(
                &path,
                format!(
                    "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n{input}\n\
                     [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = '{}'\n",
                    out.display()
                ),
            )
            .unwrap();
            path
        };
        let read = |def: &std::path::Path| -> String {
            let (code, out, err) = hoppin(&["run", def.to_str().unwrap()]);
            assert_eq!(code, Some(0), "{name}: {out}{err}");
            out.split(" rows read")
                .next()
                .and_then(|s| s.rsplit(' ').next())
                .unwrap_or_default()
                .to_string()
        };
        // No key given: the primary key tells rows with the same time apart.
        let by_pk = def(
            "pk",
            "table = \"hoppin_incr_src\"\nincremental = \"updated\"",
        );
        // A query has no primary key: name the key.
        let by_key = def(
            "key",
            "query = \"SELECT id, updated, amount FROM hoppin_incr_src\"\n\
             incremental = \"updated\"\nincremental-key = \"id\"",
        );
        let late = def(
            "late",
            "table = \"hoppin_incr_src\"\nincremental = \"updated\"\nlookback = \"5m\"",
        );
        assert_eq!(read(&by_pk), "1", "{name}");
        assert_eq!(read(&by_key), "1", "{name}");
        assert_eq!(read(&late), "1", "{name}");
        // Added after the run: one with the same time, one a second later.
        add(2, Some("2026-12-17 12:00:00"));
        add(3, Some("2026-12-17 12:00:01"));
        assert_eq!(
            read(&by_pk),
            "2",
            "{name}: the row with the same time was missed"
        );
        assert_eq!(read(&by_key), "2", "{name}");
        assert_eq!(read(&by_pk), "0", "{name}");
        let state =
            std::fs::read_to_string(dir.join(format!("{name}-pk.hoppin.state.json"))).unwrap();
        assert!(
            state.contains("\"type\": \"timestamp\"") || name == "sqlite",
            "{name}: {state}"
        );
        // Written late, with a time before the last one: only lookback
        // (the 5 minutes before 12:00:01) reads it.
        add(4, Some("2026-12-17 11:58:00"));
        assert_eq!(read(&by_pk), "0", "{name}");
        assert_eq!(read(&late), "4", "{name}");
        // No time: read by the first run only, or by every run.
        add(5, None);
        assert_eq!(read(&by_pk), "0", "{name}");
        let nulls = def(
            "nulls",
            "table = \"hoppin_incr_src\"\nincremental = \"updated\"\nincremental-nulls = \"every-run\"",
        );
        assert_eq!(read(&nulls), "5", "{name}");
        assert_eq!(read(&nulls), "1", "{name}");
        sql(url, &["DROP TABLE hoppin_incr_src"]);
    }

    // Rows read again must not be added twice.
    let url = &sources[0].1;
    let path = dir.join("twice.hoppin.toml");
    std::fs::write(
        &path,
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\ntable = \"t\"\n\
             incremental = \"updated\"\nlookback = \"1h\"\n\
             [[steps]]\nname = \"コピー\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"t2\"\n"
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", path.to_str().unwrap()]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("loaded twice") && err.contains("mode = \"upsert\""),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Text keys under a collation that ignores case, accents or width: rows
/// with the same time are told apart in binary order on both sides (Hoppin
/// picks the last key, the database reads the keys after it), so none is
/// missed and none read twice.
#[test]
fn text_keys_in_any_collation() {
    let dir = std::env::temp_dir().join(format!("hoppin-incr-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut sources = vec![(
        "sqlite".to_string(),
        format!("sqlite://{}?mode=rwc", dir.join("src.db").display()),
    )];
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_MARIADB_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        match std::env::var(var) {
            Ok(url) => sources.push((var.to_string(), url)),
            Err(_) => eprintln!("skipping: {var} is not set"),
        }
    }
    for (name, url) in &sources {
        // (setup, key column type, time type, time literal)
        let (setup, code_type, ts_type, ts): (&[&str], &str, &str, &str) = match name.as_str() {
            "sqlite" => (&[], "TEXT COLLATE NOCASE", "TEXT", "'2026-12-17 12:00:00'"),
            "HOPPIN_TEST_POSTGRES_URL" => (
                &[
                    "CREATE COLLATION IF NOT EXISTS hoppin_ci (provider = icu, locale = 'und-u-ks-level1', deterministic = false)",
                ],
                "VARCHAR(20) COLLATE hoppin_ci",
                "TIMESTAMP",
                "TIMESTAMP '2026-12-17 12:00:00'",
            ),
            "HOPPIN_TEST_MYSQL_URL" => (
                &[],
                "VARCHAR(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
                "DATETIME",
                "TIMESTAMP '2026-12-17 12:00:00'",
            ),
            "HOPPIN_TEST_MARIADB_URL" => (
                &[],
                "VARCHAR(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
                "DATETIME",
                "TIMESTAMP '2026-12-17 12:00:00'",
            ),
            "HOPPIN_TEST_SQLSERVER_URL" => (
                &[],
                "NVARCHAR(20) COLLATE Latin1_General_100_CI_AI",
                "DATETIME2",
                "'2026-12-17 12:00:00'",
            ),
            _ => (
                &[],
                "VARCHAR2(20 CHAR)",
                "TIMESTAMP",
                "TIMESTAMP '2026-12-17 12:00:00'",
            ),
        };
        let n = |s: &str| {
            if name == "HOPPIN_TEST_SQLSERVER_URL" {
                format!("N'{s}'")
            } else {
                format!("'{s}'")
            }
        };
        sql(url, setup);
        sql(url, &["DROP TABLE IF EXISTS hoppin_incr_text"]);
        sql(
            url,
            &[&format!(
                "CREATE TABLE hoppin_incr_text (code {code_type} NOT NULL PRIMARY KEY, updated {ts_type})"
            )],
        );
        let add = |codes: &[&str]| {
            for c in codes {
                sql(
                    url,
                    &[&format!(
                        "INSERT INTO hoppin_incr_text (code, updated) VALUES ({}, {ts})",
                        n(c)
                    )],
                );
            }
        };
        let def = dir.join(format!("{name}.hoppin.toml"));
        let out = dir.join(format!("{name}.csv"));
        std::fs::write(
            &def,
            format!(
                "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
                 table = \"hoppin_incr_text\"\nincremental = \"updated\"\n\
                 [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = '{}'\n",
                out.display()
            ),
        )
        .unwrap();
        let read = || -> Vec<String> {
            let (code, o, err) = hoppin(&["run", def.to_str().unwrap()]);
            assert_eq!(code, Some(0), "{name}: {o}{err}");
            let mut v: Vec<String> = std::fs::read_to_string(&out)
                .unwrap()
                .lines()
                .skip(1)
                .map(|l| l.split(',').next().unwrap_or_default().to_string())
                .collect();
            v.sort();
            v
        };
        // In binary order `b` comes last; a case-insensitive collation puts
        // `C` after it.
        add(&["C", "b"]);
        assert_eq!(read(), ["C", "b"], "{name}");
        // All after `b` in binary order; `á` comes before it when accents
        // are ignored.
        let later = ["á", "Ｄ", "ア", "中", "𠮷"];
        add(&later);
        let mut want: Vec<String> = later.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(read(), want, "{name}: rows missed or read twice");
        assert_eq!(read(), Vec::<String>::new(), "{name}");
        sql(url, &["DROP TABLE hoppin_incr_text"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two outputs in two databases. A missing table or a failed check in the
/// second stops the run before the first commits; a failure in the
/// second's COMMIT itself (a deferred foreign key) comes after the first
/// committed: the checkpoint is not saved, so the next run reads the same
/// rows again and the upsert outputs end up right.
#[test]
fn partial_failure_then_rerun() {
    let dir = std::env::temp_dir().join(format!("hoppin-incr-partial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.db").display());
    let url_b = format!("sqlite://{}?mode=rwc", dir.join("b.db").display());
    sql(
        &url,
        &[
            "CREATE TABLE src (id INTEGER PRIMARY KEY, updated TEXT, shop INTEGER, amount INTEGER)",
            "CREATE TABLE a (id INTEGER PRIMARY KEY, updated TEXT, shop INTEGER, amount INTEGER)",
            "INSERT INTO src VALUES (1, '2026-12-17 12:00:00', 1, 100), (2, '2026-12-17 12:00:00', 2, 200)",
        ],
    );
    sql(
        &url_b,
        &[
            "CREATE TABLE shops (id INTEGER PRIMARY KEY)",
            "CREATE TABLE b (id INTEGER PRIMARY KEY, updated TEXT, \
             shop INTEGER REFERENCES shops(id) DEFERRABLE INITIALLY DEFERRED, amount INTEGER)",
            "INSERT INTO shops VALUES (1)",
        ],
    );
    let def = dir.join("two.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = "in"
type = "db-input"
url = '{url}'
table = "src"
incremental = "updated"
[[steps]]
name = "a"
type = "db-output"
url = '{url}'
table = "a"
mode = "upsert"
[[steps]]
name = "b"
type = "db-output"
url = '{url_b}'
table = "${{B:-b}}"
mode = "upsert"
[[hops]]
from = "in"
to = "a"
[[hops]]
from = "in"
to = "b"
[parameters]
B = ""
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let state = dir.join("two.hoppin.state.json");
    let count = |t: &str| {
        let (_, out, _) = hoppin(&[
            "db",
            "export",
            "--url",
            if t == "b" { &url_b } else { &url },
            "--query",
            &format!("SELECT COUNT(*) AS n, COALESCE(SUM(amount), 0) AS s FROM {t}"),
        ]);
        out.lines().nth(1).unwrap_or_default().to_string()
    };

    // Fails while running (b's table is missing): nothing is written.
    let (code, out, err) = hoppin(&["run", "--param", "B=missing", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert_eq!(
        (count("a"), count("b")),
        ("0,0".into(), "0,0".into()),
        "{err}"
    );
    assert!(!state.exists());

    // Fails when b commits (shop 2 does not exist), after a committed.
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("output `b`") && err.contains("already written: a"),
        "{err}"
    );
    assert!(err.contains("upsert"), "{err}");
    assert_eq!((count("a"), count("b")), ("2,300".into(), "0,0".into()));
    assert!(!state.exists(), "the checkpoint must not move");

    // Fixed: the same rows are read again; a does not get them twice.
    sql(&url_b, &["INSERT INTO shops VALUES (2)"]);
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("2 rows read"), "{out}");
    assert_eq!((count("a"), count("b")), ("2,300".into(), "2,300".into()));
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 rows read"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Running the same upsert again (or reading rows again with lookback)
/// leaves every target database exactly as it was.
#[test]
fn upsert_is_idempotent() {
    let dir = std::env::temp_dir().join(format!("hoppin-idem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = format!("sqlite://{}?mode=rwc", dir.join("src.db").display());
    sql(
        &from,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER NOT NULL PRIMARY KEY, 顧客 VARCHAR(20), 金額 DECIMAL(14,2), 更新 TEXT)",
            "INSERT INTO 注文 VALUES (1, '山田 太郎', 1234.50, '2026-12-01 10:00:00'), \
             (2, '𠮷田', -5.00, '2026-12-01 10:00:00'), (3, NULL, 0.01, '2026-12-02 09:00:00')",
        ],
    );
    let mut targets = vec![(
        "sqlite".to_string(),
        format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display()),
    )];
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        match std::env::var(var) {
            Ok(url) => targets.push((var.to_string(), url)),
            Err(_) => eprintln!("skipping: {var} is not set"),
        }
    }
    for (name, to) in &targets {
        sql(to, &["DROP TABLE IF EXISTS hoppin_idem_注文"]);
        let (code, out, err) = hoppin(&[
            "db",
            "copy",
            "--from",
            &from,
            "--table",
            "注文",
            "--to",
            to,
            "--to-table",
            "hoppin_idem_注文",
            "--create",
            "--keys",
            "注文番号",
        ]);
        assert_eq!(code, Some(0), "{name}: {out}{err}");
        let def = dir.join(format!("{name}.hoppin.toml"));
        std::fs::write(
            &def,
            format!(
                "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{from}'\ntable = \"注文\"\n\
                 incremental = \"更新\"\nlookback = \"1d\"\n\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{to}'\n\
                 table = \"hoppin_idem_注文\"\nmode = \"upsert\"\n"
            ),
        )
        .unwrap();
        let export = || {
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                to,
                "--query",
                "SELECT 注文番号, 顧客, 金額 FROM hoppin_idem_注文 ORDER BY 注文番号",
            ]);
            assert_eq!(code, Some(0), "{name}: {out}{err}");
            out.replace("\r\n", "\n")
        };
        let first = export();
        assert_eq!(first.lines().count(), 4, "{name}: {first}");
        assert!(first.contains("\n2,𠮷田,-5"), "{name}: {first}");
        for args in [
            &["run"][..],
            &["run"],
            &["run", "--full"],
            &["run", "--full"],
        ] {
            let mut a = args.to_vec();
            a.push(def.to_str().unwrap());
            let (code, out, err) = hoppin(&a);
            assert_eq!(code, Some(0), "{name}: {out}{err}");
            assert_eq!(export(), first, "{name}: {args:?} changed the table");
        }
        sql(to, &["DROP TABLE hoppin_idem_注文"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--param` also sets names the definition only uses as `${NAME}`, such
/// as a password inside a URL, without declaring them.
#[test]
fn param_for_a_name_used_in_a_url() {
    let dir = std::env::temp_dir().join(format!("hoppin-param-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("a.db");
    sql(
        &format!("sqlite://{}?mode=rwc", db.display()),
        &["CREATE TABLE t (x INTEGER)", "INSERT INTO t VALUES (1)"],
    );
    let def = dir.join("p.hoppin.toml");
    std::fs::write(
        &def,
        format!(
            "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '${{DB_URL}}'\ntable = \"t\"\n\
             [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = '{}'\n\
             [parameters]\nDB_URL = \"sqlite://${{DB_FILE}}\"\n",
            dir.join("o.csv").display()
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--param", &format!("DB_FILE={}", db.display()), def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("1 rows read"), "{out}");
    let (code, _, err) = hoppin(&["run", "--param", "DB_FIEL=x", def]);
    assert_eq!(code, Some(1));
    assert!(
        err.contains("unknown parameter DB_FIEL (did you mean DB_FILE?)"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `diff` then `db-sync`: new rows inserted, changed rows updated, deleted
/// rows deleted, identical rows left alone; a second run changes nothing.
/// SQLite always, the others when their test URL is set.
#[test]
fn sync_after_diff() {
    let dir = std::env::temp_dir().join(format!("hoppin-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut targets = vec![(
        "sqlite".to_string(),
        format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display()),
    )];
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        match std::env::var(var) {
            Ok(url) => targets.push((var.to_string(), url)),
            Err(_) => eprintln!("skipping: {var} is not set"),
        }
    }
    for (name, url) in &targets {
        sql(
            url,
            &[
                "DROP TABLE IF EXISTS hoppin_sync",
                "CREATE TABLE hoppin_sync (code INTEGER NOT NULL PRIMARY KEY, name VARCHAR(20), price INTEGER)",
                "INSERT INTO hoppin_sync VALUES (1, 'Tokyo', 100)",
                "INSERT INTO hoppin_sync VALUES (2, 'Osaka', 200)",
                "INSERT INTO hoppin_sync VALUES (3, 'Fukuoka', 300)",
            ],
        );
        let def = dir.join("sync.hoppin.toml");
        std::fs::write(
            &def,
            r#"
[parameters]
DB = ""
SELECT = ""
[[steps]]
name = "old"
type = "db-input"
url = "${DB}"
query = "${SELECT}"
[[steps]]
name = "old types"
type = "cast"
columns = { code = "integer", price = "integer" }
[[steps]]
name = "new"
type = "data-grid"
columns = ["code", "name", "price"]
rows = [["1", "Tokyo", "100"], ["2", "Osaka", "250"], ["4", "Sapporo", "400"]]
[[steps]]
name = "new types"
type = "cast"
columns = { code = "integer", price = "integer" }
[[steps]]
name = "compare"
type = "diff"
reference = "old types"
compare = "new types"
keys = ["code"]
[[steps]]
name = "apply"
type = "db-sync"
url = "${DB}"
table = "hoppin_sync"
keys = ["code"]
[[hops]]
from = "old"
to = "old types"
[[hops]]
from = "new"
to = "new types"
[[hops]]
from = "old types"
to = "compare"
[[hops]]
from = "new types"
to = "compare"
[[hops]]
from = "compare"
to = "apply"
"#,
        )
        .unwrap();
        let read = dir.join("read.hoppin.toml");
        std::fs::write(
            &read,
            r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "db-input"
url = "${DB}"
query = "SELECT code AS c, name AS n, price AS p FROM hoppin_sync ORDER BY code"
[[steps]]
name = "out"
type = "csv-output"
file = "now.csv"
"#,
        )
        .unwrap();
        let param = format!("DB={url}");
        // Oracle upper-cases unquoted names.
        let select = if url.starts_with("oracle") {
            r#"SELECT=SELECT code AS "code", name AS "name", price AS "price" FROM hoppin_sync"#
        } else {
            "SELECT=SELECT code, name, price FROM hoppin_sync"
        };
        for round in 1..=2 {
            let (code, out, err) = hoppin(&[
                "run",
                def.to_str().unwrap(),
                "--param",
                &param,
                "--param",
                select,
            ]);
            assert_eq!(code, Some(0), "{name} round {round}: {out}{err}");
            let (code, out, err) = hoppin(&["run", read.to_str().unwrap(), "--param", &param]);
            assert_eq!(code, Some(0), "{name}: {out}{err}");
            let got = std::fs::read_to_string(dir.join("now.csv")).unwrap();
            let body: Vec<&str> = got.lines().skip(1).collect();
            assert_eq!(
                body,
                ["1,Tokyo,100", "2,Osaka,250", "4,Sapporo,400"],
                "{name} round {round}: {got}"
            );
        }
        sql(url, &["DROP TABLE IF EXISTS hoppin_sync"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "fault-injection")]
fn atomic_incremental_crash(url: &str, dir: &std::path::Path, before: bool, sequence: u64) {
    let scenario = if before { "before" } else { "after" };
    let stamp_type = if before { "TEXT" } else { "INTEGER" };
    let suffix = format!("{}_{scenario}_{sequence}", std::process::id());
    let input = format!("hoppin_atomic_input_{suffix}");
    let output = format!("hoppin_atomic_output_{suffix}");
    let job = format!("hoppin_atomic_job_{suffix}");
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp {stamp_type} NOT NULL, payload TEXT NOT NULL)"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp {stamp_type}, payload TEXT)"),
            &format!(
                "INSERT INTO {input} VALUES (4,'20','d'),(2,'10','b'),(1,'10','a'),(3,'10','c'),(5,'30','e')"
            ),
        ],
    );
    let def = dir.join(format!("{scenario}.toml"));
    std::fs::write(
        &def,
        format!(
            r#"
name = "atomic checkpoint"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "select"
type = "select"
columns = ["id", "stamp", "payload"]
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let barrier = dir.join(format!("{scenario}-{sequence}.barrier"));
    let variable = if before {
        "HOPPIN_TEST_INCREMENTAL_PREPARED"
    } else {
        "HOPPIN_TEST_INCREMENTAL_COMMITTED"
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env(variable, &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "incremental child stopped before {scenario} barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("incremental child did not reach {scenario} barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    let query = format!("SELECT id, stamp, payload FROM {output} ORDER BY id");
    let prefix = "id,stamp,payload\n";
    assert_eq!(
        export(&query),
        match (sequence, before) {
            (1, true) => prefix.to_owned(),
            (1, false) | (2, true) => format!("{prefix}1,10,a\n2,10,b\n"),
            (2, false) => format!("{prefix}1,10,a\n2,10,b\n3,10,c\n4,20,d\n"),
            _ => unreachable!(),
        }
    );
    use sha2::{Digest, Sha256};
    let prefix_hash = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let ledger = format!(
        "SELECT COUNT(*) AS n FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{prefix_hash}:%'"
    );
    assert_eq!(
        export(&ledger),
        format!("n\n{}\n", sequence - u64::from(before))
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let expected = format!("{prefix}1,10,a\n2,10,b\n3,10,c\n4,20,d\n5,30,e\n");
    assert_eq!(export(&query), expected);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("committed 0 rows"), "{out}");
    assert_eq!(export(&query), expected);
    assert_eq!(export(&ledger), "n\n3\n");
    sql(url, &[&format!("INSERT INTO {input} VALUES (6,'30','f')")]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(&query), format!("{expected}6,30,f\n"));
    assert_eq!(export(&ledger), "n\n4\n");
    sql(
        url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_incremental_survives_process_kill() {
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_incremental_survives_process_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-postgres-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_incremental_survives_process_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-mysql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for sequence in 1..=2 {
        atomic_incremental_crash(&url, &dir, true, sequence);
        atomic_incremental_crash(&url, &dir, false, sequence);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_incremental_between_mysql_and_other_databases() {
    let Ok(mysql) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-mysql-cross-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite = format!("sqlite://{}?mode=rwc", dir.join("cross.db").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mut pairs = vec![
        ("sqlite_mysql", &sqlite, &mysql),
        ("mysql_sqlite", &mysql, &sqlite),
    ];
    if let Some(ref pg) = postgres {
        pairs.push(("postgres_mysql", pg, &mysql));
        pairs.push(("mysql_postgres", &mysql, pg));
    }
    for (label, input_url, output_url) in pairs {
        let input = format!("cross_input_{}_{}", label, std::process::id());
        let output = format!("cross_output_{}_{}", label, std::process::id());
        let job = format!("cross_job_{}_{}", label, std::process::id());
        sql(
            input_url,
            &[
                &format!(
                    "CREATE TABLE {input} (id BIGINT PRIMARY KEY, stamp INTEGER NOT NULL, payload TEXT NOT NULL)"
                ),
                &format!(
                    "INSERT INTO {input} VALUES (9007199254740992,10,'a'),(9007199254740993,10,'b'),(9007199254740994,10,'c')"
                ),
            ],
        );
        sql(
            output_url,
            &[&format!(
                "CREATE TABLE {output} (id BIGINT, stamp INTEGER, payload TEXT)"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
name = "cross database"
[[steps]]
name = "input"
type = "db-input"
url = '{input_url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{output_url}'
table = '{output}'
"#
            ),
        )
        .unwrap();
        let args = [
            "run",
            "--atomic-incremental",
            &job,
            "--batch-size",
            "2",
            def.to_str().unwrap(),
        ];
        for _ in 0..2 {
            let (code, out, err) = hoppin(&args);
            assert_eq!(code, Some(0), "{out}{err}");
        }
        let query = format!("SELECT id, stamp, payload FROM {output} ORDER BY id");
        let (code, out, err) = hoppin(&["db", "export", "--url", output_url, "--query", &query]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            out.replace("\r\n", "\n"),
            "id,stamp,payload\n9007199254740992,10,a\n9007199254740993,10,b\n9007199254740994,10,c\n"
        );
        sql(input_url, &[&format!("DROP TABLE {input}")]);
        sql(output_url, &[&format!("DROP TABLE {output}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_incompatible_ledger() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let database = format!("hoppin_bad_ledger_{}", std::process::id());
    sql(&url, &[&format!("CREATE DATABASE {database}")]);
    let (base, old_database) = url.rsplit_once('/').expect("MySQL URL with database");
    let query = old_database
        .find('?')
        .map(|offset| &old_database[offset..])
        .unwrap_or("");
    let isolated = format!("{base}/{database}{query}");
    sql(
        &isolated,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL) ENGINE=InnoDB",
            "INSERT INTO source VALUES (1,1)",
            "CREATE TABLE destination (id INTEGER, stamp INTEGER) ENGINE=InnoDB",
            "CREATE TABLE hoppin_recovery_commits (marker VARCHAR(191) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin PRIMARY KEY, identity LONGTEXT NOT NULL) ENGINE=InnoDB",
        ],
    );
    let dir = std::env::temp_dir().join(format!("hoppin-bad-ledger-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pipeline.toml");
    std::fs::write(
        &path,
        format!(
            r#"
name = "bad ledger"
[[steps]]
name = "source"
type = "db-input"
url = '{isolated}'
table = 'source'
incremental = 'stamp'
[[steps]]
name = "destination"
type = "db-output"
url = '{isolated}'
table = 'destination'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-ledger",
        path.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("incompatible MySQL recovery ledger schema"),
        "{out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &isolated,
        "--query",
        "SELECT COUNT(*) AS n FROM destination",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP DATABASE {database}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_binary_cursor_before_writing() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let suffix = std::process::id();
    let input = format!("binary_input_{suffix}");
    let output = format!("binary_output_{suffix}");
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp VARBINARY(10) NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp VARBINARY(10)) ENGINE=InnoDB"),
            &format!("INSERT INTO {input} VALUES (1, X'FF')"),
        ],
    );
    let dir = std::env::temp_dir().join(format!("hoppin-binary-cursor-{suffix}"));
    std::fs::create_dir_all(&dir).unwrap();
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "binary cursor"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "binary-cursor",
        def.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(
        err.contains("unsupported MySQL incremental cursor column `stamp`"),
        "{out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {output}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_incremental_rejects_nontransactional_output() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-mysql-myisam-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = format!("hoppin_myisam_input_{}", std::process::id());
    let output = format!("hoppin_myisam_output_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {input} (id INTEGER PRIMARY KEY, stamp INTEGER NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE TABLE {output} (id INTEGER, stamp INTEGER) ENGINE=MyISAM"),
            &format!("INSERT INTO {input} VALUES (1, 1)"),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "reject nontransactional output"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = '{input}'
incremental = 'stamp'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{output}'
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "myisam-test",
        def.to_str().unwrap(),
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert!(err.contains("InnoDB"), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {output}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {output}"),
            &format!("DROP TABLE {input}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn batch_replay_recovers_from_failure_and_kill(url: &str, dir: &std::path::Path, label: &str) {
    let table = format!("hoppin_batch_{}_{}", label, std::process::id());
    sql(
        url,
        &[&format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY)")],
    );
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\nworse\n").unwrap();
    let pipeline = dir.join("pipeline.toml");
    std::fs::write(
        &pipeline,
        format!(
            r#"
name = "batch failure"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = '{table}'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        pipeline.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let correction = dir.join("corrections.json");
    std::fs::write(
        &correction,
        r#"[{"id":1,"set":{"id":"1"}},{"id":2,"set":{"id":"3"}}]"#,
    )
    .unwrap();
    let args = [
        "rejects",
        "replay-batch",
        "--run",
        run_dir.to_str().unwrap(),
        "--pipeline",
        pipeline.to_str().unwrap(),
        "--corrections",
        correction.to_str().unwrap(),
        "--execute",
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(err.contains("reject 1"), "{err}");
    assert!(out.contains("replayed reject 2"), "{out}");
    std::fs::write(
        &correction,
        r#"[{"id":1,"set":{"id":"2"}},{"id":2,"set":{"id":"3"}}]"#,
    )
    .unwrap();
    for variable in [
        "HOPPIN_TEST_REJECT_PREPARED",
        "HOPPIN_TEST_REJECT_COMMITTED",
    ] {
        let barrier = dir.join(variable);
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(variable, &barrier)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !barrier.exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "batch exited before commit"
            );
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("batch did not reach commit");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }
    for _ in 0..2 {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    }
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT id FROM {table} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let lines: Vec<_> = out.lines().collect();
    assert_eq!(lines, ["id", "1", "2", "3"]);
    let (code, out, err) = hoppin(&[
        "run",
        "--resume",
        run_dir.to_str().unwrap(),
        "--connection",
        &format!("output={url}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 unresolved"), "{out}");
    sql(url, &[&format!("DROP TABLE {table}")]);
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_batch_replay_recovers_from_failure_and_kill() {
    let dir = std::env::temp_dir().join(format!("hoppin-batch-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    batch_replay_recovers_from_failure_and_kill(&url, &dir, "sqlite");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_batch_replay_recovers_from_failure_and_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-batch-postgres-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    batch_replay_recovers_from_failure_and_kill(&url, &dir, "postgres");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_batch_replay_recovers_from_failure_and_kill() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-batch-mysql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    batch_replay_recovers_from_failure_and_kill(&url, &dir, "mysql");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn replay_session_pages_previews_and_commits_idempotently() {
    let dir = std::env::temp_dir().join(format!("hoppin-replay-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(&url, &["CREATE TABLE result (id INTEGER PRIMARY KEY)"]);
    let count = std::env::var("HOPPIN_TEST_REPLAY_ROWS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1000);
    assert!(count >= 2);
    std::fs::write(
        dir.join("input.csv"),
        format!("id\n1\n{}", "bad\n".repeat(count)),
    )
    .unwrap();
    let file = dir.join("pipeline.toml");
    std::fs::write(
        &file,
        format!(
            r#"
name = "replay session"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = "result"
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        file.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let definition = hoppin_engine::definition::read(&file).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        use_env: true,
        ..Default::default()
    };
    let session =
        hoppin_engine::recovery::RejectReplaySession::open(&run_dir, &definition, &options)
            .unwrap();
    assert_eq!(session.len(), count);
    assert_eq!(
        session
            .page(count as u64 - 2, 100)
            .unwrap()
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        [count as u64 - 1, count as u64]
    );
    assert!(session.page(0, 1001).is_err());
    let correction = [("id".to_owned(), "2".to_owned())];
    let (_, row) = session.correct(1, &correction, false).unwrap();
    assert_eq!(row.values, [hoppin_core::data::Value::Int(2)]);
    session.correct(1, &correction, true).unwrap();
    session.correct(1, &correction, true).unwrap();
    assert!(
        session
            .correct(1, &[("unknown".into(), "3".into())], false)
            .is_err()
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM result ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id\n1\n2\n");
    if let Some(n) = std::env::var("HOPPIN_TEST_REPLAY_EXECUTE")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
    {
        assert!(n < count);
        let started = std::time::Instant::now();
        for id in 2..=n as u64 + 1 {
            session
                .correct(id, &[("id".into(), (id + 1).to_string())], true)
                .unwrap();
        }
        eprintln!(
            "committed {n} additional corrections in {:?}",
            started.elapsed()
        );
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM result",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), format!("n\n{}\n", n + 2));
    }
    let manifest = run_dir.join("ready.json");
    let mut bytes = std::fs::read(&manifest).unwrap();
    bytes.push(b' ');
    std::fs::write(&manifest, bytes).unwrap();
    assert!(
        session
            .correct(2, &[("id".into(), "3".into())], true)
            .unwrap_err()
            .contains("different run")
    );
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_replay_validates_many_rejections() {
    let dir = std::env::temp_dir().join(format!("hoppin-batch-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    sql(&url, &["CREATE TABLE result (id INTEGER PRIMARY KEY)"]);
    std::fs::write(
        dir.join("input.csv"),
        format!("id\n{}", "bad\n".repeat(500)),
    )
    .unwrap();
    let pipeline = dir.join("pipeline.toml");
    std::fs::write(
        &pipeline,
        format!(
            r#"
name = "many rejections"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'result'
"#
        ),
    )
    .unwrap();
    let run_dir = dir.join("run");
    let (code, out, err) = hoppin(&[
        "run",
        "--recoverable",
        run_dir.to_str().unwrap(),
        pipeline.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(2), "{out}{err}");
    let corrections = dir.join("corrections.json");
    let rows: Vec<_> = (1..=500)
        .map(|id| serde_json::json!({"id":id,"set":{"id":id.to_string()}}))
        .collect();
    std::fs::write(&corrections, serde_json::to_vec(&rows).unwrap()).unwrap();
    let (code, out, err) = hoppin(&[
        "rejects",
        "replay-batch",
        "--run",
        run_dir.to_str().unwrap(),
        "--pipeline",
        pipeline.to_str().unwrap(),
        "--corrections",
        corrections.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.lines().count(), 500);
    let execute_rows: Vec<_> = (1..=100)
        .map(|id| serde_json::json!({"id":id,"set":{"id":id.to_string()}}))
        .collect();
    std::fs::write(&corrections, serde_json::to_vec(&execute_rows).unwrap()).unwrap();
    for _ in 0..2 {
        let (code, out, err) = hoppin(&[
            "rejects",
            "replay-batch",
            "--run",
            run_dir.to_str().unwrap(),
            "--pipeline",
            pipeline.to_str().unwrap(),
            "--corrections",
            corrections.to_str().unwrap(),
            "--execute",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.lines().count(), 100);
    }
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM result",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.lines().any(|line| line == "100"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_captures_late_boundary_and_same_timestamp_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-atomic-lookback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00','a'), (20,'2026-12-21 12:00:00','b')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "atomic lookback"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let path = def.to_str().unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "late-window",
        "--batch-size",
        "1",
        path,
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id,stamp,payload FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES (1,'2026-12-21 10:00:00','boundary'), (2,'2026-12-21 09:59:59','outside'), (3,'2026-12-21 12:00:00','same-time'), (30,'2026-12-21 12:30:00','new')",
        ],
    );
    run();
    let expected = "id,stamp,payload\n1,2026-12-21 10:00:00,boundary\n3,2026-12-21 12:00:00,same-time\n10,2026-12-21 12:00:00,a\n20,2026-12-21 12:00:00,b\n30,2026-12-21 12:30:00,new\n";
    assert_eq!(export(), expected);
    run();
    assert_eq!(export(), expected);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn sqlite_atomic_lookback_resume_after_kill(variable: &str) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-kill-{}-{variable}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00','a'), (20,'2026-12-21 12:00:00','b')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
name = "window kill"
[[steps]]
name = "input"
type = "db-input"
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = "output"
type = "db-output"
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "window-kill",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES (1,'2026-12-21 10:45:00','late1'), (5,'2026-12-21 11:01:00','late2'), (30,'2026-12-21 12:30:00','new')",
        ],
    );
    let count = export("SELECT COUNT(*) AS n FROM hoppin_recovery_commits");
    let sequence: u64 = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env(variable, &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before committed barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES (0,'2026-12-21 11:00:00','behind-page'), (40,'2026-12-21 13:00:00','after-upper')",
        ],
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        if variable == "HOPPIN_TEST_INCREMENTAL_PREPARED" {
            "id\n0\n1\n5\n10\n20\n30\n"
        } else {
            "id\n1\n5\n10\n20\n30\n"
        }
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id"),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_resumes_the_original_window_after_process_kill() {
    for variable in [
        "HOPPIN_TEST_INCREMENTAL_PREPARED",
        "HOPPIN_TEST_INCREMENTAL_COMMITTED",
    ] {
        sqlite_atomic_lookback_resume_after_kill(variable);
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_fixes_upper_bound_before_the_first_page() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "window-start",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let barrier = dir.join("window.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_COMMITTED", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "1")
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before window marker"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no window marker");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &["INSERT INTO source VALUES (2,'2026-12-21 13:00:00')"],
    );
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    assert_eq!(export(), "id\n1\n");
    run();
    assert_eq!(export(), "id\n1\n2\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_unsafe_inputs_before_writing() {
    for scenario in [
        "append",
        "no-key",
        "wrong-key",
        "null",
        "noncanonical",
        "numeric",
        "text-key",
        "changed-key",
    ] {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-window-unsafe-{}-{scenario}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        let target = if scenario == "no-key" {
            "CREATE TABLE target (id INTEGER, stamp TEXT)"
        } else {
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT)"
        };
        let value = match scenario {
            "null" => "NULL",
            "noncanonical" => "'2026-12-21T10:00:00'",
            "numeric" => "123",
            _ => "'2026-12-21 10:00:00'",
        };
        let source_type = if scenario == "numeric" {
            "INTEGER"
        } else {
            "TEXT"
        };
        let id_type = if scenario == "text-key" {
            "TEXT"
        } else {
            "INTEGER"
        };
        sql(
            &url,
            &[
                &format!("CREATE TABLE source (id {id_type} PRIMARY KEY, stamp {source_type})"),
                target,
                &format!("INSERT INTO source VALUES (1, {value})"),
            ],
        );
        let def = dir.join("pipeline.toml");
        let mode = if scenario == "append" {
            ""
        } else if scenario == "wrong-key" {
            "mode = 'upsert'\nkeys = ['stamp']"
        } else {
            "mode = 'upsert'\nkeys = ['id']"
        };
        let transform = if scenario == "changed-key" {
            "[[steps]]\nname = 'change'\ntype = 'map'\ncolumn = 'id'\nvalues = { '1' = '2' }\n"
        } else {
            ""
        };
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
{transform}
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
{mode}
"#
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "unsafe",
            "--batch-size",
            "1",
            def.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(1), "{scenario}: {out}{err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM target",
        ]);
        assert_eq!(code, Some(0), "{scenario}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n", "{scenario}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(feature = "fault-injection")]
fn live_atomic_lookback_recovers_across_a_window(
    url: String,
    label: &str,
    timestamp_type: &str,
    engine: &str,
    prepared: bool,
) {
    let stage = if prepared { "p" } else { "c" };
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-{label}-{stage}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_win_src_{stage}_{}", std::process::id());
    let target = format!("hoppin_win_dst_{stage}_{}", std::process::id());
    let job = format!("hoppin_win_job_{stage}_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (10,'2026-12-21 12:00:00','a'),(20,'2026-12-21 12:00:00','b')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[&format!(
            "INSERT INTO {source} VALUES (1,'2026-12-21 10:45:00','late1'),(5,'2026-12-21 11:01:00','late2'),(30,'2026-12-21 12:30:00','new')"
        )],
    );
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(job.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let count = export(&format!(
        "SELECT COUNT(*) AS n FROM hoppin_recovery_commits WHERE marker LIKE 'incremental:{digest}:%'"
    ));
    let sequence = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env(
            if prepared {
                "HOPPIN_TEST_INCREMENTAL_PREPARED"
            } else {
                "HOPPIN_TEST_INCREMENTAL_COMMITTED"
            },
            &barrier,
        )
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before committed barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &[&format!(
            "INSERT INTO {source} VALUES (0,'2026-12-21 11:00:00','behind-page'),(40,'2026-12-21 13:00:00','after-upper')"
        )],
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        if prepared {
            "id\n0\n1\n5\n10\n20\n30\n"
        } else {
            "id\n1\n5\n10\n20\n30\n"
        }
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    run();
    assert_eq!(
        export(&format!("SELECT id FROM {target} ORDER BY id")),
        "id\n0\n1\n5\n10\n20\n30\n40\n"
    );
    cleanup_atomic_job(&url, &job);
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_recovers_across_a_window() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        for prepared in [true, false] {
            live_atomic_lookback_recovers_across_a_window(
                url.clone(),
                "postgres",
                "TIMESTAMP",
                "",
                prepared,
            );
        }
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_recovers_across_a_window() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        for prepared in [true, false] {
            live_atomic_lookback_recovers_across_a_window(
                url.clone(),
                "mysql",
                "DATETIME",
                " ENGINE=InnoDB",
                prepared,
            );
        }
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_can_extend_an_existing_atomic_upsert() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-migrate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (10,'2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    let pipeline = format!(
        r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
    );
    std::fs::write(&def, &pipeline).unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "upgrade",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (1,'2026-12-21 11:00:00')"],
    );
    std::fs::write(
        &def,
        pipeline.replace(
            "incremental = 'stamp'",
            "incremental = 'stamp'\nlookback = '2h'",
        ),
    )
    .unwrap();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id\n1\n10\n");
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n2\n");
    // An empty source must complete the window without moving H backwards.
    // Deletions are not propagated; a later in-window row is still found.
    sql(&url, &["DELETE FROM source"]);
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (2,'2026-12-21 11:30:00')"],
    );
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id\n1\n2\n10\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rolls_back_a_failed_page_and_recovers() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-failed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL CHECK(payload <> 'bad'))",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','good'), (2,'2026-12-21 12:00:00','bad'), (3,'2026-12-21 12:00:00','good')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "failed-page",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    let export = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT id FROM target ORDER BY id",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    assert_eq!(export(), "id\n");
    sql(&url, &["UPDATE source SET payload = 'fixed' WHERE id = 2"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(), "id\n1\n2\n3\n");
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export(), "id\n1\n2\n3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_handles_late_composite_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-composite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (a INTEGER NOT NULL, b INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (a,b))",
            "CREATE TABLE target (a INTEGER NOT NULL, b INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (a,b))",
            "INSERT INTO source VALUES (1,1,'2026-12-21 12:00:00'),(1,3,'2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['a','b']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "composite",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES (1,2,'2026-12-21 12:00:00')"],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT a,b FROM target ORDER BY a,b",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "a,b\n1,1\n1,2\n1,3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_noninteger_storage_in_composite_key() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-storage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER NOT NULL, part INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (id,part))",
            "CREATE TABLE target (id INTEGER NOT NULL, part INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY (id,part))",
            "INSERT INTO source VALUES (1,'abc','2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id','part']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-storage",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("declared storage type"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn atomic_lookback_rejects_a_stale_writer(
    url: &str,
    label: &str,
    timestamp_type: &str,
    engine: &str,
    pause_after_read: bool,
) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-writers-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table_label = label.replace('-', "_");
    let source = format!("hoppin_writer_src_{table_label}_{}", std::process::id());
    let target = format!("hoppin_writer_dst_{table_label}_{}", std::process::id());
    let job = format!("hoppin_writer_job_{label}_{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {timestamp_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00','old'),(2,'2026-12-21 12:00:00','two')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let barrier = dir.join("committed.barrier");
    let release = dir.join("release");
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut stale = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(
                if pause_after_read {
                    "HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE"
                } else {
                    "HOPPIN_TEST_INCREMENTAL_COMMITTED"
                },
                &barrier,
            )
            .env(
                "HOPPIN_TEST_INCREMENTAL_SEQUENCE",
                if pause_after_read { "2" } else { "1" },
            )
            .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            stale.0.try_wait().unwrap().is_none(),
            "stale writer stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            stale.0.kill().unwrap();
            stale.0.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = 'new' WHERE id = 1")],
    );
    run();
    std::fs::write(&release, b"go").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let status = loop {
        if let Some(status) = stale.0.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            stale.0.kill().unwrap();
            stale.0.wait().unwrap();
            panic!("stale writer did not stop");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        !status.success(),
        "stale writer must fail on the committed sequence"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT id,payload FROM {target} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id,payload\n1,new\n2,two\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_rejects_stale_page_after_source_read() {
    let path =
        std::env::temp_dir().join(format!("hoppin-stale-page-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    atomic_lookback_rejects_a_stale_writer(&url, "sqlite-page", "TEXT", "", true);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_rejects_stale_page_after_source_read() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "postgres-page", "TIMESTAMP", "", true);
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_rejects_stale_page_after_source_read() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        atomic_lookback_rejects_a_stale_writer(
            &url,
            "mysql-page",
            "DATETIME",
            " ENGINE=InnoDB",
            true,
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_rejects_stale_writer() {
    let path = std::env::temp_dir().join(format!("hoppin-writers-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    atomic_lookback_rejects_a_stale_writer(&url, "sqlite", "TEXT", "", false);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_rejects_stale_writer() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "postgres", "TIMESTAMP", "", false);
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_rejects_stale_writer() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        atomic_lookback_rejects_a_stale_writer(&url, "mysql", "DATETIME", " ENGINE=InnoDB", false);
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_updates_only_changed_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-changes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT COLLATE NOCASE, magnitude REAL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT COLLATE NOCASE, magnitude REAL)",
            "CREATE TABLE audit (id INTEGER)",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO audit VALUES (NEW.id); END",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','a',1.0000000000000002)",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "changes",
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM audit",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    run();
    assert_eq!(count(), "n\n0\n");
    sql(
        &url,
        &["UPDATE source SET magnitude = 1.0000000000000004 WHERE id = 1"],
    );
    run();
    assert_eq!(count(), "n\n1\n");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT source.magnitude = target.magnitude AS same FROM source JOIN target USING (id)",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "same\n1\n");
    sql(&url, &["UPDATE source SET payload = 'A' WHERE id = 1"]);
    run();
    assert_eq!(count(), "n\n2\n");
    sql(&url, &["UPDATE source SET payload = NULL WHERE id = 1"]);
    run();
    run();
    assert_eq!(count(), "n\n3\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn live_atomic_lookback_updates_only_changed_values(url: &str, label: &str) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-changes-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_changes_src_{}", std::process::id());
    let target = format!("hoppin_changes_dst_{}", std::process::id());
    let audit = format!("hoppin_changes_audit_{}", std::process::id());
    let trigger = format!("hoppin_changes_trg_{}", std::process::id());
    let function = format!("hoppin_changes_fn_{}", std::process::id());
    let collation = format!("hoppin_changes_ci_{}", std::process::id());
    let is_pg = label == "postgres";
    let (time_type, payload_type, suffix) = if is_pg {
        sql(
            url,
            &[&format!(
                "CREATE COLLATION {collation} (provider = icu, locale = 'und-u-ks-level1', deterministic = false)"
            )],
        );
        ("TIMESTAMP", format!("TEXT COLLATE \"{collation}\""), "")
    } else {
        (
            "DATETIME",
            "VARCHAR(100) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci".to_owned(),
            " ENGINE=InnoDB",
        )
    };
    let number_type = if is_pg { "DOUBLE PRECISION" } else { "DOUBLE" };
    let extra = if is_pg {
        ", \"PAYLOAD\" DOUBLE PRECISION"
    } else {
        ""
    };
    let extra_value = if is_pg { ",0.0" } else { "" };
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {payload_type}, magnitude {number_type}{extra}){suffix}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {payload_type}, magnitude {number_type}{extra}){suffix}"
            ),
            &format!("CREATE TABLE {audit} (id INTEGER){suffix}"),
        ],
    );
    if is_pg {
        sql(
            url,
            &[
                &format!(
                    "CREATE FUNCTION {function}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN INSERT INTO {audit} VALUES (NEW.id); RETURN NEW; END $$"
                ),
                &format!(
                    "CREATE TRIGGER {trigger} AFTER UPDATE ON {target} FOR EACH ROW EXECUTE FUNCTION {function}()"
                ),
            ],
        );
    } else {
        sql(
            url,
            &[&format!(
                "CREATE TRIGGER {trigger} AFTER UPDATE ON {target} FOR EACH ROW INSERT INTO {audit} VALUES (NEW.id)"
            )],
        );
    }
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00','a',1.0000000000000002{extra_value})"
        )],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let job = format!("hoppin_changes_{label}_{}", std::process::id());
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {audit}"),
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    run();
    assert_eq!(count(), "n\n0\n");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET magnitude = 1.0000000000000004 WHERE id = 1"
        )],
    );
    run();
    assert_eq!(count(), "n\n1\n");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!(
            "SELECT CASE WHEN s.magnitude = t.magnitude THEN 1 ELSE 0 END AS same FROM {source} s JOIN {target} t ON s.id = t.id"
        ),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "same\n1\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = 'A' WHERE id = 1")],
    );
    run();
    assert_eq!(count(), "n\n2\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload = NULL WHERE id = 1")],
    );
    run();
    run();
    assert_eq!(count(), "n\n3\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
            &format!("DROP TABLE {audit}"),
        ],
    );
    if is_pg {
        sql(
            url,
            &[
                &format!("DROP FUNCTION {function}()"),
                &format!("DROP COLLATION {collation}"),
            ],
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_atomic_lookback_updates_only_changed_values() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        live_atomic_lookback_updates_only_changed_values(&url, "postgres");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_atomic_lookback_updates_only_changed_values() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        live_atomic_lookback_updates_only_changed_values(&url, "mysql");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn atomic_lookback_works_between_supported_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite_input = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_output = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut inputs = vec![("sqlite", sqlite_input.as_str(), "TEXT", "")];
    let mut outputs = vec![("sqlite", sqlite_output.as_str(), "TEXT", "")];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("postgres", url, "TIMESTAMP", ""));
        outputs.push(("postgres", url, "TIMESTAMP", ""));
    }
    if let Some(url) = mysql.as_deref() {
        inputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
        outputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
    }
    for (in_name, in_url, in_type, in_engine) in &inputs {
        for (out_name, out_url, out_type, out_engine) in &outputs {
            let label = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_mat_src_{label}");
            let target = format!("hoppin_mat_dst_{label}");
            let job = format!("hoppin_mat_job_{label}");
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {in_type} NOT NULL, payload TEXT NOT NULL){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES (10,'2026-12-21 12:00:00','a'),(20,'2026-12-21 12:00:00','b')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {out_type} NOT NULL, payload TEXT NOT NULL){out_engine}"
                )],
            );
            let def = dir.join(format!("{label}.toml"));
            std::fs::write(
                &def,
                format!(
                    r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{in_url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{out_url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
                ),
            )
            .unwrap();
            let args = [
                "run",
                "--atomic-incremental",
                &job,
                "--batch-size",
                "1",
                def.to_str().unwrap(),
            ];
            let run = || {
                let (code, out, err) = hoppin(&args);
                assert_eq!(code, Some(0), "{label}: {out}{err}");
            };
            run();
            sql(
                in_url,
                &[&format!(
                    "INSERT INTO {source} VALUES (1,'2026-12-21 10:00:00','boundary'),(2,'2026-12-21 09:59:59','outside'),(3,'2026-12-21 12:00:00','same'),(30,'2026-12-21 12:30:00','new')"
                )],
            );
            run();
            run();
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id FROM {target} ORDER BY id"),
            ]);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id\n1\n3\n10\n20\n30\n",
                "{label}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn live_atomic_lookback_rejects_timestamp_precision_loss(
    url: &str,
    label: &str,
    type_name: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-precision-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_precision_dst_{}", std::process::id());
    let job = format!("hoppin_precision_{label}_{}", std::process::id());
    sql(
        &input_url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00.123456789')",
        ],
    );
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {type_name} NOT NULL){engine}"
        )],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{input_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        &job,
        "--batch-size",
        "2",
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("lose fractional precision"), "{label}: {err}");
    let count = || {
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    assert_eq!(count(), "n\n0\n");
    sql(
        &input_url,
        &["UPDATE source SET stamp = '2026-12-21 12:00:00.123' WHERE id = 1"],
    );
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{label}: {out}{err}");
    assert_eq!(count(), "n\n1\n");
    sql(url, &[&format!("DROP TABLE {target}")]);
    let zone_type = if label == "postgres" {
        "TIMESTAMP WITH TIME ZONE"
    } else {
        "TIMESTAMP(3)"
    };
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {zone_type} NOT NULL){engine}"
        )],
    );
    let zone_job = format!("{job}_zone");
    let zone_args = [
        "run",
        "--atomic-incremental",
        &zone_job,
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&zone_args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("timezone-independent"), "{label}: {err}");
    assert_eq!(count(), "n\n0\n");
    sql(url, &[&format!("DROP TABLE {target}")]);
    sql(
        url,
        &[&format!(
            "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp VARCHAR(19) NOT NULL){engine}"
        )],
    );
    let text_job = format!("{job}_text");
    let text_args = [
        "run",
        "--atomic-incremental",
        &text_job,
        def.to_str().unwrap(),
    ];
    let (code, out, err) = hoppin(&text_args);
    assert_eq!(code, Some(1), "{label}: {out}{err}");
    assert!(err.contains("exceed its text length"), "{label}: {err}");
    assert_eq!(count(), "n\n0\n");
    cleanup_atomic_job(url, &job);
    cleanup_atomic_job(url, &zone_job);
    cleanup_atomic_job(url, &text_job);
    sql(url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_rejects_timestamp_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        live_atomic_lookback_rejects_timestamp_precision_loss(&url, "postgres", "TIMESTAMP(3)", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_atomic_lookback_rejects_timestamp_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        live_atomic_lookback_rejects_timestamp_precision_loss(
            &url,
            "mysql",
            "DATETIME(3)",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_atomic_lookback_checks_text_width_for_case_variant_column_names() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-column-case-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, STAMP VARCHAR(19) NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00.123')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "column-case",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("exceed its text length"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_preserves_distinct_text_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(id COLLATE BINARY))",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "text-keys",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES ('A ','2026-12-21 12:00:00','space')",
            "UPDATE source SET payload = 'lower2' WHERE id = 'a'",
        ],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,payload FROM target ORDER BY id COLLATE BINARY",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,payload\nA,upper\nA ,space\na,lower2\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_colliding_text_primary_key() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-text-unsafe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-collation",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("types or collations"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS n FROM target",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_lookback_text_keys_work_between_supported_databases() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-text-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input_sqlite = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let output_sqlite = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mut mysql_url = None;
    let mut inputs = vec![("sqlite", input_sqlite.as_str(), "TEXT", "TEXT")];
    let mut outputs = vec![(
        "sqlite",
        output_sqlite.as_str(),
        "TEXT",
        "TEXT COLLATE NOCASE",
    )];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\""));
        outputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\""));
    }
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        // Retain the URL for the duration of the matrix below.
        mysql_url = Some(url);
    }
    if let Some(url) = mysql_url.as_deref() {
        inputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
        ));
        outputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
        ));
    }
    for (in_name, in_url, in_time, in_key) in &inputs {
        for (out_name, out_url, out_time, out_key) in &outputs {
            let label = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_txt_src_{label}");
            let target = format!("hoppin_txt_dst_{label}");
            let job = format!("hoppin_txt_job_{label}");
            let in_engine = if *in_name == "mysql" {
                " ENGINE=InnoDB"
            } else {
                ""
            };
            let out_engine = if *out_name == "mysql" {
                " ENGINE=InnoDB"
            } else {
                ""
            };
            let target_pk = if *out_name == "sqlite" {
                "PRIMARY KEY(id COLLATE BINARY)"
            } else {
                "PRIMARY KEY(id)"
            };
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id {in_key} NOT NULL PRIMARY KEY, stamp {in_time} NOT NULL, payload TEXT NOT NULL){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id {out_key} NOT NULL, stamp {out_time} NOT NULL, payload TEXT NOT NULL, {target_pk}){out_engine}"
                )],
            );
            let def = dir.join(format!("{label}.toml"));
            std::fs::write(
                &def,
                format!(
                    r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{in_url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{out_url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
                ),
            )
            .unwrap();
            let args = [
                "run",
                "--atomic-incremental",
                &job,
                "--batch-size",
                "1",
                def.to_str().unwrap(),
            ];
            let run = || {
                let (code, out, err) = hoppin(&args);
                assert_eq!(code, Some(0), "{label}: {out}{err}");
            };
            run();
            sql(
                in_url,
                &[
                    &format!("INSERT INTO {source} VALUES ('A ','2026-12-21 12:00:00','space')"),
                    &format!("UPDATE {source} SET payload = 'lower2' WHERE id = 'a'"),
                ],
            );
            run();
            run();
            let order = match *out_name {
                "sqlite" => "id COLLATE BINARY",
                "postgres" => "id COLLATE \"C\"",
                _ => "BINARY id",
            };
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id,payload FROM {target} ORDER BY {order}"),
            ]);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id,payload\nA,upper\nA ,space\na,lower2\n",
                "{label}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_rejects_nondeterministic_text_primary_key() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-pg-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let target = format!("hoppin_txt_unsafe_{}", std::process::id());
    let collation = format!("hoppin_txt_ci_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE COLLATION {collation} (provider = icu, locale = 'und-u-ks-level1', deterministic = false)"
            ),
            &format!(
                "CREATE TABLE {target} (id TEXT COLLATE \"{collation}\" PRIMARY KEY, stamp TIMESTAMP NOT NULL)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "bad-pg-collation",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("types or collations"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP COLLATION {collation}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_lookback_rejects_colliding_text_primary_keys() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-mysql-text-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00'),('a','2026-12-21 12:00:00')",
        ],
    );
    for (label, collation) in [("case", "utf8mb4_0900_ai_ci"), ("space", "utf8mb4_bin")] {
        let target = format!("hoppin_txt_unsafe_{label}_{}", std::process::id());
        sql(
            &url,
            &[&format!(
                "CREATE TABLE {target} (id VARCHAR(128) CHARACTER SET utf8mb4 COLLATE {collation} PRIMARY KEY, stamp DATETIME NOT NULL) ENGINE=InnoDB"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
            ),
        )
        .unwrap();
        let (code, out, err) =
            hoppin(&["run", "--atomic-incremental", label, def.to_str().unwrap()]);
        assert_eq!(code, Some(1), "{label}: {out}{err}");
        assert!(err.contains("types or collations"), "{label}: {err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{label}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
        sql(&url, &[&format!("DROP TABLE {target}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_atomic_lookback_text_keys_resume_after_process_kill() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-text-kill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "CREATE TABLE target (id TEXT COLLATE NOCASE NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(id COLLATE BINARY))",
            "INSERT INTO source VALUES ('b','2026-12-21 12:00:00'),('d','2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "text-kill",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "INSERT INTO source VALUES ('A','2026-12-21 11:00:00'),('a','2026-12-21 11:01:00'),('z','2026-12-21 12:30:00')",
        ],
    );
    let count = export("SELECT COUNT(*) AS n FROM hoppin_recovery_commits");
    let sequence = count.lines().nth(1).unwrap().parse::<u64>().unwrap() + 2;
    let barrier = dir.join("committed.barrier");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_COMMITTED", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", sequence.to_string())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "child stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    sql(
        &url,
        &["INSERT INTO source VALUES ('0','2026-12-21 11:00:00'),('Z','2026-12-21 13:00:00')"],
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\nA\na\nb\nd\nz\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\n0\nA\nZ\na\nb\nd\nz\n"
    );
    run();
    assert_eq!(
        export("SELECT id FROM target ORDER BY id COLLATE BINARY"),
        "id\n0\nA\nZ\na\nb\nd\nz\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_handles_mixed_composite_primary_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (code TEXT NOT NULL, seq INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(code,seq))",
            "CREATE TABLE target (code TEXT NOT NULL, seq INTEGER NOT NULL, stamp TEXT NOT NULL, PRIMARY KEY(code,seq))",
            "INSERT INTO source VALUES ('A',2,'2026-12-21 12:00:00'),('a',1,'2026-12-21 12:00:00')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['code','seq']
"#
        ),
    )
    .unwrap();
    let args = [
        "run",
        "--atomic-incremental",
        "mixed-keys",
        "--batch-size",
        "1",
        def.to_str().unwrap(),
    ];
    let run = || {
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["INSERT INTO source VALUES ('A',1,'2026-12-21 12:00:00'),('a',0,'2026-12-21 12:00:00')"],
    );
    run();
    run();
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT code,seq FROM target ORDER BY code COLLATE BINARY,seq",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "code,seq\nA,1\nA,2\na,0\na,1\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn atomic_lookback_uses_full_secondary_unique_keys() {
    let dir = std::env::temp_dir().join(format!("hoppin-window-unique-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_output = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    sql(
        &input,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00','upper'),('a','2026-12-21 12:00:00','lower')",
        ],
    );
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut outputs = vec![(
        "sqlite",
        sqlite_output.as_str(),
        "TEXT",
        "TEXT COLLATE NOCASE",
        "",
    )];
    if let Some(url) = postgres.as_deref() {
        outputs.push(("postgres", url, "TIMESTAMP", "TEXT COLLATE \"C\"", ""));
    }
    if let Some(url) = mysql.as_deref() {
        outputs.push((
            "mysql",
            url,
            "DATETIME",
            "VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin",
            " ENGINE=InnoDB",
        ));
    }
    for (label, url, time_type, key_type, engine) in outputs {
        let target = format!("hoppin_unique_dst_{label}_{}", std::process::id());
        let index = format!("hoppin_unique_idx_{label}_{}", std::process::id());
        let job = format!("hoppin_unique_job_{label}_{}", std::process::id());
        sql(
            url,
            &[&format!(
                "CREATE TABLE {target} (code {key_type} NOT NULL, stamp {time_type} NOT NULL, payload TEXT NOT NULL){engine}"
            )],
        );
        let indexed = if label == "sqlite" {
            "code COLLATE BINARY"
        } else {
            "code"
        };
        sql(
            url,
            &[&format!(
                "CREATE UNIQUE INDEX {index} ON {target} ({indexed})"
            )],
        );
        let def = dir.join(format!("{label}.toml"));
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{input}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
            ),
        )
        .unwrap();
        let args = [
            "run",
            "--atomic-incremental",
            &job,
            "--batch-size",
            "1",
            def.to_str().unwrap(),
        ];
        let run = || {
            let (code, out, err) = hoppin(&args);
            assert_eq!(code, Some(0), "{label}: {out}{err}");
        };
        run();
        run();
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            url,
            "--query",
            &format!("SELECT COUNT(*) AS n FROM {target}"),
        ]);
        assert_eq!(code, Some(0), "{label}: {out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n2\n", "{label}");
        cleanup_atomic_job(url, &job);
        sql(url, &[&format!("DROP TABLE {target}")]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_atomic_lookback_rejects_partial_or_wrong_unique_indexes() {
    for scenario in ["partial", "wrong-columns", "unsafe-collation"] {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-window-index-{}-{scenario}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        sql(
            &url,
            &[
                "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
                "CREATE TABLE target (code TEXT NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
                "INSERT INTO source VALUES ('A','2026-12-21 12:00:00',1),('a','2026-12-21 12:00:00',1)",
            ],
        );
        let index = match scenario {
            "partial" => "CREATE UNIQUE INDEX unique_key ON target(code) WHERE active = 1",
            "wrong-columns" => "CREATE UNIQUE INDEX unique_key ON target(code,active)",
            _ => "CREATE UNIQUE INDEX unique_key ON target(code COLLATE NOCASE)",
        };
        sql(&url, &[index]);
        let def = dir.join("pipeline.toml");
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['code']
"#
            ),
        )
        .unwrap();
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "bad-index",
            def.to_str().unwrap(),
        ]);
        assert_eq!(code, Some(1), "{scenario}: {out}{err}");
        assert!(err.contains("full unique index"), "{scenario}: {err}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM target",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn postgres_atomic_lookback_rejects_partial_unique_index() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-window-partial-pg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_partial_dst_{}", std::process::id());
    let index = format!("hoppin_partial_idx_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL, active INTEGER NOT NULL)",
            "INSERT INTO source VALUES ('A','2026-12-21 12:00:00',1)",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {target} (code TEXT COLLATE \"C\" NOT NULL, stamp TIMESTAMP NOT NULL, active INTEGER NOT NULL)"
            ),
            &format!("CREATE UNIQUE INDEX {index} ON {target}(code) WHERE active = 1"),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "partial-pg",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mysql_atomic_lookback_rejects_prefix_unique_index() {
    let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
        return;
    };
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-prefix-mysql-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("source.sqlite").display());
    let target = format!("hoppin_prefix_dst_{}", std::process::id());
    let index = format!("hoppin_prefix_idx_{}", std::process::id());
    sql(
        &source_url,
        &[
            "CREATE TABLE source (code TEXT PRIMARY KEY NOT NULL, stamp TEXT NOT NULL)",
            "INSERT INTO source VALUES ('A1','2026-12-21 12:00:00'),('A2','2026-12-21 12:00:00')",
        ],
    );
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {target} (code VARCHAR(128) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_bin NOT NULL, stamp DATETIME NOT NULL) ENGINE=InnoDB"
            ),
            &format!("CREATE UNIQUE INDEX {index} ON {target}(code(1))"),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{source_url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['code']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "prefix-mysql",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(&url, &[&format!("DROP TABLE {target}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_does_not_confuse_case_variant_unique_columns() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "hoppin-window-pg-case-index-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_case_src_{}", std::process::id());
    let target = format!("hoppin_case_dst_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (\"KEY\" TEXT COLLATE \"C\" PRIMARY KEY, \"key\" TEXT NOT NULL, stamp TIMESTAMP NOT NULL)"
            ),
            &format!(
                "CREATE TABLE {target} (\"KEY\" TEXT COLLATE \"C\" NOT NULL, \"key\" TEXT UNIQUE NOT NULL, stamp TIMESTAMP NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES ('A','x','2026-12-21 12:00:00'),('a','y','2026-12-21 12:00:00')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['KEY']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "pg-case-index",
        def.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("full unique index"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_atomic_lookback_uses_exact_case_for_timestamp_precision() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir =
        std::env::temp_dir().join(format!("hoppin-window-pg-case-time-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_case_time_src_{}", std::process::id());
    let target = format!("hoppin_case_time_dst_{}", std::process::id());
    let job = format!("hoppin_case_time_job_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp TIMESTAMP(6) NOT NULL, \"STAMP\" TIMESTAMP(6) NOT NULL)"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, \"STAMP\" TIMESTAMP(6) NOT NULL, stamp TIMESTAMP(3) NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 12:00:00.123456','2026-12-21 12:00:00')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def.to_str().unwrap()]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("lose fractional precision"), "{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target}"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    cleanup_atomic_job(&url, &job);
    sql(
        &url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_reconciliation_repairs_old_rows_without_advancing_watermark() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_insert AFTER INSERT ON target BEGIN INSERT INTO changes VALUES ('insert'); END",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','newest'),(3,'2026-12-21 10:00:00','deleted')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let run = || {
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "reconcile",
            "--batch-size",
            "1",
            def,
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    let export = |query: &str| {
        let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
        assert_eq!(code, Some(0), "{out}{err}");
        out.replace("\r\n", "\n")
    };
    run();
    sql(
        &url,
        &[
            "DELETE FROM changes",
            "UPDATE source SET payload = 'fixed' WHERE id = 1",
            "INSERT INTO source VALUES (4,'2026-12-21 07:30:00',NULL)",
            "DELETE FROM source WHERE id = 3",
        ],
    );
    let report1 = dir.join("missing1.csv");
    let report2 = dir.join("missing2.csv");
    let args = [
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        report1.to_str().unwrap(),
        "--json",
        def,
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    let result: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["missing"], 1);
    assert_eq!(
        std::fs::read_to_string(&report1)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    assert_eq!(
        export("SELECT id,payload FROM target ORDER BY id"),
        "id,payload\n1,fixed\n2,newest\n3,deleted\n4,\n"
    );
    assert_eq!(
        export("SELECT operation,COUNT(*) AS n FROM changes GROUP BY operation ORDER BY operation"),
        "operation,n\ninsert,1\nupdate,1\n"
    );
    sql(&url, &["DELETE FROM changes"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(format!("{out}{err}").contains("already exists"));
    assert_eq!(export("SELECT COUNT(*) AS n FROM changes"), "n\n0\n");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        report2.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(export("SELECT COUNT(*) AS n FROM changes"), "n\n0\n");
    sql(
        &url,
        &["INSERT INTO source VALUES (5,'2026-12-21 09:00:00','outside')"],
    );
    run();
    assert_eq!(
        export("SELECT COUNT(*) AS n FROM target WHERE id = 5"),
        "n\n0\n"
    );
    sql(&url, &["DELETE FROM source"]);
    let empty_report = dir.join("missing-empty.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "reconcile",
        "--reconcile",
        "--missing-keys",
        empty_report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
        4
    );
    assert_eq!(export("SELECT COUNT(*) AS n FROM target"), "n\n4\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_reconciliation_range_does_not_report_keys_moved_outside_range() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-range-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 08:30:00','moved'),(3,'2026-12-21 08:45:00','deleted'),(4,'2026-12-21 12:00:00','latest')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "range", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='fixed' WHERE id=1",
            "UPDATE source SET stamp='2026-12-21 12:30:00' WHERE id=2",
            "DELETE FROM source WHERE id=3",
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "range",
        "--reconcile",
        "--reconcile-from",
        "2026-12-21 08:00:00",
        "--reconcile-until",
        "2026-12-21 09:00:00",
        "--missing-keys",
        report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let result: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["missing"], 1);
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,stamp,payload FROM target WHERE id IN (1,2) ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,stamp,payload\n1,2026-12-21 08:00:00,fixed\n2,2026-12-21 08:30:00,moved\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_repairs_old_rows(url: &str, label: &str, time_type: &str, engine: &str) {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rec_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rec_dst_{label}_{}", std::process::id());
    let target_payload = if label == "pg" {
        "VARCHAR(128)"
    } else {
        "TEXT"
    };
    let job = format!("reconcile-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload {target_payload}){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest'),(3,'2026-12-21 10:00:00','deleted')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[
            &format!("UPDATE {source} SET payload='fixed' WHERE id=1"),
            &format!("INSERT INTO {source} VALUES (4,'2026-12-21 07:30:00',NULL)"),
            &format!("DELETE FROM {source} WHERE id=3"),
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        "--json",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
        1
    );
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "id\n3\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT id,payload FROM {target} ORDER BY id"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "id,payload\n1,fixed\n2,latest\n3,deleted\n4,\n"
    );
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_repairs_old_rows() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_repairs_old_rows(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_repairs_old_rows() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_repairs_old_rows(&url, "mysql", "DATETIME", " ENGINE=InnoDB");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_survives_kill_before_and_after_commit() {
    for (label, variable) in [
        ("before", "HOPPIN_TEST_INCREMENTAL_PREPARED"),
        ("after", "HOPPIN_TEST_INCREMENTAL_COMMITTED"),
    ] {
        let dir =
            std::env::temp_dir().join(format!("hoppin-rec-kill-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
        sql(
            &url,
            &[
                "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
                "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
                "CREATE TABLE changes (operation TEXT NOT NULL)",
                "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
                "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')",
            ],
        );
        let def = dir.join("pipeline.toml");
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
            ),
        )
        .unwrap();
        let def = def.to_str().unwrap();
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", "kill-reconcile", def]);
        assert_eq!(code, Some(0), "{out}{err}");
        sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
        let report = dir.join("missing.csv");
        let barrier = dir.join("barrier");
        let args = [
            "run",
            "--atomic-incremental",
            "kill-reconcile",
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            def,
        ];
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(variable, &barrier)
            .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !barrier.exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "child stopped before {label} barrier"
            );
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("no {label} barrier");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(
            !report.exists(),
            "report must not be published before process completes"
        );
        let query = || {
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                &url,
                "--query",
                "SELECT payload FROM target WHERE id=1",
            ]);
            assert_eq!(code, Some(0), "{out}{err}");
            out.replace("\r\n", "\n")
        };
        assert_eq!(
            query(),
            if label == "before" {
                "payload\nold\n"
            } else {
                "payload\nfixed\n"
            }
        );
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(query(), "payload\nfixed\n");
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n"
        );
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &url,
            "--query",
            "SELECT COUNT(*) AS n FROM changes",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(out.replace("\r\n", "\n"), "n\n1\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn sqlite_reconciliation_rolls_back_output_error_and_does_not_publish_report() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL CHECK(payload <> 'bad'))",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','good')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "fail-reconcile", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='bad' WHERE id=1",
            "UPDATE source SET payload='changed' WHERE id=2",
        ],
    );
    let report = dir.join("missing.csv");
    let args = [
        "run",
        "--atomic-incremental",
        "fail-reconcile",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT id,payload FROM target ORDER BY id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "id,payload\n1,old\n2,good\n");
    sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
    let (code, out, err) = hoppin(&args);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(report.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_rejects_stale_snapshot_after_incremental_commit() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "INSERT INTO source VALUES (1,'2026-12-21 12:00:00','old')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let run = || {
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", "stale-reconcile", def]);
        assert_eq!(code, Some(0), "{out}{err}");
    };
    run();
    sql(
        &url,
        &["UPDATE source SET payload='intermediate' WHERE id=1"],
    );
    let report = dir.join("missing.csv");
    let barrier = dir.join("barrier");
    let release = dir.join("release");
    let args = [
        "run",
        "--atomic-incremental",
        "stale-reconcile",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
        .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "reconcile stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no reconcile barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    sql(
        &url,
        &["UPDATE source SET stamp='2026-12-21 13:00:00',payload='new' WHERE id=1"],
    );
    run();
    std::fs::write(release, b"go").unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT payload FROM target WHERE id=1",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nnew\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "fault-injection")]
fn server_reconciliation_kill(url: &str, label: &str, time_type: &str, engine: &str) {
    for (stage, variable) in [
        ("before", "HOPPIN_TEST_INCREMENTAL_PREPARED"),
        ("after", "HOPPIN_TEST_INCREMENTAL_COMMITTED"),
    ] {
        let dir =
            std::env::temp_dir().join(format!("hoppin-rec-{label}-{stage}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = format!("hoppin_rec_src_{label}_{stage}_{}", std::process::id());
        let target = format!("hoppin_rec_dst_{label}_{stage}_{}", std::process::id());
        let job = format!("reconcile-{label}-{stage}-{}", std::process::id());
        sql(
            url,
            &[
                &format!(
                    "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
                ),
                &format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT){engine}"
                ),
                &format!(
                    "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')"
                ),
            ],
        );
        let def = dir.join("pipeline.toml");
        std::fs::write(
            &def,
            format!(
                r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
            ),
        )
        .unwrap();
        let def = def.to_str().unwrap();
        let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
        assert_eq!(code, Some(0), "{out}{err}");
        sql(
            url,
            &[&format!("UPDATE {source} SET payload='fixed' WHERE id=1")],
        );
        let report = dir.join("missing.csv");
        let barrier = dir.join("barrier");
        let args = [
            "run",
            "--atomic-incremental",
            &job,
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            def,
        ];
        let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .env(variable, &barrier)
            .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !barrier.exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "child stopped before {stage} barrier"
            );
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("no {stage} barrier");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!report.exists());
        let query = || {
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                url,
                "--query",
                &format!("SELECT payload FROM {target} WHERE id=1"),
            ]);
            assert_eq!(code, Some(0), "{out}{err}");
            out.replace("\r\n", "\n")
        };
        assert_eq!(
            query(),
            if stage == "before" {
                "payload\nold\n"
            } else {
                "payload\nfixed\n"
            }
        );
        let (code, out, err) = hoppin(&args);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(query(), "payload\nfixed\n");
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n"
        );
        cleanup_atomic_job(url, &job);
        sql(
            url,
            &[
                &format!("DROP TABLE {target}"),
                &format!("DROP TABLE {source}"),
            ],
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn postgres_reconciliation_survives_kill_before_and_after_commit() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_kill(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn mysql_reconciliation_survives_kill_before_and_after_commit() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_kill(&url, "mysql", "DATETIME", " ENGINE=InnoDB");
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn sqlite_reconciliation_preserves_composite_text_keys_and_transforms() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-composite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (part TEXT NOT NULL COLLATE BINARY, id INTEGER NOT NULL, stamp TEXT NOT NULL, payload TEXT, PRIMARY KEY(part,id))",
            "CREATE TABLE target (part TEXT NOT NULL COLLATE BINARY, id INTEGER NOT NULL, stamp TEXT NOT NULL, payload TEXT, PRIMARY KEY(part,id))",
            "INSERT INTO source VALUES ('A',1,'2026-12-21 08:00:00','old'),('a',1,'2026-12-21 08:00:00','old'),('A ',1,'2026-12-21 12:00:00','old')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'mapping'
type = 'map'
column = 'payload'
values = {{ fixed = 'mapped' }}
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['part', 'id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "composite", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "UPDATE source SET payload='fixed' WHERE part='A'",
            "DELETE FROM source WHERE part='a'",
        ],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "composite",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(report)
            .unwrap()
            .replace("\r\n", "\n"),
        "part,id\na,1\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT part,id,payload FROM target ORDER BY part,id",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "part,id,payload\nA,1,mapped\nA ,1,old\na,1,old\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reconciliation_repairs_across_supported_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-reconcile-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite_in = format!("sqlite://{}?mode=rwc", dir.join("input.sqlite").display());
    let sqlite_out = format!("sqlite://{}?mode=rwc", dir.join("output.sqlite").display());
    let postgres = std::env::var("HOPPIN_TEST_POSTGRES_URL").ok();
    let mysql = std::env::var("HOPPIN_TEST_MYSQL_URL").ok();
    let mut inputs = vec![("sqlite", sqlite_in.as_str(), "TEXT", "")];
    let mut outputs = vec![("sqlite", sqlite_out.as_str(), "TEXT", "")];
    if let Some(url) = postgres.as_deref() {
        inputs.push(("pg", url, "TIMESTAMP", ""));
        outputs.push(("pg", url, "TIMESTAMP", ""));
    }
    if let Some(url) = mysql.as_deref() {
        inputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
        outputs.push(("mysql", url, "DATETIME", " ENGINE=InnoDB"));
    }
    for (in_name, in_url, in_type, in_engine) in &inputs {
        for (out_name, out_url, out_type, out_engine) in &outputs {
            let tag = format!("{in_name}_{out_name}_{}", std::process::id());
            let source = format!("hoppin_rmx_src_{tag}");
            let target = format!("hoppin_rmx_dst_{tag}");
            let job = format!("reconcile-matrix-{tag}");
            sql(
                in_url,
                &[
                    &format!(
                        "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {in_type} NOT NULL, payload TEXT){in_engine}"
                    ),
                    &format!(
                        "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest'),(3,'2026-12-21 10:00:00','deleted')"
                    ),
                ],
            );
            sql(
                out_url,
                &[&format!(
                    "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {out_type} NOT NULL, payload TEXT){out_engine}"
                )],
            );
            let def = dir.join(format!("{tag}.toml"));
            std::fs::write(
                &def,
                format!(
                    r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{in_url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{out_url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
                ),
            )
            .unwrap();
            let def = def.to_str().unwrap();
            let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            sql(
                in_url,
                &[
                    &format!("UPDATE {source} SET payload='fixed' WHERE id=1"),
                    &format!("INSERT INTO {source} VALUES (4,'2026-12-21 07:30:00',NULL)"),
                    &format!("DELETE FROM {source} WHERE id=3"),
                ],
            );
            let report = dir.join(format!("{tag}.csv"));
            let (code, out, err) = hoppin(&[
                "run",
                "--atomic-incremental",
                &job,
                "--reconcile",
                "--missing-keys",
                report.to_str().unwrap(),
                "--json",
                def,
            ]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
                1,
                "{tag}"
            );
            assert_eq!(
                std::fs::read_to_string(report)
                    .unwrap()
                    .replace("\r\n", "\n"),
                "id\n3\n",
                "{tag}"
            );
            let (code, out, err) = hoppin(&[
                "db",
                "export",
                "--url",
                out_url,
                "--query",
                &format!("SELECT id,payload FROM {target} ORDER BY id"),
            ]);
            assert_eq!(code, Some(0), "{tag}: {out}{err}");
            assert_eq!(
                out.replace("\r\n", "\n"),
                "id,payload\n1,fixed\n2,latest\n3,deleted\n4,\n",
                "{tag}"
            );
            cleanup_atomic_job(out_url, &job);
            sql(out_url, &[&format!("DROP TABLE {target}")]);
            sql(in_url, &[&format!("DROP TABLE {source}")]);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sqlite_reconciliation_handles_ten_thousand_rows_and_repeat_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_insert AFTER INSERT ON target BEGIN INSERT INTO changes VALUES ('insert'); END",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10003) INSERT INTO source SELECT x, CASE WHEN x=10003 THEN '2026-12-21 12:00:00' ELSE '2026-12-21 08:00:00' END, 'old' FROM n",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "large-reconcile",
        "--batch-size",
        "127",
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[
            "DELETE FROM changes",
            "UPDATE source SET payload='fixed' WHERE id BETWEEN 1 AND 10",
            "INSERT INTO source VALUES (10004,'2026-12-21 07:00:00',NULL)",
            "DELETE FROM source WHERE id=50",
        ],
    );
    for attempt in 0..2 {
        let report = dir.join(format!("missing-{attempt}.csv"));
        let (code, out, err) = hoppin(&[
            "run",
            "--atomic-incremental",
            "large-reconcile",
            "--reconcile",
            "--missing-keys",
            report.to_str().unwrap(),
            "--json",
            def,
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&out).unwrap()["missing"],
            1
        );
        assert_eq!(
            std::fs::read_to_string(report)
                .unwrap()
                .replace("\r\n", "\n"),
            "id\n50\n"
        );
    }
    let query = "SELECT (SELECT COUNT(*) FROM target) AS total, (SELECT COUNT(*) FROM target WHERE payload='fixed') AS fixed, (SELECT COUNT(*) FROM target WHERE id=10004 AND payload IS NULL) AS inserted, (SELECT COUNT(*) FROM changes WHERE operation='update') AS updates, (SELECT COUNT(*) FROM changes WHERE operation='insert') AS inserts";
    let (code, out, err) = hoppin(&["db", "export", "--url", &url, "--query", query]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        out.replace("\r\n", "\n"),
        "total,fixed,inserted,updates,inserts\n10004,10,1,10,1\n"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT COUNT(*) AS mismatch FROM source s LEFT JOIN target t ON s.id=t.id WHERE t.id IS NULL OR s.stamp IS NOT t.stamp OR s.payload IS NOT t.payload",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "mismatch\n0\n");
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_decimal_precision_loss(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir =
        std::env::temp_dir().join(format!("hoppin-rec-decimal-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rec_dec_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rec_dec_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-decimal-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(12,3) NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(12,2) NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.230),(2,'2026-12-21 12:00:00',2.000)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (3,'2026-12-21 12:15:00',1.234)"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(
        code,
        Some(1),
        "lossy incremental decimal must fail: {out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target} WHERE id=3"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount=1.230 WHERE id=3")],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount=1.234 WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy decimal must fail before commit: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.23\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_decimal_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_decimal_precision_loss(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_decimal_precision_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_decimal_precision_loss(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[test]
fn postgres_to_sqlite_reconciliation_rejects_binary_precision_loss() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-rec-binary-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sqlite = format!("sqlite://{}?mode=rwc", dir.join("target.sqlite").display());
    let source = format!("hoppin_rec_bin_src_{}", std::process::id());
    sql(
        &url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp TIMESTAMP NOT NULL, amount DECIMAL(20,4) NOT NULL)"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.2500),(2,'2026-12-21 12:00:00',2.0000)"
            ),
        ],
    );
    sql(
        &sqlite,
        &[
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, amount NUMERIC(20,4) NOT NULL)",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{sqlite}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "binary-loss", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        &url,
        &[&format!(
            "UPDATE {source} SET amount=12345678901234.5678 WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "binary-loss",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "SQLite binary loss must fail: {out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &sqlite,
        "--query",
        "SELECT amount FROM target WHERE id=1",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.25\n");
    sql(&url, &[&format!("DROP TABLE {source}")]);
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_float_loss(
    url: &str,
    label: &str,
    time_type: &str,
    float_type: &str,
    lossy: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-float-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rf_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rf_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-float-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount DECIMAL(20,4) NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount {float_type} NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',1.5000),(2,'2026-12-21 12:00:00',2.0000)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount={lossy} WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy floating-point output must fail: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n1.5\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_float32_and_float64_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_float_loss(&url, "pg32", "TIMESTAMP", "REAL", "1.1000", "");
        server_reconciliation_rejects_float_loss(
            &url,
            "pg64",
            "TIMESTAMP",
            "DOUBLE PRECISION",
            "12345678901234.5678",
            "",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_float32_and_float64_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_float_loss(
            &url,
            "my32",
            "DATETIME",
            "FLOAT",
            "1.1000",
            " ENGINE=InnoDB",
        );
        server_reconciliation_rejects_float_loss(
            &url,
            "my64",
            "DATETIME",
            "DOUBLE",
            "12345678901234.5678",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_timestamp_to_date_loss(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-date-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rd_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rd_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-date-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_time {time_type} NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_time DATE NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','2026-12-20 00:00:00'),(2,'2026-12-21 12:00:00','2026-12-20 00:00:00')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "INSERT INTO {source} VALUES (3,'2026-12-21 12:30:00','2026-12-20 12:34:56')"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(
        code,
        Some(1),
        "lossy incremental date conversion must fail: {out}{err}"
    );
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT COUNT(*) AS n FROM {target} WHERE id=3"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "n\n0\n");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_time='2026-12-20 00:00:00' WHERE id=3"
        )],
    );
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_time='2026-12-20 12:34:56' WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "lossy timestamp-to-date output must fail: {out}{err}"
    );
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT event_time FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "event_time\n2026-12-20\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_timestamp_to_date_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_timestamp_to_date_loss(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_timestamp_to_date_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_timestamp_to_date_loss(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn sqlite_reconciliation_reports_post_commit_publish_failure_and_retries_safely() {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-publish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE target (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE changes (operation TEXT NOT NULL)",
            "CREATE TRIGGER target_update AFTER UPDATE ON target BEGIN INSERT INTO changes VALUES ('update'); END",
            "INSERT INTO source VALUES (1,'2026-12-21 08:00:00','old'),(2,'2026-12-21 12:00:00','latest')",
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = 'source'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = 'target'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", "publish-failure", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(&url, &["UPDATE source SET payload='fixed' WHERE id=1"]);
    let report = dir.join("missing.csv");
    let barrier = dir.join("barrier");
    let release = dir.join("release");
    let args = [
        "run",
        "--atomic-incremental",
        "publish-failure",
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .env("HOPPIN_TEST_INCREMENTAL_BEFORE_WRITE", &barrier)
        .env("HOPPIN_TEST_INCREMENTAL_SEQUENCE", "3")
        .env("HOPPIN_TEST_INCREMENTAL_RELEASE", &release)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !barrier.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "reconcile stopped before barrier"
        );
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no reconcile barrier");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::write(&report, b"other data").unwrap();
    std::fs::write(release, b"go").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("reconciliation committed"));
    assert_eq!(std::fs::read(&report).unwrap(), b"other data");
    let second = dir.join("missing-retry.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        "publish-failure",
        "--reconcile",
        "--missing-keys",
        second.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        &url,
        "--query",
        "SELECT (SELECT payload FROM target WHERE id=1) AS payload, (SELECT COUNT(*) FROM changes) AS n",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload,n\nfixed,1\n");
    std::fs::remove_dir_all(dir).unwrap();
}

fn server_reconciliation_rejects_integer_range_loss(
    url: &str,
    label: &str,
    time_type: &str,
    target_type: &str,
    lossy: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-int-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table_label = label.replace('-', "_");
    let source = format!("hoppin_ri_src_{table_label}_{}", std::process::id());
    let target = format!("hoppin_ri_dst_{table_label}_{}", std::process::id());
    let job = format!("reconcile-int-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount BIGINT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, amount {target_type} NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',10),(2,'2026-12-21 12:00:00',20)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET amount={lossy} WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "out-of-range integer must fail: {out}{err}");
    assert!(err.contains("out of range"), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT amount FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "amount\n10\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_integer_range_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "pg",
            "TIMESTAMP",
            "SMALLINT",
            "40000",
            "",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_integer_range_loss() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "my-small",
            "DATETIME",
            "SMALLINT",
            "40000",
            " ENGINE=InnoDB",
        );
        server_reconciliation_rejects_integer_range_loss(
            &url,
            "my-unsigned",
            "DATETIME",
            "INT UNSIGNED",
            "-1",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_implicit_numeric_date(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-cast-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_cast_src_{label}_{}", std::process::id());
    let target = format!("hoppin_cast_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-cast-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_day BIGINT){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, event_day DATE){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00',NULL),(2,'2026-12-21 12:00:00',NULL)"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!(
            "UPDATE {source} SET event_day=20261220 WHERE id=1"
        )],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "implicit numeric-to-date conversion must fail: {out}{err}"
    );
    assert!(err.contains("incompatible typed value"), "{out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT event_day FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "event_day\n\"\"\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_implicit_numeric_date() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_implicit_numeric_date(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_implicit_numeric_date() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_implicit_numeric_date(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}

fn server_reconciliation_rejects_fixed_char_padding(
    url: &str,
    label: &str,
    time_type: &str,
    engine: &str,
) {
    let dir = std::env::temp_dir().join(format!("hoppin-rec-char-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = format!("hoppin_rc_src_{label}_{}", std::process::id());
    let target = format!("hoppin_rc_dst_{label}_{}", std::process::id());
    let job = format!("reconcile-char-{label}-{}", std::process::id());
    sql(
        url,
        &[
            &format!(
                "CREATE TABLE {source} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload TEXT NOT NULL){engine}"
            ),
            &format!(
                "CREATE TABLE {target} (id INTEGER PRIMARY KEY, stamp {time_type} NOT NULL, payload CHAR(4) NOT NULL){engine}"
            ),
            &format!(
                "INSERT INTO {source} VALUES (1,'2026-12-21 08:00:00','ABCD'),(2,'2026-12-21 12:00:00','EFGH')"
            ),
        ],
    );
    let def = dir.join("pipeline.toml");
    std::fs::write(
        &def,
        format!(
            r#"
[[steps]]
name = 'input'
type = 'db-input'
url = '{url}'
table = '{source}'
incremental = 'stamp'
lookback = '2h'
[[steps]]
name = 'output'
type = 'db-output'
url = '{url}'
table = '{target}'
mode = 'upsert'
keys = ['id']
"#
        ),
    )
    .unwrap();
    let def = def.to_str().unwrap();
    let (code, out, err) = hoppin(&["run", "--atomic-incremental", &job, def]);
    assert_eq!(code, Some(0), "{out}{err}");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='x' WHERE id=1")],
    );
    let report = dir.join("missing.csv");
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(1), "fixed-width padding must fail: {out}{err}");
    assert!(!report.exists());
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT payload FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nABCD\n");
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='ABC ' WHERE id=1")],
    );
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(
        code,
        Some(1),
        "trailing spaces must fail closed: {out}{err}"
    );
    assert!(!report.exists());
    sql(
        url,
        &[&format!("UPDATE {source} SET payload='WXYZ' WHERE id=1")],
    );
    let (code, out, err) = hoppin(&[
        "run",
        "--atomic-incremental",
        &job,
        "--reconcile",
        "--missing-keys",
        report.to_str().unwrap(),
        def,
    ]);
    assert_eq!(code, Some(0), "fixed-width value should load: {out}{err}");
    let (code, out, err) = hoppin(&[
        "db",
        "export",
        "--url",
        url,
        "--query",
        &format!("SELECT payload FROM {target} WHERE id=1"),
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(out.replace("\r\n", "\n"), "payload\nWXYZ\n");
    cleanup_atomic_job(url, &job);
    sql(
        url,
        &[
            &format!("DROP TABLE {target}"),
            &format!("DROP TABLE {source}"),
        ],
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn postgres_reconciliation_rejects_fixed_char_padding() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") {
        server_reconciliation_rejects_fixed_char_padding(&url, "pg", "TIMESTAMP", "");
    } else {
        eprintln!("skipping: HOPPIN_TEST_POSTGRES_URL is not set");
    }
}

#[test]
fn mysql_reconciliation_rejects_fixed_char_padding() {
    if let Ok(url) = std::env::var("HOPPIN_TEST_MYSQL_URL") {
        server_reconciliation_rejects_fixed_char_padding(
            &url,
            "mysql",
            "DATETIME",
            " ENGINE=InnoDB",
        );
    } else {
        eprintln!("skipping: HOPPIN_TEST_MYSQL_URL is not set");
    }
}
