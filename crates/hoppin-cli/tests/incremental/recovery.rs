//! Recoverable runs, rejected-row replay and batch replay, including process kills.

use std::process::Command;

use crate::common::hoppin;
use crate::support::sql;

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
