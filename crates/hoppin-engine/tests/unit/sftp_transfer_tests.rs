use super::*;

#[test]
fn validates_remote_names_and_patterns() {
    assert!(safe_filename("売上.csv"));
    for name in ["", ".", "..", "a/b", "a\\b", "a\0b"] {
        assert!(!safe_filename(name));
    }
    assert_eq!(remote_child("/", "a.csv"), "/a.csv");
    assert_eq!(remote_child("/data/", "a.csv"), "/data/a.csv");
    let regex = regex::Regex::new(&format!(r"\A(?:{})\z", ".*\\.csv")).unwrap();
    assert!(regex.is_match("売上.csv"));
    assert!(!regex.is_match("売上.csv.tmp"));
}

#[test]
#[ignore = "requires isolated local SFTP server configured through HOPPIN_SFTP_TEST_* variables"]
fn real_sftp_directory_roundtrip() {
    let root = PathBuf::from(std::env::var_os("HOPPIN_SFTP_TEST_DIR").unwrap());
    let port: u16 = std::env::var("HOPPIN_SFTP_TEST_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let user = std::env::var("HOPPIN_SFTP_TEST_USER").unwrap();
    let local = root.join("upload");
    let download = root.join("download");
    let remote = root.join("remote");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("売上.csv"), "東京,12\n").unwrap();
    std::fs::write(local.join("skip.txt"), "not copied").unwrap();
    let fixed = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    std::fs::File::options()
        .write(true)
        .open(local.join("売上.csv"))
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(fixed))
        .unwrap();
    let server = SftpFile {
        user,
        password: None,
        host: "127.0.0.1".into(),
        port,
        path: remote.to_string_lossy().into_owned(),
    };
    let mut transfer = Transfer {
        server,
        local,
        pattern: ".*\\.csv".into(),
        direction: TransferDirection::Put,
        preserve_time: true,
        create_target: true,
        fail_if_empty: true,
    };
    assert_eq!(transfer.run().unwrap(), 1);
    assert_eq!(
        std::fs::read_to_string(remote.join("売上.csv")).unwrap(),
        "東京,12\n"
    );
    assert!(!remote.join("skip.txt").exists());
    transfer.direction = TransferDirection::Get;
    transfer.local = download.clone();
    assert_eq!(transfer.run().unwrap(), 1);
    assert_eq!(
        std::fs::read_to_string(download.join("売上.csv")).unwrap(),
        "東京,12\n"
    );
    assert_eq!(
        std::fs::metadata(download.join("売上.csv"))
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        1_600_000_000
    );
    transfer.pattern = ".*\\.missing".into();
    assert!(
        transfer
            .run()
            .unwrap_err()
            .contains("no SFTP files matched")
    );
    // A failed replacement must not delete the existing remote target or
    // leave our staged file behind.
    let blocked = remote.join("blocked.csv");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("keep"), "original").unwrap();
    std::fs::write(root.join("upload/blocked.csv"), "new").unwrap();
    transfer.direction = TransferDirection::Put;
    transfer.local = root.join("upload");
    transfer.pattern = "blocked[.]csv".into();
    assert!(transfer.run().is_err());
    assert_eq!(
        std::fs::read_to_string(blocked.join("keep")).unwrap(),
        "original"
    );
    assert!(!std::fs::read_dir(&remote).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".hoppin-")
    }));
}
#[test]
#[ignore = "requires isolated local SFTP server configured through HOPPIN_SFTP_TEST_* variables"]
fn workflow_sftp_actions_roundtrip() {
    let root = PathBuf::from(std::env::var_os("HOPPIN_SFTP_TEST_DIR").unwrap());
    let user = std::env::var("HOPPIN_SFTP_TEST_USER").unwrap();
    let port = std::env::var("HOPPIN_SFTP_TEST_PORT").unwrap();
    let upload = root.join("workflow-upload");
    let download = root.join("workflow-download");
    let remote = root.join("workflow-remote");
    std::fs::create_dir_all(&upload).unwrap();
    std::fs::write(upload.join("a.csv"), "value\n42\n").unwrap();
    let q = |s: &str| toml::Value::String(s.into()).to_string();
    let action = |name: &str, kind: &str, local: &std::path::Path| {
        format!(
            "[[actions]]\nname = {}\ntype = {}\nhost = \"127.0.0.1\"\nport = {}\nuser = {}\nremote = {}\nlocal = {}\npattern = {}\ncreate-target = true\nfail-if-empty = true\n",
            q(name),
            q(kind),
            q(&port),
            q(&user),
            q(&remote.to_string_lossy()),
            q(&local.to_string_lossy()),
            q(".*\\.csv")
        )
    };
    let text = format!(
        "format = 1\n{}{}[[hops]]\nfrom = \"send\"\nto = \"receive\"\n",
        action("send", "sftp-put", &upload),
        action("receive", "sftp-get", &download)
    );
    let workflow = crate::workflow::parse(&text).unwrap();
    assert_eq!(
        crate::workflow::parse(&workflow.to_toml()).unwrap(),
        workflow
    );
    let result = crate::workflow::run(
        &workflow,
        &crate::runner::RunOptions {
            base_dir: root,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert_eq!(
        std::fs::read_to_string(download.join("a.csv")).unwrap(),
        "value\n42\n"
    );
    let invalid = text.replace(
        "create-target = true",
        "password = \"plaintext\"\ncreate-target = true",
    );
    let error = crate::workflow::parse(&invalid).unwrap_err();
    assert!(!error.contains("plaintext"));
}
