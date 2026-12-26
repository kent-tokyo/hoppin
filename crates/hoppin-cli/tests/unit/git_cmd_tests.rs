use super::*;

#[test]
fn parses_nul_paths_renames_and_filters_candidates() {
    let out = parse_status(b" M folder/\xe6\x9d\xb1\xe4\xba\xac.toml\0R  new.hwf\0old.hwf\0?? other.txt\0?? Cargo.toml\0?? odd\nname.ktr\0").unwrap();
    assert_eq!(out.len(), 3);
    assert_eq!(out[0].path, "folder/東京.toml");
    assert_eq!((out[0].index, out[0].worktree), (' ', 'M'));
    assert_eq!(out[1].previous_path.as_deref(), Some("old.hwf"));
    assert_eq!(out[2].path, "odd\nname.ktr");
    assert!(parse_status(b"R  new.toml\0").is_err());
    assert!(parse_status(b" M unfinished.toml").is_err());
    assert!(parse_status(b"?? \xff.toml\0").is_err());
    assert!(parse_status(b"?? \xff.txt\0").unwrap().is_empty());
    let renamed = parse_status(b"R  output.txt\0old.hoppin.toml\0").unwrap();
    assert_eq!(renamed[0].previous_path.as_deref(), Some("old.hoppin.toml"));
}

#[test]
fn real_git_scope_and_rename_are_read_only() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("hoppin-git-test-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    let call = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    assert!(status(&dir, false).is_err());
    assert!(run(&["status".into(), "--folder".into()]).is_err());
    assert!(run(&["status".into(), "--bogus".into()]).is_err());
    call(&["init", "-q", "--template="]);
    std::fs::write(dir.join("nested/old.toml"), "[[steps]]\n").unwrap();
    std::fs::write(dir.join("outside.toml"), "[[steps]]\n").unwrap();
    std::fs::write(dir.join("nested/changed.toml"), "before").unwrap();
    std::fs::write(dir.join("nested/staged.toml"), "before").unwrap();
    call(&["add", "."]);
    let hooks = format!("core.hooksPath={}", dir.join("no-hooks").display());
    call(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        &hooks,
        "commit",
        "-qm",
        "initial",
    ]);
    call(&["mv", "nested/old.toml", "nested/new.toml"]);
    let untracked = if cfg!(windows) {
        "nested/new-file.hwf"
    } else {
        "nested/newline\nfile.hwf"
    };
    std::fs::write(dir.join(untracked), "data").unwrap();
    std::fs::write(dir.join("outside.toml"), "changed").unwrap();
    std::fs::write(dir.join("nested/changed.toml"), "after").unwrap();
    std::fs::write(dir.join("nested/staged.toml"), "after").unwrap();
    call(&["add", "nested/staged.toml"]);
    let before = git(
        &dir,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .unwrap();
    let response: serde_json::Value =
        serde_json::from_str(&status(&dir.join("nested"), true).unwrap()).unwrap();
    let rows = response["files"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter().any(|r| r["path"] == "nested/changed.toml"
            && r["index"] == " "
            && r["worktree"] == "M")
    );
    assert!(
        rows.iter().any(|r| r["path"] == "nested/staged.toml"
            && r["index"] == "M"
            && r["worktree"] == " ")
    );
    assert!(
        rows.iter()
            .any(|r| r["path"] == "nested/new.toml" && r["previous_path"] == "nested/old.toml")
    );
    assert!(
        rows.iter()
            .any(|r| r["path"] == untracked && r["index"] == "?")
    );
    if !cfg!(windows) {
        let text = status(&dir.join("nested"), false).unwrap();
        assert!(text.contains(r#""nested/newline\nfile.hwf""#));
    }
    let after = git(
        &dir,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .unwrap();
    assert_eq!(before, after);
    std::fs::remove_dir_all(dir).unwrap();
}
