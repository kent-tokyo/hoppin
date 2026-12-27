use super::*;
#[test]
fn stage_locations_reject_unsafe_paths() {
    assert!(
        StageLocation::parse("@DB.PUBLIC.STAGE/folder/a-1", "s3://bucket/root/folder/a-1").is_ok()
    );
    for stage in [
        "@S;DROP",
        "@S/folder/../other",
        "@S//a",
        "@S/a'",
        "@S/--comment",
        "@S
FROM @OTHER",
        "@~",
    ] {
        assert!(
            StageLocation::parse(stage, "s3://bucket/a").is_err(),
            "{stage}"
        );
    }
    for url in [
        "https://bucket/a",
        "s3://",
        "s3://bucket/a/../b",
        "s3://bucket/a?x=1",
        "s3://Bucket/path",
    ] {
        assert!(StageLocation::parse("@S", url).is_err(), "{url}");
    }
}

#[test]
fn stage_location_must_match_snowflake_url() {
    struct Describe(Option<Vec<String>>);
    impl hoppin_snowflake::Executor for Describe {
        async fn execute(&mut self, _: &str) -> Result<(), hoppin_snowflake::exec::ExecError> {
            unreachable!()
        }
        async fn execute_bound(
            &mut self,
            _: &str,
            _: Vec<Option<String>>,
        ) -> Result<(), hoppin_snowflake::exec::ExecError> {
            unreachable!()
        }
        async fn query_i64(&mut self, _: &str) -> Result<i64, hoppin_snowflake::exec::ExecError> {
            unreachable!()
        }
        async fn query_strings(
            &mut self,
            sql: &str,
        ) -> Result<Option<Vec<String>>, hoppin_snowflake::exec::ExecError> {
            assert!(sql.starts_with("DESCRIBE STAGE DB.PUBLIC.S ->>"));
            Ok(self.0.clone())
        }
    }
    let rt = crate::db_step::runtime().unwrap();
    let stage = StageLocation::parse("@DB.PUBLIC.S/sub", "s3://bucket/root/sub").unwrap();
    assert!(
        rt.block_on(stage.check(&mut Describe(Some(vec!["s3://bucket/root/".into()]))))
            .is_ok()
    );
    assert!(
        rt.block_on(stage.check(&mut Describe(Some(vec!["s3://bucket/else/".into()]))))
            .unwrap_err()
            .contains("does not match")
    );
    assert!(rt.block_on(stage.check(&mut Describe(None))).is_err());
}

#[test]
fn azure_and_google_stage_urls_are_compared_in_one_form() {
    assert_eq!(
        own_form("gcs://bucket/root/", None).unwrap(),
        "gs://bucket/root"
    );
    let azure = "azure://acct.blob.core.windows.net/box/root/";
    assert_eq!(own_form(azure, Some("ACCT")).unwrap(), "az://box/root");
    assert!(
        own_form(azure, Some("other"))
            .unwrap_err()
            .contains("is other")
    );
    assert!(
        own_form(azure, None)
            .unwrap_err()
            .contains("AZURE_STORAGE_ACCOUNT to acct")
    );
    for root in ["azure://acct.example.com/box/", "https://x/y"] {
        assert!(own_form(root, Some("acct")).is_err(), "{root}");
    }
    assert!(StageLocation::parse("@S", "az://box/root").is_ok());
    assert!(StageLocation::parse("@S", "gs://my_bucket/root").is_ok());
    assert!(StageLocation::parse("@S", "az://my_box/root").is_err());
}

#[test]
fn upload_errors_wait_for_all_workers() {
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = completed.clone();
    let mut stage = S3Stage {
        location: "@stage/".into(),
        url: "s3://bucket/path".into(),
        wait_ns: 0,
        upload_ns: 0,
        compression_ns: 0,
        bytes: 0,
        files: 0,
        uploads: std::collections::VecDeque::from([
            std::thread::spawn(|| (Err("upload failed".into()), 17)),
            std::thread::spawn(move || {
                signal.store(true, std::sync::atomic::Ordering::SeqCst);
                (Ok(()), 23)
            }),
        ]),
    };

    assert_eq!(stage.finish_uploads().unwrap_err(), "upload failed");
    assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(stage.uploads.is_empty());
    assert_eq!(stage.upload_ns, 40);
}
