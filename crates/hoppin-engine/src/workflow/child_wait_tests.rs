use super::*;
use std::sync::mpsc;

#[test]
fn detached_returns_before_child_and_child_continues() {
    let (release, released) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let result = child_task(Some(None), None, None, move || {
        released.recv().unwrap();
        done.send(()).unwrap();
        Ok(())
    })
    .unwrap();
    assert!(result.is_none());
    assert!(finished.try_recv().is_err());
    release.send(()).unwrap();
    finished.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn timeout_stops_child_before_reporting_failure() {
    let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let child_token = token.clone();
    let (done, finished) = mpsc::channel();
    let result = child_task(
        Some(Some(Duration::from_millis(30))),
        Some(token),
        None,
        move || {
            while !child_token.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::yield_now();
            }
            done.send(()).unwrap();
            Ok(())
        },
    );
    assert!(result.unwrap_err().contains("did not finish"));
    finished.try_recv().unwrap();
}

#[test]
fn parent_cancel_stops_timed_child_without_cancelling_other_runs() {
    let parent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let child = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let child_flag = child.clone();
    let result = child_task(
        Some(Some(Duration::from_secs(2))),
        Some(child.clone()),
        Some(parent),
        move || {
            while !child_flag.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::yield_now();
            }
            Ok(())
        },
    );
    assert!(result.unwrap_err().contains("cancelled"));
    assert!(child.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn waited_children_propagate_results_and_errors() {
    assert_eq!(child_task(None, None, None, || Ok(42)).unwrap(), Some(42));
    assert_eq!(
        child_task(
            Some(Some(Duration::from_secs(2))),
            Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                false
            ))),
            None,
            || Ok(42)
        )
        .unwrap(),
        Some(42)
    );
    assert_eq!(
        child_task(
            Some(Some(Duration::from_secs(2))),
            Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                false
            ))),
            None,
            || Err::<(), _>("failure".into())
        )
        .unwrap_err(),
        "failure"
    );
}

#[test]
fn timed_out_child_cannot_write_after_failure_branch() {
    let dir = std::env::temp_dir().join(format!("hoppin-child-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("child.toml"),
        r#"
[[actions]]
name = "delay"
type = "wait"
seconds = 1
[[actions]]
name = "late"
type = "create-file"
file = "late.txt"
[[hops]]
from = "delay"
to = "late"
"#,
    )
    .unwrap();
    let parent = parse(
        r#"
[[actions]]
name = "child"
type = "workflow"
file = "child.toml"
timeout-ms = 30
[[actions]]
name = "failed"
type = "create-file"
file = "failure.txt"
[[hops]]
from = "child"
to = "failed"
when = "failure"
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = run(&parent, &opts).unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert!(dir.join("failure.txt").exists());
    assert!(!dir.join("late.txt").exists());
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!dir.join("late.txt").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timed_out_pipeline_does_not_publish_output() {
    let dir = std::env::temp_dir().join(format!("hoppin-pipeline-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("input.csv"), "value\n1\n").unwrap();
    std::fs::write(
        dir.join("pipeline.toml"),
        r#"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "delay"
type = "delay"
millis = 1000
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
"#,
    )
    .unwrap();
    let parent = parse(
        r#"
[[actions]]
name = "child"
type = "pipeline"
file = "pipeline.toml"
timeout-ms = 30
[[actions]]
name = "failed"
type = "create-file"
file = "failure.txt"
[[hops]]
from = "child"
to = "failed"
when = "failure"
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = run(&parent, &opts).unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert!(dir.join("failure.txt").exists());
    assert!(!dir.join("output.csv").exists());
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!dir.join("output.csv").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timed_workflow_cancels_cooperative_detached_grandchild() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-grandchild-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("grand.toml"),
        r#"
[[actions]]
name = "started"
type = "create-file"
file = "started.txt"
[[actions]]
name = "delay"
type = "wait"
seconds = 1
[[actions]]
name = "late"
type = "create-file"
file = "late.txt"
[[hops]]
from = "started"
to = "delay"
[[hops]]
from = "delay"
to = "late"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("middle.toml"),
        r#"
[[actions]]
name = "detached"
type = "workflow"
file = "grand.toml"
wait = false
[[actions]]
name = "delay"
type = "wait"
seconds = 5
[[hops]]
from = "detached"
to = "delay"
"#,
    )
    .unwrap();
    let parent = parse(
        r#"
[[actions]]
name = "timed"
type = "workflow"
file = "middle.toml"
timeout-ms = 500
[[actions]]
name = "after-failure"
type = "wait"
seconds = 2
[[hops]]
from = "timed"
to = "after-failure"
when = "failure"
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = run(&parent, &opts).unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert!(dir.join("started.txt").exists(), "grandchild did not start");
    assert!(
        !dir.join("late.txt").exists(),
        "cancelled grandchild wrote output"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn workflow_wait_settings_round_trip() {
    let input = r#"name = "wait"
[[actions]]
name = "child"
type = "pipeline"
file = "child.toml"
timeout-ms = "${TIMEOUT}"
"#;
    let parsed = parse(input).unwrap();
    assert!(
        matches!(&parsed.actions[0].kind, ActionKind::Pipeline { wait: ChildWait::Timeout(v), .. } if v == "${TIMEOUT}")
    );
    let encoded = parsed.to_toml();
    assert_eq!(parse(&encoded).unwrap(), parsed);
    let detached = input.replace("timeout-ms = \"${TIMEOUT}\"", "wait = false");
    let parsed = parse(&detached).unwrap();
    assert!(matches!(
        &parsed.actions[0].kind,
        ActionKind::Pipeline {
            wait: ChildWait::Detached,
            ..
        }
    ));
    assert_eq!(parse(&parsed.to_toml()).unwrap(), parsed);
    let invalid = input.replace(
        "timeout-ms = \"${TIMEOUT}\"",
        "wait = false\ntimeout-ms = 20",
    );
    assert!(parse(&invalid).is_err());
}
