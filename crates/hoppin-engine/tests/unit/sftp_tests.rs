use super::*;

#[test]
fn urls() {
    let f = SftpFile::parse("sftp://etl:p%40ss@files.example.jp:2222/data/売上.csv")
        .unwrap()
        .unwrap();
    assert_eq!(f.user, "etl");
    assert_eq!(f.password.as_deref(), Some("p@ss"));
    assert_eq!((f.host.as_str(), f.port), ("files.example.jp", 2222));
    assert_eq!(f.path, "/data/売上.csv");
    assert_eq!(f.file_name(), "売上.csv");
    assert_eq!(
        f.to_string(),
        "sftp://etl@files.example.jp:2222/data/売上.csv"
    );
    let f = SftpFile::parse("sftp://etl@h/~/in/a.csv").unwrap().unwrap();
    assert_eq!((f.path.as_str(), f.port), ("in/a.csv", 22));
    assert_eq!(f.to_string(), "sftp://etl@h/~/in/a.csv");
    assert!(SftpFile::parse("data/a.csv").is_none());
    for bad in [
        "sftp://h/a.csv",
        "sftp://u:secret@h",
        "sftp://u@h/dir/",
        "sftp://u@h:x/a",
    ] {
        let e = SftpFile::parse(bad).unwrap().unwrap_err();
        assert!(
            e.contains("sftp://user@host/") && !e.contains("secret"),
            "{e}"
        );
    }
}
