use super::*;

#[test]
fn approval_is_bound_to_plan_and_start_is_claimed_once() {
    let scratch = tempfile::tempdir().unwrap();
    let mut saved = Saved {
        version: hoppin_core::VERSION.into(),
        id: "load-01234567abcdefgh".into(),
        cwd: scratch.path().into(),
        roots: Vec::new(),
        kind: Kind::Database,
        args: Vec::new(),
        files_at: 0,
        connection: "original".into(),
        review: Review {
            destination: json!("local database"),
            table: "sales".into(),
            periods: Some("202611".into()),
            files: Vec::new(),
            sql: "reviewed SQL".into(),
        },
    };
    assert!(approval(scratch.path(), &saved).is_err());
    persisted(scratch.path(), "approved.json", &digest(&saved).unwrap()).unwrap();
    assert!(approval(scratch.path(), &saved).is_ok());
    saved.review.periods = Some("202612".into());
    assert!(approval(scratch.path(), &saved).is_err());

    persisted(scratch.path(), "started.json", &1).unwrap();
    assert!(persisted(scratch.path(), "started.json", &2).is_err());
    assert_eq!(read::<u8>(scratch.path(), "started.json").unwrap(), 1);
}
