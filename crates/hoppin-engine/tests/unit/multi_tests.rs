use super::*;

#[cfg(unix)]
#[test]
fn optional_masks_report_dangling_links_and_unrepresentable_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-multi-fault-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(matching_optional(&dir.join("*.csv")).unwrap().is_empty());
    std::os::unix::fs::symlink("missing", dir.join("bad.csv")).unwrap();
    assert!(
        matching_optional(&dir.join("*.csv"))
            .unwrap_err()
            .contains("cannot inspect")
    );
    std::fs::remove_file(dir.join("bad.csv")).unwrap();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStringExt;
        std::fs::write(
            dir.join(std::ffi::OsString::from_vec(vec![
                0xff, b'.', b'c', b's', b'v',
            ])),
            "x",
        )
        .unwrap();
        assert!(
            matching_optional(&dir.join("*.csv"))
                .unwrap_err()
                .contains("UTF-8")
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn types_and_files() {
    use DataType::*;
    let d = |p, s| Decimal {
        precision: p,
        scale: s,
    };
    assert_eq!(wider(Integer, Integer), Integer);
    assert_eq!(wider(Integer, d(10, 2)), d(10, 2));
    assert_eq!(wider(d(10, 2), d(18, 0)), d(18, 2));
    assert_eq!(wider(Date, Timestamp), Timestamp);
    assert_eq!(wider(Integer, Date), String);

    let dir = std::env::temp_dir().join(format!("hoppin-multi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["売上_202612.csv", "売上_202611.csv", "メモ.txt"] {
        std::fs::write(dir.join(f), "a\n").unwrap();
    }
    assert!(is_pattern(&dir.join("売上_*.csv")));
    assert!(!is_pattern(&dir.join("売上_202611.csv")));
    let got: Vec<std::string::String> = matching(&dir.join("売上_*.csv"))
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(got, ["売上_202611.csv", "売上_202612.csv"]);
    assert!(
        matching(&dir.join("x_*.csv"))
            .unwrap_err()
            .contains("matches `x_*.csv`")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
