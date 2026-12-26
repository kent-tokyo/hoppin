use super::*;

#[test]
fn rules_cover_the_folders_named_and_what_is_below_them() {
    let rules = Rules(vec!["prod".into(), "a/b".into()]);
    for (path, waits) in [
        ("prod/x.hoppin.toml", true),
        ("PROD/sub/x.hoppin.toml", true),
        ("a/b/x.toml", true),
        ("production/x.toml", false),
        ("prod.toml", false),
        ("a/x.toml", false),
    ] {
        assert_eq!(rules.covers(path), waits, "{path}");
    }
    assert!(Rules(vec!["*".into()]).covers("x.toml"));
    assert!(!Rules::default().covers("x.toml"));
}

#[test]
fn folder_names_are_checked_and_listed_once() {
    let given = ["prod/", " ", "prod", "*"].map(String::from);
    assert_eq!(folder_names(&given).unwrap(), ["prod", "*"]);
    for bad in ["../x", ".hoppin", "a/../b"] {
        assert!(folder_names(&[bad.to_string()]).is_err(), "{bad}");
    }
}
