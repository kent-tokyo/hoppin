use super::*;

#[test]
fn only_what_changes_or_starts_something_is_logged() {
    for (method, path, looks) in [
        (Method::GET, "/api/pipeline/files", true),
        (Method::POST, "/api/pipeline/preview", true),
        (Method::POST, "/api/pipeline/run", false),
        (Method::POST, "/api/sign-in", false),
        (Method::DELETE, "/api/users/a", false),
        (Method::POST, "/api/recovery/sessions/x/execute", false),
        (Method::POST, "/api/some/route/added/later", false),
    ] {
        assert_eq!(only_looks(&method, path), looks, "{path}");
    }
}

#[test]
fn the_target_is_a_name_never_the_body() {
    assert_eq!(target_of(br#"{"path":"a.toml","password":"p"}"#), "a.toml");
    assert_eq!(target_of(br#"{"pipeline":{"name":"x"}}"#), "x");
    assert_eq!(target_of(br#"{"old":"secret","new":"secret2"}"#), "");
}

#[tokio::test]
async fn entries_are_searched_and_written_as_csv() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("h.sqlite"), 0).await.unwrap();
    store
        .note(Some("kent"), "POST", "/api/allowed/run", "=cmd", 200)
        .await
        .unwrap();
    store
        .note(None, "POST", "/api/users", "a_b", 400)
        .await
        .unwrap();
    assert_eq!(store.audit("", 10).await.unwrap().len(), 2);
    assert_eq!(store.audit("kent", 10).await.unwrap().len(), 1);
    // `_` is itself, not any letter.
    assert_eq!(store.audit("a_b", 10).await.unwrap().len(), 1);
    assert_eq!(store.audit("aXb", 10).await.unwrap().len(), 0);
    let out = csv(&store.audit("kent", 10).await.unwrap());
    assert!(out.contains("\"'=cmd\""), "{out}");
}
