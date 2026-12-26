use super::*;

const DEF: &str = "name = \"a\"\n# keep me\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = \"postgres://bob:hunter2@db/x\"\ntable = \"t\"\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n";

#[tokio::test]
async fn versions_hide_passwords_skip_repeats_and_move() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("h.sqlite"), 0).await.unwrap();
    store
        .keep_version("a.toml", DEF, None, "outside")
        .await
        .unwrap();
    store
        .keep_version("a.toml", DEF, Some("kent"), "saved")
        .await
        .unwrap();
    let second = DEF.replace("o.csv", "p.csv");
    store
        .keep_version("a.toml", &second, Some("kent"), "saved")
        .await
        .unwrap();
    let all = store.versions("a.toml").await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].by.as_deref(), Some("kent"));
    let (_, text, before) = store.version(all[0].id).await.unwrap().unwrap();
    assert!(!text.contains("hunter2"), "{text}");
    assert!(before.unwrap().contains(edits::HIDDEN));
    store.move_versions("a.toml", "sub/a.toml").await.unwrap();
    assert!(store.versions("a.toml").await.unwrap().is_empty());
    assert_eq!(store.versions("sub/a.toml").await.unwrap().len(), 2);
}

#[test]
fn a_restore_takes_passwords_from_the_file_as_it_is() {
    let old = hidden(DEF).unwrap();
    let now = DEF.replace("hunter2", "changed").replace("o.csv", "p.csv");
    let back = restored_text(&old, &now).unwrap();
    assert!(back.contains("bob:changed@db"), "{back}");
    assert!(back.contains("o.csv"), "{back}");
    // Without a password nothing is rewritten: comments stay.
    let plain = DEF.replace("bob:hunter2@", "");
    assert_eq!(restored_text(&plain, &now).unwrap(), plain);
}

#[test]
fn changes_are_told_by_step() {
    let new = DEF
        .replace("o.csv", "p.csv")
        .replace("name = \"a\"", "name = \"b\"");
    let c = changes(&parsed(DEF), &parsed(&new));
    assert_eq!(
        c.changed,
        [Changed {
            step: "out".into(),
            keys: vec!["file".into()]
        }]
    );
    assert!(c.about && !c.links && !c.parameters && c.added.is_empty());
}
