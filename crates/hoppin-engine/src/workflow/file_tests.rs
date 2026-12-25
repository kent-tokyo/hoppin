use super::*;

fn run_toml(dir: &Path, src: &str) -> WorkflowResult {
    let def = parse(src).unwrap();
    let opts = RunOptions {
        base_dir: dir.to_path_buf(),
        ..RunOptions::default()
    };
    run(&def, &opts).unwrap()
}

#[test]
fn empty_folder_checks_files_not_directories_and_matches_whole_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/sub")).unwrap();
    let workflow = |extra: &str| {
        format!("[[actions]]\nname='check'\ntype='folder-empty'\nfolder='data'\n{extra}")
    };
    assert!(run_toml(&dir, &workflow("")).ok);
    std::fs::write(dir.join("data/sub/ab"), "x").unwrap();
    assert!(run_toml(&dir, &workflow("")).ok);
    assert!(!run_toml(&dir, &workflow("subfolders=true")).ok);
    std::fs::write(dir.join("data/abc"), "x").unwrap();
    assert!(run_toml(&dir, &workflow("regex='a|ab'")).ok);
    assert!(!run_toml(&dir, &workflow("regex='a|ab'\nsubfolders=true")).ok);
    let def = parse(&workflow("regex='a|ab'\nsubfolders=true")).unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    assert!(parse(&workflow("regex='(?<=x)y'")).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("sub", dir.join("data/link")).unwrap();
        let result = run_toml(&dir, &workflow("regex='never'"));
        assert!(!result.ok && result.actions[0].message.contains("symbolic links"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!run_toml(&dir, &workflow("")).ok);
}

#[test]
fn file_metrics_count_size_wildcards_and_direct_files() {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-metrics-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/sub")).unwrap();
    std::fs::write(dir.join("data/a.txt"), b"ab").unwrap();
    std::fs::write(dir.join("data/sub/b.txt"), b"abcd").unwrap();
    std::fs::write(dir.join("data/ignore.csv"), b"other").unwrap();
    let action = |rest: &str| format!("[[actions]]\nname='m'\ntype='file-metrics'\n{rest}\n");
    let count = action(
        "source='data'\nregex='.*[.]txt'\nsubfolders=true\nmetric='count'\nis='equal'\nvalue='2'",
    );
    let def = parse(&count).unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    assert!(run_toml(&dir, &count).ok);
    assert!(run_toml(&dir, &count.replace("value='2'", "value='2e0'")).ok);
    assert!(
        !run_toml(
            &dir,
            &count.replace("value='2'", "value='0.00000000000000000000000000001'")
        )
        .ok
    );
    assert!(!run_toml(&dir, &count.replace("value='2'", "value='1_0'")).ok);
    let size = action(
        "source='data'\nregex='.*[.]txt'\nsubfolders=true\nmetric='size'\nscale='kbytes'\nis='equal'\nvalue='0.005859375'",
    );
    assert!(run_toml(&dir, &size).ok);
    assert!(!run_toml(&dir, &size.replace("0.005859375", "1")).ok);
    let single = action("source='data/a.txt'\nregex='never'\nmetric='size'\nis='equal'\nvalue='2'");
    assert!(run_toml(&dir, &single).ok);
    assert!(!run_toml(&dir, &single.replace("data/a.txt", "missing")).ok);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("a.txt", dir.join("data/link")).unwrap();
        assert!(!run_toml(&dir, &count).ok);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copy_options() {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in/sub")).unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("in/a.csv"), "new").unwrap();
    std::fs::write(dir.join("in/sub/b.csv"), "b").unwrap();
    std::fs::write(dir.join("out/a.csv"), "old").unwrap();
    let wf = |extra: &str| {
        format!(
            "[[actions]]\nname = 'c'\ntype = 'copy-files'\nfiles = 'in/*.csv'\nto = 'out'\n{extra}"
        )
    };
    // Fails by default, and says how to go on.
    let r = run_toml(&dir, &wf(""));
    assert!(
        !r.ok && r.actions[0].message.contains("if-exists"),
        "{:?}",
        r.actions
    );
    let r = run_toml(&dir, &wf("if-exists = 'skip'"));
    assert!(
        r.ok && r.actions[0].message.contains("1 skipped"),
        "{:?}",
        r.actions
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out/a.csv")).unwrap(),
        "old"
    );
    let r = run_toml(&dir, &wf("if-exists = 'rename'\nsubfolders = true"));
    assert!(r.ok, "{:?}", r.actions);
    assert_eq!(
        std::fs::read_to_string(dir.join("out/a_1.csv")).unwrap(),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out/sub/b.csv")).unwrap(),
        "b"
    );
    let r = run_toml(
        &dir,
        "[[actions]]\nname = 'm'\ntype = 'move-files'\nfiles = 'in/a.csv'\nto = 'done/売上.csv'\nto-file = true\n",
    );
    assert!(r.ok, "{:?}", r.actions);
    assert!(dir.join("done/売上.csv").is_file() && !dir.join("in/a.csv").exists());
    let e = parse(
        "[[actions]]\nname = 'c'\ntype = 'copy-files'\nfiles = 'a'\nto = 'b'\nif-exists = 'skp'\n",
    )
    .unwrap_err();
    assert!(e.contains("did you mean `skip`"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copy_failures() {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-copyfail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("in/a.csv"), "a").unwrap();
    std::fs::write(dir.join("in/b.csv"), "b").unwrap();
    std::fs::write(dir.join("out/b.csv"), "old").unwrap();
    let act = |ty: &str, files: &str, to: &str, extra: &str| {
        format!("[[actions]]\nname = 'x'\ntype = '{ty}'\nfiles = '{files}'\nto = '{to}'\n{extra}")
    };
    let msg = |r: &WorkflowResult| r.actions[0].message.clone();

    // A conflict found before anything is copied or moved.
    for ty in ["copy-files", "move-files"] {
        let r = run_toml(&dir, &act(ty, "in/*.csv", "out", ""));
        assert!(
            !r.ok && msg(&r).contains("nothing was"),
            "{ty}: {:?}",
            r.actions
        );
        assert!(!dir.join("out/a.csv").exists(), "{ty}");
        assert!(
            dir.join("in/a.csv").is_file() && dir.join("in/b.csv").is_file(),
            "{ty}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("out/b.csv")).unwrap(),
        "old"
    );

    // Onto itself: would empty the file.
    let r = run_toml(
        &dir,
        &act("copy-files", "in/*.csv", "in", "if-exists = 'overwrite'"),
    );
    assert!(!r.ok && msg(&r).contains("onto itself"), "{:?}", r.actions);
    assert_eq!(std::fs::read_to_string(dir.join("in/a.csv")).unwrap(), "a");

    // A file where a folder should be.
    std::fs::write(dir.join("blocked"), "").unwrap();
    let r = run_toml(&dir, &act("copy-files", "in/a.csv", "blocked/sub", ""));
    assert!(
        !r.ok && msg(&r).contains("cannot create"),
        "{:?}",
        r.actions
    );

    // A folder where the file should go.
    std::fs::create_dir_all(dir.join("out2/a.csv")).unwrap();
    let r = run_toml(
        &dir,
        &act("copy-files", "in/a.csv", "out2", "if-exists = 'overwrite'"),
    );
    assert!(!r.ok && msg(&r).contains("is a folder"), "{:?}", r.actions);

    // Several files to one target file.
    let r = run_toml(
        &dir,
        &act("copy-files", "in/*.csv", "one.csv", "to-file = true"),
    );
    assert!(!r.ok && msg(&r).contains("to-file"), "{:?}", r.actions);

    // Nothing matches: nothing to do, as in Hop.
    let r = run_toml(&dir, &act("copy-files", "in/*.xlsx", "out", ""));
    assert!(
        r.ok && msg(&r).contains("0 files copied"),
        "{:?}",
        r.actions
    );
    let r = run_toml(
        &dir,
        "[[actions]]\nname = 'd'\ntype = 'delete-files'\nfiles = 'in/*.xlsx'\n",
    );
    assert!(
        r.ok && msg(&r).contains("0 files deleted"),
        "{:?}",
        r.actions
    );

    // Overwrite after the checks: both files arrive, the old one replaced.
    let r = run_toml(
        &dir,
        &act("move-files", "in/*.csv", "out", "if-exists = 'overwrite'"),
    );
    assert!(r.ok && msg(&r).contains("2 files moved"), "{:?}", r.actions);
    assert_eq!(std::fs::read_to_string(dir.join("out/b.csv")).unwrap(), "b");
    assert!(!dir.join("in/a.csv").exists());

    // Deleting in subfolders too.
    std::fs::create_dir_all(dir.join("del/sub")).unwrap();
    for f in ["del/a.csv", "del/sub/b.csv", "del/sub/c.txt"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let r = run_toml(
        &dir,
        "[[actions]]\nname = 'd'\ntype = 'delete-files'\nfiles = 'del/*.csv'\nsubfolders = true\n",
    );
    assert!(
        r.ok && msg(&r).contains("2 files deleted"),
        "{:?}",
        r.actions
    );
    assert!(dir.join("del/sub/c.txt").exists() && !dir.join("del/sub/b.csv").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_fresh_checks_the_newest_change() {
    let dir = std::env::temp_dir().join(format!("hoppin-wf-fresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let put = |name: &str, hours: u64| {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(hours * 3600))
            .unwrap();
    };
    put("in/a_1.csv", 50);
    put("in/a_2.csv", 5);
    put("in/b.csv", 27);
    let act = |file: &str, rest: &str| {
        format!("[[actions]]\nname='f'\ntype='file-fresh'\nfile='{file}'\n{rest}\n")
    };
    let check = |file: &str, rest: &str| {
        let a = run_toml(&dir, &act(file, rest)).actions[0].clone();
        (a.ok, a.message)
    };
    let (ok, m) = check("in/b.csv", "max-age='24h'");
    assert!(!ok && m.contains("1d 3h ago (max-age 1d)"), "{m}");
    assert!(check("in/b.csv", "max-age='1d4h'").0);
    // The newest of several files counts, also for a folder.
    let (ok, m) = check("in/a_*.csv", "max-age='6h'");
    assert!(ok && m.contains("a_2.csv"), "{m}");
    assert!(!check("in/a_*.csv", "max-age='300m'").0);
    assert!(check("in", "max-age='6h'").0);
    let (ok, m) = check("in/none.csv", "max-age='6h'");
    assert!(!ok && m.contains("does not exist"), "{m}");
    let r = run_toml(&dir, &act("in/none*", "max-age='6h'\nallow-missing=true"));
    assert!(r.ok && r.actions[0].missing);
    assert!(!check("nowhere/x.csv", "max-age='6h'\nallow-missing=true").0);
    // A time in the future is new.
    let f = std::fs::File::create(dir.join("later.csv")).unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    assert!(check("later.csv", "max-age='1s'").0);
    // From a parameter, and a mistake in it is reported when it runs.
    for (value, good) in [("2d", true), ("soon", false)] {
        let toml = format!(
            "[parameters]\nAGE='{value}'\n{}",
            act("in/b.csv", "max-age='${AGE}'")
        );
        assert_eq!(run_toml(&dir, &toml).ok, good, "{value}");
    }
    // Only an old file takes the failure route.
    for (age, reached) in [("24h", true), ("2d", false)] {
        let toml = format!(
            "{}[[actions]]\nname='tell'\ntype='log'\ntext='old'\n[[hops]]\nfrom='f'\nto='tell'\nwhen='failure'\n",
            act("in/b.csv", &format!("max-age='{age}'"))
        );
        let r = run_toml(&dir, &toml);
        assert!(r.ok);
        assert_eq!(r.actions.len() == 2, reached, "{age}");
    }
    let def = parse(&act("a", "max-age='1d 12h'\nallow-missing=true")).unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    for bad in [
        "24",
        "",
        "0h",
        "h",
        "-1h",
        "1.5h",
        "1w",
        "99999999999999999d",
    ] {
        let e = parse(&act("a", &format!("max-age='{bad}'"))).unwrap_err();
        assert!(e.contains("24h"), "{bad}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
