use super::*;

#[test]
fn urls() {
    let f = FtpFile::parse("ftps://u:p%40ss@host:990/in/売上.csv")
        .unwrap()
        .unwrap();
    assert_eq!(
        (f.tls, f.password.as_deref(), f.port, f.path.as_str()),
        (true, Some("p@ss"), 990, "/in/売上.csv")
    );
    assert_eq!(f.to_string(), "ftps://u@host:990/in/売上.csv");
    let f = FtpFile::parse("ftp://host/~/a.csv").unwrap().unwrap();
    assert_eq!((f.user.clone(), f.path.as_str()), (None, "a.csv"));
    for bad in [
        "ftp://host",
        "ftp://u:secret@host/dir/",
        "ftp://u:secret@host/a%0D%0ADELE%20x",
    ] {
        let e = FtpFile::parse(bad).unwrap().unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }
}
