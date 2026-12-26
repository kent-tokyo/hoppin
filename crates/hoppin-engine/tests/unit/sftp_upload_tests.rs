use super::*;

fn upload() -> SftpUpload {
    SftpUpload::new(
        "put",
        SftpUploadOptions {
            host: "h".into(),
            port: "2222".into(),
            user: "u".into(),
            password: None,
            source: "f".into(),
            folder: "d".into(),
            name: None,
            after: After::Keep,
        },
    )
}

#[test]
fn the_target_joins_folder_and_name() {
    let u = upload();
    assert_eq!(u.target("/in/", "a.csv").unwrap().path, "/in/a.csv");
    assert_eq!(u.target("/", "a.csv").unwrap().path, "/a.csv");
    assert_eq!(u.target("in", "a.csv").unwrap().port, 2222);
    assert!(u.target("in", "../a").is_err());
}

#[test]
fn a_moved_file_does_not_replace_another() {
    let dir = std::env::temp_dir().join(format!("hoppin-sftp-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a"), "1").unwrap();
    move_into(&dir.join("a"), &dir.join("done")).unwrap();
    std::fs::write(dir.join("a"), "2").unwrap();
    assert!(move_into(&dir.join("a"), &dir.join("done")).is_err());
    assert_eq!(std::fs::read_to_string(dir.join("done/a")).unwrap(), "1");
    std::fs::remove_dir_all(&dir).unwrap();
}
