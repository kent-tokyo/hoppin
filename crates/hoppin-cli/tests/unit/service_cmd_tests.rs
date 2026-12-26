use super::*;

fn spec() -> Spec {
    Spec {
        name: "hoppin".into(),
        exe: PathBuf::from("/opt/hoppin/bin/hoppin"),
        folder: PathBuf::from("/home/kei/業務 データ"),
        port: 4580,
        extra: vec!["--keep-days".into(), "30".into()],
    }
}

#[test]
fn systemd_unit_quotes_paths() {
    let u = systemd_unit(&spec());
    assert!(
            u.contains(
                "ExecStart=/opt/hoppin/bin/hoppin serve --port 4580 --folder \"/home/kei/業務 データ\" --keep-days 30\n"
            ),
            "{u}"
        );
    assert!(u.contains("WantedBy=default.target"));
    assert_eq!(systemd_arg("50%"), "\"50%%\"");
    assert_eq!(systemd_arg("a\"b"), "\"a\\\"b\"");
}

#[test]
fn launchd_plist_lists_arguments() {
    let mut s = spec();
    s.folder = PathBuf::from("/Users/kei/R&D");
    let p = launchd_plist(&s);
    assert!(p.contains("<string>io.github.kent-tokyo.hoppin</string>"));
    assert!(p.contains(
        "\t\t<string>serve</string>\n\t\t<string>--port</string>\n\t\t<string>4580</string>"
    ));
    assert!(p.contains("<string>/Users/kei/R&amp;D</string>"));
    let log = s.folder.join(".hoppin").join("serve.log");
    let log = log.display().to_string().replace('&', "&amp;");
    assert!(p.contains(&format!("<string>{log}</string>")), "{p}");
}

#[test]
fn windows_command_line_quotes_like_argv() {
    let s = Spec {
        exe: PathBuf::from(r"C:\Program Files\Hoppin\hoppin.exe"),
        folder: PathBuf::from(r"D:\売上 データ\"),
        extra: vec![],
        ..spec()
    };
    assert_eq!(
        windows_command(&s),
        r#""C:\Program Files\Hoppin\hoppin.exe" serve --port 4580 --folder "D:\売上 データ\\""#
    );
    assert_eq!(windows_arg(r#"a"b"#), r#""a\"b""#);
}

#[test]
fn plans_for_each_system() {
    let home = Path::new("/home/kei");
    let l = install_plan(Os::Linux, &spec(), home, "kei");
    assert_eq!(
        l.file.as_ref().unwrap().0,
        Path::new("/home/kei/.config/systemd/user/hoppin.service")
    );
    assert_eq!(
        shown(&l.commands[1]),
        "systemctl --user enable --now hoppin.service"
    );
    let m = install_plan(Os::Mac, &spec(), home, "kei");
    assert!(
        m.file
            .unwrap()
            .0
            .ends_with("Library/LaunchAgents/io.github.kent-tokyo.hoppin.plist")
    );
    let w = install_plan(Os::Windows, &spec(), home, r"PC\kei");
    assert!(w.file.is_none());
    assert_eq!(
        &w.commands[0][..10],
        [
            "schtasks", "/Create", "/F", "/TN", "hoppin", "/SC", "ONSTART", "/RU", r"PC\kei", "/RP"
        ]
    );
    let u = uninstall_plan(Os::Windows, "hoppin", home);
    assert_eq!(shown(&u.commands[1]), "schtasks /Delete /F /TN hoppin");
    assert!(valid_name("hoppin-2").is_ok());
    assert!(valid_name("a b").is_err());
}
