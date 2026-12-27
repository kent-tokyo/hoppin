use super::*;

#[test]
fn values_come_from_secrets_then_parameters() {
    let req = DbRequest {
        url: "${DWH_URL}".into(),
        parameters: vec![
            (
                "DWH_URL".into(),
                "postgres://etl:${DWH_PASSWORD}@${DWH_HOST:-localhost}/dwh".into(),
            ),
            ("DWH_HOST".into(), "db.internal".into()),
        ],
        secrets: vec![("DWH_PASSWORD".into(), "pa:ss".into())],
    };
    assert_eq!(
        resolve(&req).unwrap(),
        "postgres://etl:pa:ss@db.internal/dwh"
    );
    let req = DbRequest {
        url: "postgres://etl:${NO_SUCH_PASSWORD_X}@h/d".into(),
        ..DbRequest::default()
    };
    assert_eq!(resolve(&req).unwrap_err(), ["NO_SUCH_PASSWORD_X"]);
}

#[tokio::test]
async fn snowflake_uses_the_named_connection() {
    let a = test(DbRequest {
        url: "snowflake://hoppintestunset".into(),
        ..DbRequest::default()
    })
    .await;
    assert!(!a.ok);
    assert!(
        a.error
            .as_deref()
            .is_some_and(|e| e.contains("HOPPIN_SNOWFLAKE_HOPPINTESTUNSET_")),
        "{:?}",
        a.error
    );
}

#[tokio::test]
async fn sqlite_lists_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let url = format!("sqlite:{}?mode=rwc", path.display());
    let mut db = Db::connect(&url).await.unwrap();
    db.execute("CREATE TABLE 売上 (id INTEGER); CREATE VIEW v AS SELECT 1")
        .await
        .unwrap();
    drop(db);
    let a = test(DbRequest {
        url,
        ..DbRequest::default()
    })
    .await;
    assert!(a.ok, "{:?}", a.error);
    assert_eq!(a.dialect.as_deref(), Some("SQLite"));
    assert_eq!(a.tables, ["v", "売上"]);

    let a = test(DbRequest {
        url: "db2://x".into(),
        ..DbRequest::default()
    })
    .await;
    assert!(!a.ok);
    assert!(a.error.unwrap().contains("unsupported"));
}
