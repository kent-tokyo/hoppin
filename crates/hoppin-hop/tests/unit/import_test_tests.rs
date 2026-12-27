use super::*;

/// Hop reads data set files by position: the header names are only
/// used to find each field's column.
#[test]
fn csv_header_names() {
    let f = std::env::temp_dir().join(format!("hoppin-header-{}.csv", std::process::id()));
    std::fs::write(&f, "\u{feff}id, \"a,b\" ,\"q\"\"x\"\n1,2,3\n").unwrap();
    assert_eq!(csv_header(&f).unwrap(), ["id", "a,b", "q\"x"]);
    std::fs::remove_file(&f).ok();
    assert!(csv_header(Path::new("/no/such/file.csv")).is_none());
}

#[test]
fn relative_paths() {
    assert_eq!(
        relative(
            Path::new("/p/metadata/unit-test"),
            Path::new("/p/datasets/a.csv")
        ),
        PathBuf::from("../../datasets/a.csv")
    );
    assert_eq!(
        relative(Path::new("/p"), Path::new("/p/./x/../a.hpl")),
        PathBuf::from("a.hpl")
    );
}

/// One side through a symbolic link (macOS's /var is /private/var).
#[cfg(unix)]
#[test]
fn relative_through_a_link() {
    let real = std::env::temp_dir().join(format!("hoppin-rel-{}", std::process::id()));
    let link = real.with_extension("link");
    std::fs::create_dir_all(real.join("data")).unwrap();
    std::fs::create_dir_all(real.join("p")).unwrap();
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(
        relative(&link.join("p"), &real.join("data/a.csv")),
        PathBuf::from("../data/a.csv")
    );
    std::fs::remove_file(&link).ok();
    std::fs::remove_dir_all(&real).ok();
}
