use super::*;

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
