use super::*;

fn tempdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-output-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn same_path_spelled_differently() {
    let d = tempdir("spell");
    let f = d.join("in.csv");
    fs::write(&f, "a\n").unwrap();
    let dotted = d.join(".").join("in.csv");
    assert!(same_file(&f, &dotted));
    let back = d.join("sub").join("..").join("in.csv");
    fs::create_dir_all(d.join("sub")).unwrap();
    assert!(same_file(&f, &back));
    assert!(!same_file(&f, &d.join("out.csv")));
    assert!(check_paths(&[&f], &[&dotted]).is_err());
}

#[test]
fn new_outputs_compared_ignoring_case() {
    let d = tempdir("case");
    let a = d.join("Out.csv");
    let b = d.join("out.CSV");
    assert!(same_file(&a, &b));
    assert_eq!(
        check_paths(&[], &[&a, &b]),
        Err(PathConflict::SameOutput {
            first: a.clone(),
            second: b.clone()
        })
    );
}

#[cfg(unix)]
#[test]
fn symlinks_and_hard_links_are_the_same_file() {
    let d = tempdir("links");
    let f = d.join("in.csv");
    fs::write(&f, "a\n").unwrap();
    let sym = d.join("sym.csv");
    std::os::unix::fs::symlink(&f, &sym).unwrap();
    let hard = d.join("hard.csv");
    fs::hard_link(&f, &hard).unwrap();
    assert!(same_file(&f, &sym));
    assert!(same_file(&f, &hard));
    let linked_dir = d.join("linkdir");
    std::os::unix::fs::symlink(&d, &linked_dir).unwrap();
    assert!(same_file(&f, &linked_dir.join("in.csv")));
    // A new file in a symlinked folder.
    assert!(same_file(&d.join("new.csv"), &linked_dir.join("new.csv")));
}

#[test]
fn output_replaces_target_only_on_commit() {
    let d = tempdir("commit");
    let t = d.join("t.csv");
    fs::write(&t, "old").unwrap();
    let mut o = OutputFile::create(&t).unwrap();
    o.write_all(b"new").unwrap();
    assert_eq!(fs::read(&t).unwrap(), b"old");
    o.commit().unwrap();
    assert_eq!(fs::read(&t).unwrap(), b"new");
    assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
}

#[test]
fn dropped_output_leaves_target_and_no_temp() {
    let d = tempdir("drop");
    let t = d.join("t.csv");
    fs::write(&t, "old").unwrap();
    {
        let mut o = OutputFile::create(&t).unwrap();
        o.write_all(b"partial").unwrap();
    }
    assert_eq!(fs::read(&t).unwrap(), b"old");
    assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
}

#[test]
fn relative_target_without_folder() {
    let o = OutputFile::create(Path::new("")).err();
    assert!(o.is_some());
}
