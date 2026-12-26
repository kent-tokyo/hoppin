use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn commands() {
    let (c, folder) = parse(&s(&[
        "add", "田中", "--role", "a", "--role", "b", "--folder", "x",
    ]))
    .unwrap()
    .unwrap();
    assert_eq!(
        c,
        Command::Add {
            name: "田中".into(),
            admin: false,
            roles: s(&["a", "b"])
        }
    );
    assert_eq!(folder, Some(PathBuf::from("x")));
    assert!(parse(&[]).unwrap().is_none());
    for bad in [
        &["add"][..],
        &["add", "a", "b"],
        &["nope"],
        &["remove", "a", "--admin"],
        &["add", "a", "--nope"],
    ] {
        assert!(parse(&s(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn users_come_and_go() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().display().to_string();
    let go = |v: &[&str]| run(&s(&[v, &["--folder", &folder]].concat()));
    assert!(go(&["remove", "a"]).is_err());
    assert!(go(&["list"]).is_ok());
    assert!(!default_path(dir.path()).exists());
    assert!(go(&["add", "a"]).is_err(), "not an administrator");
    assert!(go(&["add", "a", "--admin"]).is_ok());
    assert!(go(&["add", "b", "--role", "none"]).is_err());
    assert!(go(&["add", "b"]).is_ok());
    assert!(go(&["password", "b"]).is_ok());
    assert!(go(&["remove", "a"]).is_err(), "the last administrator");
    assert!(go(&["off"]).is_ok());
}
