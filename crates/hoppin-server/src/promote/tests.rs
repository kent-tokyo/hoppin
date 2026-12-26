use super::*;

const CHILD: &str = "name = \"child\"\n[parameters]\nDWH = \"dev\" # which database\n\
    [[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
    [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"${DWH_URL}\"\ntable = \"${DWH}_t\"\n\
    [[hops]]\nfrom = \"in\"\nto = \"out\"\n";

const PARENT: &str = "name = \"job\"\n\
    [[actions]]\nname = \"load\"\ntype = \"pipeline\"\nfile = \"child.hoppin.toml\"\n\
    ";

fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

#[test]
fn a_bundle_brings_the_called_files_and_keeps_the_values_of_the_target() {
    let dev = folder(&[("job.hoppin.toml", PARENT), ("child.hoppin.toml", CHILD)]);
    let out = export(dev.path(), &["job.hoppin.toml".into()]).unwrap();
    assert!(out.left_out.is_empty(), "{:?}", out.left_out);
    let names: Vec<&str> = out.bundle.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["child.hoppin.toml", "job.hoppin.toml"]);

    let prod_child = CHILD
        .replace("\"dev\"", "\"prod\"")
        .replace("name = \"child\"", "name = \"old\"");
    let prod = folder(&[("child.hoppin.toml", &prod_child)]);
    let planned = plan(prod.path(), &out.bundle, true).unwrap();
    assert_eq!(
        planned.iter().map(|p| p.status).collect::<Vec<_>>(),
        ["changed", "new"]
    );
    assert!(
        planned[0].text.contains("DWH = \"prod\" # which database"),
        "{}",
        planned[0].text
    );
    assert_eq!(planned[0].missing, ["DWH_URL"]);
    assert!(planned.iter().all(|p| p.problem.is_none()));

    let seen: BTreeMap<String, String> = planned
        .iter()
        .map(|p| (p.path.clone(), p.base.clone()))
        .collect();
    let written = write(prod.path(), &out.bundle, true, &seen, &Default::default())
        .unwrap()
        .0;
    assert_eq!(written.len(), 2);
    let now = std::fs::read_to_string(prod.path().join("child.hoppin.toml")).unwrap();
    assert!(now.contains("name = \"child\"") && now.contains("\"prod\""));
    // What was looked at is no longer what is there.
    assert!(matches!(
        write(prod.path(), &out.bundle, false, &seen, &Default::default()),
        Err(Refused::Changed(_))
    ));
}

#[test]
fn nothing_outside_the_folder_or_with_an_unknown_password_is_written() {
    let to = folder(&[]);
    let secret = CHILD.replace("${DWH_URL}", "postgres://app:__HIDDEN__@db/x");
    for (path, text) in [
        ("../x.hoppin.toml", CHILD),
        (".hoppin/x.toml", CHILD),
        ("x.txt", CHILD),
        ("x.hoppin.toml", "not = toml ["),
        ("y.hoppin.toml", &secret),
    ] {
        let bundle = Bundle {
            format: FORMAT.into(),
            version: 1,
            files: vec![File {
                path: path.into(),
                text: text.into(),
            }],
        };
        let planned = plan(to.path(), &bundle, true).unwrap();
        assert!(planned[0].problem.is_some(), "{path}");
        let seen = BTreeMap::from([(path.to_string(), String::new())]);
        assert!(
            write(to.path(), &bundle, true, &seen, &Default::default()).is_err(),
            "{path}"
        );
    }
    assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
}

/// `Promote.tla`: a file that cannot be written leaves none of the others
/// changed.
#[test]
fn a_bundle_that_cannot_be_written_whole_changes_nothing() {
    let other = CHILD.replace("name = \"child\"", "name = \"other\"");
    let dev = folder(&[("a.hoppin.toml", &other)]);
    std::fs::create_dir(dev.path().join("sub")).unwrap();
    std::fs::write(dev.path().join("sub/b.hoppin.toml"), CHILD).unwrap();
    let out = export(
        dev.path(),
        &["a.hoppin.toml".into(), "sub/b.hoppin.toml".into()],
    )
    .unwrap();
    // A file where the second one needs a folder.
    let prod = folder(&[("a.hoppin.toml", CHILD), ("sub", "a file")]);
    let seen: BTreeMap<String, String> = plan(prod.path(), &out.bundle, true)
        .unwrap()
        .iter()
        .map(|p| (p.path.clone(), p.base.clone()))
        .collect();
    let done = write(prod.path(), &out.bundle, true, &seen, &Default::default());
    assert!(done.is_err());
    let now = std::fs::read_to_string(prod.path().join("a.hoppin.toml")).unwrap();
    assert_eq!(now, CHILD);
}

/// One file that needs approval holds back the whole bundle.
#[test]
fn a_bundle_with_a_file_that_needs_approval_waits_whole() {
    let dev = folder(&[("a.hoppin.toml", CHILD)]);
    std::fs::create_dir(dev.path().join("prod")).unwrap();
    std::fs::write(dev.path().join("prod/b.hoppin.toml"), CHILD).unwrap();
    let out = export(
        dev.path(),
        &["a.hoppin.toml".into(), "prod/b.hoppin.toml".into()],
    )
    .unwrap();
    let to = folder(&[]);
    let seen: BTreeMap<String, String> = out
        .bundle
        .files
        .iter()
        .map(|f| (f.path.clone(), String::new()))
        .collect();
    let rules = approval::Rules::of("prod");
    let (written, waiting, _) = write(to.path(), &out.bundle, true, &seen, &rules).unwrap();
    assert!(written.is_empty());
    assert_eq!(waiting.len(), 2);
    assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 0);
}
