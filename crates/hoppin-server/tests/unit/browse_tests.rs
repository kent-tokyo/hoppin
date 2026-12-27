use super::*;

#[test]
fn lists_only_inside_the_start_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("work");
    std::fs::create_dir_all(base.join("data")).unwrap();
    std::fs::write(base.join("data/売上.csv"), "a\n").unwrap();
    std::fs::write(base.join(".env"), "x").unwrap();
    std::fs::write(tmp.path().join("secret"), "x").unwrap();

    let top = list(&base, "").unwrap();
    let names: Vec<_> = top.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["data"]);
    assert_eq!(
        list(&base, "data").unwrap().entries[0].path,
        "data/売上.csv"
    );
    for bad in ["..", "data/../..", "/", "missing"] {
        assert!(list(&base, bad).is_err(), "{bad}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(tmp.path(), base.join("up")).unwrap();
        assert!(list(&base, "up").is_err());
        assert_eq!(list(&base, "").unwrap().entries.len(), 1);
    }
}
