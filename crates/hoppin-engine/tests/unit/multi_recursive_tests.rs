use super::*;
#[test]
fn recursively_matches_literal_and_wildcard_files_without_following_links() {
    let dir = std::env::temp_dir().join(format!("hoppin-multi-recursive-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("eu/jan")).unwrap();
    std::fs::create_dir_all(dir.join("asia/feb")).unwrap();
    for file in [
        "root.csv",
        "eu/jan/sales.csv",
        "asia/feb/sales.csv",
        "eu/jan/notes.txt",
    ] {
        std::fs::write(dir.join(file), "x").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dir, dir.join("eu/jan/cycle")).unwrap();
    assert_eq!(
        matching(&dir.join("root.csv/**/*")).unwrap(),
        vec![dir.join("root.csv")]
    );
    let literal = dir.join("**/sales.csv");
    assert!(is_pattern(&literal));
    let files = matching(&literal).unwrap();
    assert_eq!(
        files,
        vec![dir.join("asia/feb/sales.csv"), dir.join("eu/jan/sales.csv")]
    );
    assert_eq!(matching(&dir.join("**/*.csv")).unwrap().len(), 3);
    assert!(
        matching(&dir.join("**/*.xlsx"))
            .unwrap_err()
            .contains("no file")
    );
    assert!(
        matching(&dir.join("missing/**/*.csv"))
            .unwrap_err()
            .contains("cannot list")
    );
    std::fs::remove_dir_all(dir).unwrap();
}
