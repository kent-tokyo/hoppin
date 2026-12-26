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

async fn proposal_in(store: &Store) -> i64 {
    sqlx::query(
        "INSERT INTO proposals (path, at, by_user, how, base, text) VALUES ('p', 0, 'a', 'saved', '', 't')",
    )
    .execute(&store.pool)
    .await
    .unwrap()
    .last_insert_rowid()
}

async fn status(store: &Store, id: i64) -> String {
    sqlx::query_scalar("SELECT status FROM proposals WHERE id = ?")
        .bind(id)
        .fetch_one(&store.pool)
        .await
        .unwrap()
}

/// `Approval.tla`: a stop while the file is written must not leave the change
/// as approved.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_approved_only_once_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.sqlite");
    let store: &'static Store = Box::leak(Box::new(Store::open(&path, 30).await.unwrap()));
    let id = proposal_in(store).await;
    let (entered, inside) = tokio::sync::oneshot::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let task = tokio::spawn(apply(store, id, "b", move || {
        entered.send(()).unwrap();
        let _ = held.recv();
        Ok((None, "t".into()))
    }));
    inside.await.unwrap();
    assert_ne!(status(store, id).await, "approved");
    // The server stops here; when it is back the change waits again.
    task.abort();
    let again = Store::open(&path, 30).await.unwrap();
    assert_eq!(status(&again, id).await, "open");
    release.send(()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_cannot_be_written_waits_again() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
    let id = proposal_in(&store).await;
    let failed = apply(&store, id, "b", || Err((StatusCode::CONFLICT, "no".into()))).await;
    assert!(failed.unwrap().is_err());
    assert_eq!(status(&store, id).await, "open");
    assert!(
        apply(&store, id, "b", || Ok((None, "t".into())))
            .await
            .is_ok()
    );
    assert_eq!(status(&store, id).await, "approved");
    assert!(
        apply(&store, id, "c", || Ok((None, "t".into())))
            .await
            .is_err()
    );
}

/// `Approval.tla`: a change made to another version than the file now is
/// does not get written.
#[test]
fn an_approval_does_not_write_over_another_change() {
    // The file the change was made to is gone.
    let refused = write("no-such.hoppin.toml", "the version seen", "name = \"x\"\n");
    assert_eq!(refused.unwrap_err().0, StatusCode::CONFLICT);
}

/// Writes what [`Rules::covers`] answers, for `formal/access/Check.lean`.
#[test]
fn access_matrix_of_folders() {
    let Ok(file) = std::env::var("HOPPIN_FOLDER_CASES") else {
        return;
    };
    let mut out = String::new();
    for folder in ["a", "A", "a/b", "ab", "本番"] {
        for path in [
            "a",
            "a/x",
            "A/x",
            "a/b",
            "a/b/x",
            "ab/x",
            "a.toml",
            "b/a/x",
            "本番/x",
            "本番2/x",
        ] {
            let waits = Rules(vec![folder.into()]).covers(path);
            out.push_str(&format!("{folder} {path} {}\n", u8::from(waits)));
        }
    }
    std::fs::write(file, out).unwrap();
}
