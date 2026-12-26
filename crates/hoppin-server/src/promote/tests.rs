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
