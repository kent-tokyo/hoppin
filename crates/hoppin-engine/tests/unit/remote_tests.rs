use super::*;

#[test]
fn azure_and_google_urls() {
    for url in ["az://container/2026/a.csv", "gs://bucket/2026/a.csv"] {
        let r = Remote::parse(url).unwrap().unwrap();
        assert_eq!((r.file_name(), r.to_string().as_str()), ("a.csv", url));
    }
    for bad in ["az://container", "gs://bucket/dir/"] {
        assert!(Remote::parse(bad).unwrap().is_err(), "{bad}");
    }
}

#[test]
fn keys_keep_their_characters() {
    let r = Remote::parse("s3://b/2026/売上 (1).csv").unwrap().unwrap();
    assert_eq!(
        r.object_path("2026/売上 (1).csv").unwrap().as_ref(),
        "2026/売上 (1).csv"
    );
}

#[test]
fn urls() {
    assert_eq!(Remote::parse("data/売上.csv"), None);
    let r = Remote::parse("s3://bucket/2026/売上.csv").unwrap().unwrap();
    assert_eq!(
        r,
        Remote::S3 {
            bucket: "bucket".into(),
            key: "2026/売上.csv".into()
        }
    );
    assert_eq!(r.file_name(), "売上.csv");
    assert_eq!(r.to_string(), "s3://bucket/2026/売上.csv");
    for bad in ["s3://bucket", "s3://bucket/", "s3:///x.csv", "s3://b/dir/"] {
        assert!(
            Remote::parse(bad)
                .unwrap()
                .unwrap_err()
                .contains("s3://bucket/"),
            "{bad}"
        );
    }
}
