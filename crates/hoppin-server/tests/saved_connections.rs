//! Connections saved for reuse, and passwords kept in the credential store
//! (an in-memory one here).

use std::time::Duration;

use hoppin_server::connections::{self, SaveRequest};
use hoppin_server::history::{self, Store};
use hoppin_server::{pipeline, run, secret};

#[tokio::test(flavor = "multi_thread")]
async fn saved_connections_and_kept_passwords() {
    secret::use_memory();
    let dir = tempfile::tempdir().unwrap();
    history::install(
        Store::open(&history::default_path(dir.path()), 30)
            .await
            .unwrap(),
    )
    .unwrap();

    // Saved without the password; the password goes to the store.
    let saved = connections::save(SaveRequest {
        name: "SALES".into(),
        url: "postgres://app:${SALES_PASSWORD}@db/sales".into(),
        password: Some("pa:ss".into()),
    })
    .await
    .unwrap();
    assert!(saved.password_kept);
    assert_eq!(secret::get("SALES_PASSWORD").as_deref(), Some("pa:ss"));
    // A password written into the URL is not saved.
    let other = connections::save(SaveRequest {
        name: "DWH".into(),
        url: "mysql://root:typed@dwh/x".into(),
        password: None,
    })
    .await
    .unwrap();
    assert_eq!(other.url, "mysql://root:***@dwh/x");
    assert!(!other.password_kept);
    let lib = connections::list().await.unwrap();
    assert!(lib.keychain);
    let names: Vec<_> = lib.connections.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["DWH", "SALES"]);
    let raw = std::fs::read(history::default_path(dir.path())).unwrap();
    assert!(!raw.windows(5).any(|w| w == b"pa:ss"));
    assert!(!raw.windows(5).any(|w| w == b"typed"));
    assert!(
        connections::save(SaveRequest {
            name: "売上".into(),
            url: "sqlite:x.db".into(),
            password: None,
        })
        .await
        .is_err()
    );

    // "" forgets the password; deleting forgets it too.
    connections::save(SaveRequest {
        name: "DWH".into(),
        url: "mysql://root@dwh/x".into(),
        password: Some("p2".into()),
    })
    .await
    .unwrap();
    assert!(
        connections::save(SaveRequest {
            name: "DWH".into(),
            url: "mysql://root@dwh/x".into(),
            password: Some(String::new()),
        })
        .await
        .unwrap()
        .password_kept
        .eq(&false)
    );
    assert!(connections::delete("SALES").await.unwrap());
    assert!(secret::get("SALES_PASSWORD").is_none());
    assert!(!connections::delete("SALES").await.unwrap());

    // A run gets a kept password nobody typed.
    secret::set("OUT_KEY", "abc").unwrap();
    std::fs::write(dir.path().join("in.csv"), "a\n1\n").unwrap();
    let p = pipeline::parse_text(
        r#"
name = "鍵"

[parameters]
OUT_KEY = ""

[[steps]]
name = "読込"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out_${OUT_KEY}.csv"
"#,
    )
    .pipeline
    .unwrap();
    let id = run::start(p, Vec::new(), dir.path().to_path_buf()).await;
    for _ in 0..100 {
        if run::status(id).await.is_some_and(|s| s.answer.is_some()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let a = run::status(id).await.unwrap().answer.unwrap();
    assert!(a.problem.is_none(), "{:?}", a.problem);
    assert!(dir.path().join("out_abc.csv").exists());
}
