//! Runs started from the editor are written to the history file.

use std::time::Duration;

use hoppin_server::history::{self, Store};
use hoppin_server::schedule::{self, At, CatchUp, ScheduleRequest, When};
use hoppin_server::{pipeline, run};

const SRC: &str = r#"
name = "売上"

[parameters]
DB_URL = "postgres://app:s3cret@db/x"

[[steps]]
name = "読込"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn runs_go_to_the_history_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "a,b\n1,2\n3,4\n").unwrap();
    let path = history::default_path(dir.path());
    history::install(Store::open(&path, 30).await.unwrap()).unwrap();

    let p = pipeline::parse_text(SRC).pipeline.unwrap();
    let secrets = vec![(
        "DB_URL".to_string(),
        "postgres://app:typed-secret@db/x".to_string(),
    )];
    let id = run::start(p, secrets, dir.path().to_path_buf()).await;
    // The history file is written just after the run ends.
    let mut entry = None;
    for _ in 0..500 {
        let list = run::history().await;
        assert_eq!(list.store.as_ref().unwrap().keep_days, 30);
        let e = list.runs.into_iter().find(|e| e.id == id).unwrap();
        if e.done {
            entry = Some(e);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let entry = entry.expect("the run ends");
    assert!(entry.ok, "{:?}", entry.problem);
    assert_eq!((entry.read, entry.written), (2, 2));

    // Read back from the file itself, as after a restart.
    let s = Store::open(&path, 30).await.unwrap();
    let r = s.list(10).await.unwrap();
    assert_eq!(r[0].id, id);
    assert_eq!(r[0].answer.as_ref().unwrap().written, 2);
    let kept = s.pipeline(id).await.unwrap().unwrap();
    assert_eq!(kept.parameters[0].1, "postgres://app:***@db/x");
    let raw = std::fs::read(&path).unwrap();
    for secret in [b"s3cret".as_slice(), b"typed-secret".as_slice()] {
        assert!(!raw.windows(secret.len()).any(|w| w == secret));
    }

    // A schedule, due two days from now, starts the same pipeline.
    let p = pipeline::parse_text(SRC).pipeline.unwrap();
    let sch = schedule::save(ScheduleRequest {
        limit: Default::default(),
        id: None,
        name: "毎朝".into(),
        enabled: true,
        when: When::Day {
            at: At::Time {
                time: "07:30".into(),
            },
        },
        catch_up: CatchUp::Once,
        pipeline: Some(p),
    })
    .await
    .unwrap();
    assert!(sch.next_at.unwrap() > history::now_millis());
    let later = history::now_millis() + 2 * 86_400_000;
    let started = schedule::tick(later, dir.path()).await.unwrap();
    assert_eq!(started.len(), 1);
    let mut trigger = None;
    for _ in 0..500 {
        let e = run::history()
            .await
            .runs
            .into_iter()
            .find(|e| e.id == started[0])
            .unwrap();
        if e.done {
            assert!(e.ok, "{:?}", e.problem);
            trigger = e.trigger;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(trigger.as_deref(), Some("毎朝"));
    let listed = schedule::list().await.unwrap();
    assert_eq!(listed[0].last_run, Some(started[0]));
    assert!(listed[0].next_at.unwrap() > later);
    // Two days late: the missed mornings were caught up with that one run.
    let missed = listed[0].missed.as_ref().unwrap();
    assert!(missed.count >= 2, "{missed:?}");
    assert_eq!(missed.run, Some(started[0]));
    // Not due again until then; off: never.
    assert!(schedule::tick(later, dir.path()).await.unwrap().is_empty());
    schedule::save(ScheduleRequest {
        limit: Default::default(),
        id: Some(sch.id),
        name: "毎朝".into(),
        enabled: false,
        when: sch.when.clone(),
        catch_up: CatchUp::Once,
        pipeline: None,
    })
    .await
    .unwrap();
    assert!(
        schedule::tick(later * 2, dir.path())
            .await
            .unwrap()
            .is_empty()
    );
    let kept = schedule::pipeline(sch.id).await.unwrap().unwrap();
    assert_eq!(kept.parameters[0].1, "postgres://app:***@db/x");
    assert!(schedule::delete(sch.id).await.unwrap());
    assert!(schedule::list().await.unwrap().is_empty());
}
