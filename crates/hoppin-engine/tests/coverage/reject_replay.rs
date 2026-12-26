//! A prepared run with a rejected row: paging, correcting and refusals.

use hoppin_db::Db;
use hoppin_engine::definition::parse;
use hoppin_engine::recovery::{self, RejectReplaySession};
use hoppin_engine::runner::RunOptions;

fn block<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn correct_a_rejected_row() {
    let dir = std::env::temp_dir().join(format!("hoppin-rejrep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.join("data.db").display().to_string().replace('\\', "/")
    );
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute("CREATE TABLE r (id INTEGER PRIMARY KEY)")
            .await
            .unwrap();
    });
    std::fs::write(dir.join("in.csv"), "id\n1\nbad\n").unwrap();
    let def = parse(
        r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "cast"
type = "cast"
columns = { id = "integer" }
[[steps]]
name = "sort"
type = "sort"
columns = ["id"]
[[steps]]
name = "out"
type = "db-output"
url = "${DB}"
table = "r"
[[hops]]
from = "in"
to = "cast"
[[hops]]
from = "cast"
to = "out"
[[hops]]
from = "cast"
to = "sort"
"#,
    )
    .unwrap();
    // The extra hop to `sort` leaves the path with two branches.
    let mut single = def.clone();
    single.steps.retain(|s| s.name != "sort");
    single.hops.retain(|h| h.to != "sort");
    let options = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        ..RunOptions::default()
    };
    let run_dir = dir.join("run");
    let prepared = recovery::prepare_captured_run(&single, &options, &run_dir).unwrap();
    assert_eq!(prepared.rejected, 1);

    let connections = std::collections::HashMap::from([("out".to_string(), url.clone())]);
    let session = RejectReplaySession::open(&run_dir, &single, &options).unwrap();
    assert!(!session.is_empty());
    assert_eq!(session.len(), 1);
    assert!(session.page(0, 0).is_err());
    assert_eq!(session.page(0, 10).unwrap().len(), 1);
    assert!(session.page(1, 10).unwrap().is_empty());
    let fix = vec![("id".to_string(), "7".to_string())];
    assert!(session.correct(1, &[], false).is_err());
    assert!(session.correct(9, &fix, false).is_err());
    let dup = [fix[0].clone(), fix[0].clone()];
    assert!(session.correct(1, &dup, false).is_err());
    let nocol = [("zz".to_string(), "1".to_string())];
    assert!(session.correct(1, &nocol, false).is_err());
    let still_bad = [("id".to_string(), "x".to_string())];
    assert!(session.correct(1, &still_bad, false).is_err());
    session.correct(1, &fix, false).unwrap();
    // The original output must be committed before a correction is.
    assert!(session.correct(1, &fix, true).is_err());
    recovery::apply_captured_run(&run_dir, &connections).unwrap();
    assert_eq!(
        recovery::remaining_rejections(&run_dir, &connections).unwrap(),
        1
    );
    session.correct(1, &fix, true).unwrap();
    session.correct(1, &fix, true).unwrap();
    assert!(session.resolved().unwrap().contains(&1));
    assert_eq!(
        recovery::remaining_rejections(&run_dir, &connections).unwrap(),
        0
    );
    let other = std::collections::HashMap::from([("out".to_string(), "sqlite://x".to_string())]);
    assert!(recovery::resolved_rejections(&run_dir, &other).is_err());
    assert!(recovery::resolved_rejections(&run_dir, &Default::default()).is_err());

    // A changed manifest ends the session.
    let ready = run_dir.join("ready.json");
    let mut text = std::fs::read(&ready).unwrap();
    text.push(b' ');
    std::fs::write(&ready, text).unwrap();
    assert!(session.resolved().is_err());
    assert!(session.correct(1, &fix, false).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
