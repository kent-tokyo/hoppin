use super::*;

#[test]
fn lists_matching_files() {
    let dir = std::env::temp_dir().join(format!("hoppin-fl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for f in [
        "売上_202611.csv",
        "売上_202612.csv",
        "memo.txt",
        "sub/売上_202610.csv",
    ] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let names = |pattern: &str, sub: bool, types: ListTypes| {
        let mut s = FileListSource::open(&dir, pattern, None, sub, types, false).unwrap();
        let mut v = Vec::new();
        while let Some(Item::Row(r)) = s.next_item().unwrap() {
            v.push(r.values[1].to_string());
        }
        v
    };
    assert_eq!(
        names("売上_*.csv", false, ListTypes::Files),
        ["売上_202611.csv", "売上_202612.csv"]
    );
    assert_eq!(names("売上_*.csv", true, ListTypes::Files).len(), 3);
    assert_eq!(names("*", false, ListTypes::Folders), ["sub"]);
    let e = FileListSource::open(&dir, "*.xlsx", None, false, ListTypes::Files, true)
        .err()
        .unwrap();
    assert!(e.contains("match `*.xlsx`"), "{e}");
    let exclude_all = regex::Regex::new(r"\A(?:.*)\z").unwrap();
    let e = FileListSource::open_excluding(
        &dir,
        "*",
        None,
        Some(&exclude_all),
        true,
        ListTypes::Files,
        true,
    )
    .err()
    .unwrap();
    assert!(e.contains("no files"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
