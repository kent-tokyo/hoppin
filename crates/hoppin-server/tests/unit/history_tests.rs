use super::*;
use crate::pipeline::{Field, Step};

#[test]
fn a_password_written_into_a_step_is_not_kept() {
    let mut p = sample();
    p.steps = vec![Step {
        name: "dir".into(),
        ty: "ldap-input".into(),
        fields: vec![Field {
            key: "password".into(),
            value: "\"s3cret\"".into(),
        }],
    }];
    let kept = without_passwords(&p);
    assert_eq!(kept.steps[0].fields[0].value, "\"${LDAP_PASSWORD}\"");
}

fn sample() -> Pipeline {
    Pipeline {
        name: "売上".into(),
        parameters: vec![("DB_URL".into(), "postgres://app:s3cret@db/sales".into())],
        steps: vec![Step {
            name: "読込".into(),
            ty: "db-input".into(),
            fields: vec![
                Field {
                    key: "url".into(),
                    value: "\"mysql://root:pw@localhost:3306/x\"".into(),
                },
                Field {
                    key: "query".into(),
                    value: "\"SELECT 1\"".into(),
                },
            ],
        }],
        ..Pipeline::default()
    }
}

#[test]
fn secret_parameters_are_not_kept() {
    let p = Pipeline {
        parameters: [
            ("API_TOKEN", "abc"),
            ("DB_PASSWORD", "${OTHER_PASSWORD}"),
            ("SORT_KEY", "name"),
            ("TOKEN_URL", "https://a.test/token"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec(),
        ..Pipeline::default()
    };
    let kept: Vec<String> = without_passwords(&p)
        .parameters
        .into_iter()
        .map(|(_, v)| v)
        .collect();
    assert_eq!(
        kept,
        ["", "${OTHER_PASSWORD}", "name", "https://a.test/token"]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn history_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = default_path(dir.path());
    Store::open(&path, 0).await.unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[test]
fn passwords_are_masked() {
    assert_eq!(
        mask_urls("postgres://app:s3cret@db/sales"),
        "postgres://app:***@db/sales"
    );
    assert_eq!(
        mask_urls("\"mysql://root:p@ss@h:1/x\" and https://example.com/a"),
        "\"mysql://root:***@h:1/x\" and https://example.com/a"
    );
    assert_eq!(
        mask_urls("postgres://app:${DB_PASSWORD}@db/x"),
        "postgres://app:${DB_PASSWORD}@db/x"
    );
    assert_eq!(mask_urls("sqlite://売上.db"), "sqlite://売上.db");
    assert_eq!(
        mask_urls("clickhouse://app:ab/cd@h:8123/db"),
        "clickhouse://app:***@h:8123/db"
    );
    assert_eq!(
        mask_urls("neo4j+https://neo4j:a/b?c@h/db"),
        "neo4j+https://neo4j:***@h/db"
    );
    let p = without_passwords(&sample());
    assert_eq!(p.parameters[0].1, "postgres://app:***@db/sales");
    assert_eq!(
        p.steps[0].fields[0].value,
        "\"mysql://root:***@localhost:3306/x\""
    );
    assert_eq!(p.steps[0].fields[1].value, "\"SELECT 1\"");
}

#[tokio::test]
async fn runs_survive_reopening_and_expire() {
    let dir = tempfile::tempdir().unwrap();
    let path = default_path(dir.path());
    let s = Store::open(&path, 90).await.unwrap();
    let now = now_millis();
    let old = s
        .begin(&sample(), now - 91 * 86_400_000, &Origin::default())
        .await
        .unwrap();
    s.finish(old, &RunAnswer::default()).await.unwrap();
    let id = s
        .begin(
            &sample(),
            now,
            &Origin {
                trigger: Some("schedule 毎朝".into()),
                ..Origin::default()
            },
        )
        .await
        .unwrap();
    let done = s
        .begin(
            &sample(),
            now,
            &Origin {
                again_of: Some(id),
                started_by: Some("tanaka".into()),
                file: Some("a.toml".into()),
                ..Origin::default()
            },
        )
        .await
        .unwrap();
    s.finish(
        done,
        &RunAnswer {
            read: 3,
            written: 2,
            millis: 40,
            ..RunAnswer::default()
        },
    )
    .await
    .unwrap();
    drop(s);

    let s = Store::open(&path, 90).await.unwrap();
    let list = s.list(10).await.unwrap();
    // The 91-day-old run is gone; the newest comes first.
    assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), [done, id]);
    assert_eq!(list[0].again_of, Some(id));
    assert_eq!(list[0].started_by.as_deref(), Some("tanaka"));
    let ids = |l: Vec<Record>| l.iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(ids(s.of_files(10, None).await.unwrap()), [done]);
    assert!(s.of_files(10, Some(id)).await.unwrap().is_empty());
    assert_eq!(list[1].trigger.as_deref(), Some("schedule 毎朝"));
    assert_eq!(list[0].answer.as_ref().unwrap().written, 2);
    assert_eq!(list[0].version, version(&sample()));
    // A run that was going when the server stopped is marked so.
    let stopped = list[1].answer.as_ref().unwrap().problem.as_ref().unwrap();
    assert!(stopped.message.contains("stopped"), "{}", stopped.message);
    // What is kept has no password.
    let kept = s.pipeline(id).await.unwrap().unwrap();
    assert_eq!(kept.parameters[0].1, "postgres://app:***@db/sales");
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(6).any(|w| w == b"s3cret"));
}
