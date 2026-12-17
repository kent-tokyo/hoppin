//! Runs started from the editor are written to the history file.

use std::time::Duration;

use hoppin_server::history::{self, Store};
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
}
