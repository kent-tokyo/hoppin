use super::*;
fn import_options(version: &str) -> Import {
    Import {
        reference: "Products".into(),
        version: version.into(),
        name: Some("products.csv".into()),
        header: Some("yes".into()),
        ..Default::default()
    }
}
#[tokio::test]
async fn immutable_catalog_retries_conflicts_and_reopens_without_expiring_old_versions() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("products.csv");
    std::fs::write(&p, "id,price\n001,12.30\n002,\n").unwrap();
    let v = import_file(d.path(), &p, &import_options("v1"), "author").unwrap();
    assert_eq!(v.rows, 2);
    assert!(v.columns.iter().all(|c| c.data_type == "string"));
    let s = Store::open(&d.path().join("history.db"), 1).await.unwrap();
    let first = s.reference_save(&v).await.unwrap().unwrap();
    let mut retry = v.clone();
    retry.created_by = "retry".into();
    assert_eq!(
        s.reference_save(&retry).await.unwrap().unwrap().created_by,
        "author"
    );
    let mut conflict = v.clone();
    conflict.sha256 = "0".repeat(64);
    assert!(s.reference_save(&conflict).await.unwrap().is_none());
    let p2 = import_file(d.path(), &p, &import_options("v2"), "new").unwrap();
    assert_ne!(v.sha256, p2.sha256);
    assert!(s.reference_save(&p2).await.unwrap().is_some());
    assert_eq!(s.reference_list(None).await.unwrap().len(), 2);
    let preview = preview_file(d.path(), first).unwrap();
    assert_eq!(preview.sample[0][0], Some("001".into()));
    s.pool.close().await;
    drop(s);
    let s = Store::open(&d.path().join("history.db"), 1).await.unwrap();
    assert_eq!(
        s.reference_get("Products", "v1")
            .await
            .unwrap()
            .unwrap()
            .sha256,
        v.sha256
    );
}
#[tokio::test]
async fn concurrent_version_registrations_have_one_winner() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("data.csv");
    std::fs::write(&p, "id\n001\n").unwrap();
    let v = import_file(d.path(), &p, &import_options("v1"), "a").unwrap();
    let mut other = v.clone();
    other.sha256 = "1".repeat(64);
    let s = Store::open(&d.path().join("history.db"), 0).await.unwrap();
    let (a, b) = tokio::join!(s.reference_save(&v), s.reference_save(&other));
    assert_eq!(
        [a.unwrap().is_some(), b.unwrap().is_some()]
            .into_iter()
            .filter(|v| *v)
            .count(),
        1
    );
}
#[test]
fn failed_import_has_no_blob_and_existing_snapshots_require_identity_and_valid_footer() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("input.csv");
    std::fs::write(&p, "id,price\n001,12.30\n002,9,extra\n").unwrap();
    assert!(import_file(d.path(), &p, &import_options("v1"), "a").is_err());
    assert_eq!(
        std::fs::read_dir(d.path().join(".hoppin/references/blobs"))
            .unwrap()
            .count(),
        0
    );
    std::fs::write(&p, "id,price\n001,12.30\n").unwrap();
    let v = import_file(d.path(), &p, &import_options("v1"), "a").unwrap();
    let mut q = import_options("v1");
    q.name = Some("master.hoppin-ref".into());
    let copy = import_file(d.path(), &d.path().join(&v.file), &q, "b").unwrap();
    assert_eq!(copy.sha256, v.sha256);
    q.version = "v2".into();
    assert!(import_file(d.path(), &d.path().join(&v.file), &q, "b").is_err());
}
#[test]
fn excel_import_uses_existing_typed_reader_and_preview_detects_modification() {
    let d = tempfile::tempdir().unwrap();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/excel/report_layout.xlsx");
    let q = Import {
        reference: "Workbook".into(),
        version: "v1".into(),
        name: Some("layout.xlsx".into()),
        ..Default::default()
    };
    let v = import_file(d.path(), &p, &q, "a").unwrap();
    assert!(v.rows > 0);
    assert!(!preview_file(d.path(), v.clone()).unwrap().sample.is_empty());
    let path = d.path().join(&v.file);
    history::restrict(&path, 0o600).unwrap();
    std::fs::write(path, "modified").unwrap();
    assert!(preview_file(d.path(), v).is_err());
}
#[cfg(unix)]
#[test]
fn storage_rejects_symlink_directories() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), d.path().join(".hoppin")).unwrap();
    assert!(blob_dir(d.path()).is_err());
}
#[tokio::test]
async fn non_admin_cannot_manage_preview_or_download_reference_data() {
    let who = Who(Some(crate::users::User {
        name: "operator".into(),
        admin: false,
        roles: vec![],
        must_change: false,
    }));
    assert_eq!(
        list(Extension(who.clone()), Query(Selection::default()))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(Extension(who.clone()), Query(Selection::default()))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        preview(Extension(who.clone()), Query(Selection::default()))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        download(Extension(who.clone()), Query(Selection::default()))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        import(Extension(who), Query(Import::default()), Body::empty())
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}
#[tokio::test]
async fn runtime_reference_provenance_survives_history_reopen() {
    use hoppin_engine::runner::{self, RunOptions};
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("products.csv");
    std::fs::write(&p, "id\n001\n").unwrap();
    let v = import_file(d.path(), &p, &import_options("v1"), "author").unwrap();
    let def=hoppin_engine::definition::parse(&format!("[[steps]]\nname='master'\ntype='reference-input'\nfile='{}'\nreference='Products'\nversion='v1'\nsha256='{}'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'",v.file,v.sha256)).unwrap();
    let result = runner::run(
        &def,
        &RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    )
    .unwrap();
    let answer = crate::run::RunAnswer {
        references: result.references,
        ..Default::default()
    };
    let db = d.path().join("history.db");
    let store = Store::open(&db, 0).await.unwrap();
    let pipeline = crate::pipeline::parse_text(&def.to_toml())
        .pipeline
        .unwrap();
    let id = store
        .begin(
            &pipeline,
            history::now_millis(),
            &history::Origin::default(),
        )
        .await
        .unwrap();
    store.finish(id, &answer).await.unwrap();
    store.pool.close().await;
    drop(store);
    let store = Store::open(&db, 0).await.unwrap();
    let restored = store.answer(id).await.unwrap().unwrap();
    assert_eq!(restored.references, answer.references);
    assert!(restored.references[0].data.complete);
}
