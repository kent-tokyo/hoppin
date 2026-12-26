use super::*;

#[test]
fn serves_only_plain_files_inside_the_start_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("work");
    std::fs::create_dir_all(base.join(".hoppin")).unwrap();
    std::fs::write(base.join("out.csv"), "a\n").unwrap();
    std::fs::write(base.join(".hoppin/history.sqlite"), "x").unwrap();
    std::fs::write(base.join(".env"), "x").unwrap();
    std::fs::write(tmp.path().join("secret"), "x").unwrap();

    let full = base.join("out.csv").display().to_string();
    assert!(servable(&base, "out.csv").is_some());
    assert!(servable(&base, &full).is_some());
    let outside = tmp.path().join("secret").display().to_string();
    for bad in [
        "../secret",
        &outside,
        ".env",
        ".hoppin/history.sqlite",
        "missing.csv",
        "",
        "s3://bucket/key",
        "table t at sqlite://x.db",
    ] {
        assert!(servable(&base, bad).is_none(), "{bad}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(tmp.path().join("secret"), base.join("link.csv")).unwrap();
        assert!(servable(&base, "link.csv").is_none());
    }
}

#[test]
fn a_japanese_name_is_encoded() {
    assert_eq!(
        attachment("集計 1.csv"),
        "attachment; filename*=UTF-8''%E9%9B%86%E8%A8%88%201.csv"
    );
}
